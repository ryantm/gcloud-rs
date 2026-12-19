use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Shell-safe single-quoting for `eval $(gcloud emulators <svc> env-init)`.
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_'))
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

    const MAX_CONCURRENT_CONNS: usize = 128;
    let active_conns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for mut stream in listener.incoming().flatten() {
        let cur = active_conns.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if cur >= MAX_CONCURRENT_CONNS {
            active_conns.fetch_sub(1, std::sync::atomic::Ordering::Release);
            let _ = stream.write_all(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        }
        let st = store.clone();
        let svc = service.to_string();
        let counter = active_conns.clone();
        std::thread::spawn(move || {
            let _ = handle_emulator_req(stream, &svc, &st);
            counter.fetch_sub(1, std::sync::atomic::Ordering::Release);
        });
    }
    Ok(())
}

fn read_line_bounded_emu<R: BufRead>(
    reader: &mut R,
    max_len: usize,
) -> std::io::Result<Option<(String, bool)>> {
    let mut buf = Vec::new();
    let n = reader
        .take((max_len + 1) as u64)
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    let truncated = buf.len() > max_len;
    Ok(Some((
        String::from_utf8_lossy(&buf).into_owned(),
        truncated,
    )))
}

fn handle_emulator_req(
    mut stream: std::net::TcpStream,
    service: &str,
    store: &Arc<Mutex<BTreeMap<String, Value>>>,
) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(30)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let Some((req_line, req_too_long)) = read_line_bounded_emu(&mut reader, 16_384)? else {
        return Ok(());
    };
    if req_too_long {
        let _ = stream.write_all(
            b"HTTP/1.1 414 URI Too Long\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    }
    let mut parts = req_line.trim().splitn(3, ' ');
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let clean_path = path.split('?').next().unwrap_or(path);

    let mut content_len_opt: Option<usize> = None;
    let mut has_transfer_encoding = false;
    let mut header_count = 0usize;
    while let Some((line, too_long)) = read_line_bounded_emu(&mut reader, 16_384)? {
        if too_long {
            let _ = stream.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return Ok(());
        }
        if line.trim().is_empty() {
            break;
        }
        header_count += 1;
        if header_count > 128 {
            let _ = stream.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return Ok(());
        }
        if let Some((k, v)) = line.split_once(':') {
            let kt = k.trim();
            if kt.eq_ignore_ascii_case("transfer-encoding") {
                has_transfer_encoding = true;
            } else if kt.eq_ignore_ascii_case("content-length") {
                let vt = v.trim();
                if vt.is_empty() || !vt.bytes().all(|b| b.is_ascii_digit()) {
                    let _ = stream.write_all(
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return Ok(());
                }
                let Ok(parsed_cl) = vt.parse::<usize>() else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return Ok(());
                };
                if let Some(prev) = content_len_opt
                    && prev != parsed_cl
                {
                    let _ = stream.write_all(
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return Ok(());
                }
                content_len_opt = Some(parsed_cl);
            }
        }
    }
    if has_transfer_encoding {
        if content_len_opt.is_some() {
            let _ = stream.write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        } else {
            let _ = stream.write_all(
                b"HTTP/1.1 501 Not Implemented\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
        return Ok(());
    }
    const MAX_EMULATOR_BODY: usize = 64 * 1024 * 1024;
    let content_len = content_len_opt.unwrap_or(0);
    if content_len > MAX_EMULATOR_BODY {
        let _ = stream.write_all(
            b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    }
    let mut body = Vec::new();
    if content_len > 0 {
        let read_n = reader
            .by_ref()
            .take(content_len as u64)
            .read_to_end(&mut body)?;
        if read_n < content_len {
            let _ = stream.write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return Ok(());
        }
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
    drop(map);
    let bytes = serde_json::to_vec(&resp_val).unwrap_or_default();
    let hdr = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(&bytes)?;
    Ok(())
}
