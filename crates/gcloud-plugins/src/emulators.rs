use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Shell-safe single-quoting for `eval $(gcloud emulators <svc> env-init)`.
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_' | '[' | ']'))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

/// Return the standard `env-init` shell export snippet for a local GCP emulator.
pub fn emulator_env_init(service: &str, host_port: &str) -> String {
    let safe_hp = shell_quote(host_port);
    match service {
        "pubsub" => format!("export PUBSUB_EMULATOR_HOST={safe_hp}\n"),
        "firestore" => format!("export FIRESTORE_EMULATOR_HOST={safe_hp}\n"),
        "datastore" => format!("export DATASTORE_EMULATOR_HOST={safe_hp}\n"),
        "bigtable" => format!("export BIGTABLE_EMULATOR_HOST={safe_hp}\n"),
        "spanner" => format!("export SPANNER_EMULATOR_HOST={safe_hp}\n"),
        other => {
            let safe_var: String = other
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
                .to_ascii_uppercase();
            format!("export {safe_var}_EMULATOR_HOST={safe_hp}\n")
        }
    }
}

pub fn default_emulator_port(service: &str) -> u16 {
    match service {
        "pubsub" => 8085,
        "firestore" => 8080,
        "datastore" => 8081,
        "bigtable" => 8086,
        "spanner" => 9020,
        _ => 8089,
    }
}

/// Run a lightweight native Rust local HTTP/REST emulator for Pub/Sub, Firestore, Datastore,
/// Bigtable, or Spanner. Starts in <1ms with zero JVM overhead.
pub fn start_local_emulator(service: &str, host_port: &str) -> std::io::Result<()> {
    let listener = TcpListener::bind(host_port)?;
    eprintln!(
        "[{service}] Native Rust {service} emulator listening on http://{host_port} (gcloud-rs {})",
        env!("CARGO_PKG_VERSION")
    );
    let store: Arc<Mutex<BTreeMap<String, Value>>> = Arc::new(Mutex::new(BTreeMap::new()));

    for stream in listener.incoming().flatten() {
        let st = store.clone();
        let svc = service.to_string();
        std::thread::spawn(move || {
            let _ = handle_emulator_req(stream, &svc, &st);
        });
    }
    Ok(())
}

fn handle_emulator_req(
    mut stream: std::net::TcpStream,
    service: &str,
    store: &Arc<Mutex<BTreeMap<String, Value>>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line)? == 0 {
        return Ok(());
    }
    let mut parts = req_line.trim().splitn(3, ' ');
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let clean_path = path.split('?').next().unwrap_or(path);

    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
    }
    const MAX_EMULATOR_BODY: usize = 64 * 1024 * 1024;
    if content_len > MAX_EMULATOR_BODY {
        let _ = stream.write_all(
            b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }

    let mut map = store.lock().unwrap_or_else(|e| e.into_inner());
    let (status, resp_val) = match method {
        "PUT" | "POST" | "PATCH" => {
            let val: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
            map.insert(clean_path.to_string(), val.clone());
            (
                200,
                json!({"name": clean_path.trim_start_matches('/'), "service": service, "data": val}),
            )
        }
        "DELETE" => {
            map.remove(clean_path);
            (200, json!({}))
        }
        _ => {
            if let Some(v) = map.get(clean_path) {
                (200, v.clone())
            } else {
                let items: Vec<Value> = map
                    .iter()
                    .filter(|(k, _)| k.starts_with(clean_path))
                    .map(|(k, v)| json!({"name": k.trim_start_matches('/'), "data": v}))
                    .collect();
                (200, json!({"items": items}))
            }
        }
    };
    let bytes = serde_json::to_vec(&resp_val).unwrap_or_default();
    let hdr = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(&bytes)?;
    Ok(())
}
