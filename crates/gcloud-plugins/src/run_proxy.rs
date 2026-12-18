use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest};
use indexmap::IndexMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

/// Native Rust `cloud-run-proxy` authenticating local reverse proxy.
pub fn run_cloud_run_proxy(args: &[String]) -> i32 {
    let mut host_url = String::new();
    let mut bind = "127.0.0.1:8080".to_string();
    let mut explicit_token: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-host" | "--host" if i + 1 < args.len() => {
                i += 1;
                host_url = args[i].clone();
            }
            "-bind" | "--bind" if i + 1 < args.len() => {
                i += 1;
                bind = args[i].clone();
            }
            "-port" | "--port" if i + 1 < args.len() => {
                i += 1;
                bind = format!("127.0.0.1:{}", args[i]);
            }
            "-token" | "--token" if i + 1 < args.len() => {
                i += 1;
                explicit_token = Some(args[i].clone());
            }
            "--version" | "-version" => {
                println!("cloud-run-proxy (gcloud-rs {})", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            "-h" | "-help" | "--help" => {
                println!(
                    "Usage: cloud-run-proxy -host <URL> [-bind 127.0.0.1:8080] [-token TOKEN]"
                );
                return 0;
            }
            _ => {}
        }
        i += 1;
    }

    if host_url.is_empty() {
        eprintln!("ERROR: -host <URL> is required");
        return 2;
    }

    let listener = match TcpListener::bind(&bind) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind {bind}: {e}");
            return 1;
        }
    };
    eprintln!("Proxying to Cloud Run service [{host_url}] on http://{bind}");

    for conn in listener.incoming().flatten() {
        let target_base = host_url.trim_end_matches('/').to_string();
        let tok_ov = explicit_token.clone();
        std::thread::spawn(move || {
            let _ = handle_proxy_client(conn, &target_base, tok_ov.as_deref());
        });
    }
    0
}

fn handle_proxy_client(
    mut stream: TcpStream,
    target_base: &str,
    explicit_token: Option<&str>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line)? == 0 {
        return Ok(());
    }
    let mut parts = req_line.trim().splitn(3, ' ');
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();

    let mut headers = IndexMap::new();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let t = line.trim();
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if kl == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            if kl != "host" && kl != "authorization" {
                headers.insert(k.trim().to_string(), val);
            }
        }
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }

    let ctx = RuntimeContext::new(GlobalFlags::default(), "cloud-run-proxy".into());
    let Ok(http) = HttpClient::from_context(&ctx) else {
        return Ok(());
    };
    let tok = explicit_token
        .map(|s| s.to_string())
        .or_else(|| AuthManager::get_access_token(&ctx, &http).ok());
    if let Some(t) = tok {
        headers.insert("Authorization".into(), format!("Bearer {t}"));
    }

    let full_url = format!("{target_base}{path}");
    match http.execute(&HttpRequest {
        method,
        url: full_url,
        headers,
        body,
    }) {
        Ok(resp) => {
            let hdr = format!(
                "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp.status,
                resp.reason,
                resp.body.len()
            );
            stream.write_all(hdr.as_bytes())?;
            stream.write_all(&resp.body)?;
        }
        Err(e) => {
            let msg = format!("Proxy error: {e}");
            let hdr = format!(
                "HTTP/1.1 502 Bad Gateway\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                msg.len()
            );
            stream.write_all(hdr.as_bytes())?;
            stream.write_all(msg.as_bytes())?;
        }
    }
    Ok(())
}
