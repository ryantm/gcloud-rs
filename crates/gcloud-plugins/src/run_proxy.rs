use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest};
use indexmap::IndexMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

/// Parse a Go-style duration (e.g. `55m`, `1h30m`, `500ms`, `2s`, `0`) into a `Duration`.
fn parse_go_duration(raw: &str) -> std::result::Result<std::time::Duration, String> {
    let s = raw.trim();
    if s == "0" {
        return Ok(std::time::Duration::ZERO);
    }
    if s.is_empty() || s.starts_with('-') {
        return Err(format!("invalid duration: {raw}"));
    }
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut total_ns: f64 = 0.0;
    let mut any = false;
    while i < bytes.len() {
        let num_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i == num_start {
            return Err(format!("invalid duration: {raw}"));
        }
        let val: f64 = s[num_start..i]
            .parse()
            .map_err(|_| format!("invalid duration: {raw}"))?;
        let unit_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_digit() && bytes[i] != b'.' {
            i += 1;
        }
        let unit = &s[unit_start..i];
        let mult: f64 = match unit {
            "ns" => 1.0,
            "us" | "µs" | "μs" => 1_000.0,
            "ms" => 1_000_000.0,
            "s" => 1_000_000_000.0,
            "m" => 60.0 * 1_000_000_000.0,
            "h" => 3600.0 * 1_000_000_000.0,
            _ => return Err(format!("unknown unit {unit:?} in duration {raw:?}")),
        };
        total_ns += val * mult;
        any = true;
    }
    if !any || !total_ns.is_finite() || total_ns < 0.0 {
        return Err(format!("invalid duration: {raw}"));
    }
    Ok(std::time::Duration::from_nanos(total_ns as u64))
}

/// Native Rust `cloud-run-proxy` authenticating local reverse proxy.
pub fn run_cloud_run_proxy(args: &[String]) -> i32 {
    let mut host_url = String::new();
    let mut bind = "127.0.0.1:8080".to_string();
    let mut explicit_token: Option<String> = None;
    let mut server_up_time: Option<std::time::Duration> = None;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(v) = a
            .strip_prefix("-host=")
            .or_else(|| a.strip_prefix("--host="))
        {
            host_url = v.to_string();
        } else if let Some(v) = a
            .strip_prefix("-bind=")
            .or_else(|| a.strip_prefix("--bind="))
        {
            bind = v.to_string();
        } else if let Some(v) = a
            .strip_prefix("-port=")
            .or_else(|| a.strip_prefix("--port="))
        {
            bind = format!("127.0.0.1:{v}");
        } else if let Some(v) = a
            .strip_prefix("-token=")
            .or_else(|| a.strip_prefix("--token="))
        {
            explicit_token = Some(v.to_string());
        } else if let Some(v) = a
            .strip_prefix("-server-up-time=")
            .or_else(|| a.strip_prefix("--server-up-time="))
        {
            match parse_go_duration(v) {
                Ok(d) => server_up_time = Some(d),
                Err(e) => {
                    eprintln!("ERROR: invalid -server-up-time: {e}");
                    return 2;
                }
            }
        } else {
            match a {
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
                "-server-up-time" | "--server-up-time" if i + 1 < args.len() => {
                    i += 1;
                    match parse_go_duration(&args[i]) {
                        Ok(d) => server_up_time = Some(d),
                        Err(e) => {
                            eprintln!("ERROR: invalid -server-up-time: {e}");
                            return 2;
                        }
                    }
                }
                "--version" | "-version" => {
                    println!("cloud-run-proxy (gcloud-rs {})", env!("CARGO_PKG_VERSION"));
                    return 0;
                }
                "-h" | "-help" | "--help" => {
                    println!(
                        "Usage: cloud-run-proxy -host <URL> [-bind 127.0.0.1:8080] [-token TOKEN] [-server-up-time DURATION]"
                    );
                    return 0;
                }
                other => {
                    eprintln!("ERROR: unrecognized argument: {other}");
                    return 2;
                }
            }
        }
        i += 1;
    }

    if host_url.is_empty() {
        eprintln!("ERROR: -host <URL> is required");
        return 2;
    }
    if !host_url.contains("://") {
        host_url = format!("https://{host_url}");
    }
    let parsed_host = match url::Url::parse(&host_url) {
        Ok(u)
            if matches!(u.scheme(), "http" | "https")
                && u.has_host()
                && u.query().is_none()
                && u.fragment().is_none() =>
        {
            u
        }
        _ => {
            eprintln!(
                "ERROR: invalid -host URL (must be http(s) without query/fragment): [{host_url}]"
            );
            return 2;
        }
    };
    host_url = parsed_host.to_string();

    let listener = match TcpListener::bind(&bind) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind {bind}: {e}");
            return 1;
        }
    };
    eprintln!("Proxying to Cloud Run service [{host_url}] on http://{bind}");

    let deadline = server_up_time.map(|d| std::time::Instant::now() + d);
    if deadline.is_some() {
        let _ = listener.set_nonblocking(true);
    }

    const MAX_CONCURRENT_CONNS: usize = 128;
    let active_conns = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    loop {
        if let Some(dl) = deadline
            && std::time::Instant::now() >= dl
        {
            break;
        }
        let mut conn = match listener.accept() {
            Ok((c, _)) => {
                let _ = c.set_nonblocking(false);
                c
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            Err(_) => continue,
        };
        let cur = active_conns.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if cur >= MAX_CONCURRENT_CONNS {
            active_conns.fetch_sub(1, std::sync::atomic::Ordering::Release);
            let _ = conn.write_all(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        }
        let target_base = host_url.trim_end_matches('/').to_string();
        let tok_ov = explicit_token.clone();
        let counter = active_conns.clone();
        std::thread::spawn(move || {
            let _ = handle_proxy_client(conn, &target_base, tok_ov.as_deref());
            counter.fetch_sub(1, std::sync::atomic::Ordering::Release);
        });
    }
    0
}

fn read_line_bounded_proxy<R: BufRead>(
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

fn handle_proxy_client(
    mut stream: TcpStream,
    target_base: &str,
    explicit_token: Option<&str>,
) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(30)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let Some((req_line, req_too_long)) = read_line_bounded_proxy(&mut reader, 16_384)? else {
        return Ok(());
    };
    if req_too_long {
        let _ = stream.write_all(
            b"HTTP/1.1 414 URI Too Long\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Ok(());
    }
    let req_parts: Vec<&str> = req_line.trim_end_matches(['\r', '\n']).split(' ').collect();
    if req_parts.len() != 3 {
        let msg = "Bad Request: malformed HTTP request line";
        let hdr = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            msg.len()
        );
        stream.write_all(hdr.as_bytes())?;
        stream.write_all(msg.as_bytes())?;
        return Ok(());
    }
    let method = req_parts[0].to_string();
    let path = req_parts[1].to_string();
    let http_ver = req_parts[2];
    let valid_method = !method.is_empty()
        && method.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        });
    let valid_path = path.starts_with('/') && !path.bytes().any(|b| b < 0x21 || b == 0x7f);
    let valid_ver = matches!(http_ver, "HTTP/1.0" | "HTTP/1.1");
    if !valid_method || !valid_path || !valid_ver {
        let msg = "Bad Request: invalid HTTP request line";
        let hdr = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            msg.len()
        );
        stream.write_all(hdr.as_bytes())?;
        stream.write_all(msg.as_bytes())?;
        return Ok(());
    }

    let mut headers: IndexMap<String, String> = IndexMap::new();
    let mut content_len_opt: Option<usize> = None;
    let mut is_chunked = false;
    let mut header_count = 0usize;
    while let Some((line, hdr_too_long)) = read_line_bounded_proxy(&mut reader, 16_384)? {
        if hdr_too_long {
            let _ = stream.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return Ok(());
        }
        let t = line.trim();
        if t.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > 128 {
            let _ = stream.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return Ok(());
        }
        if let Some((k, v)) = t.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if kl == "content-length" {
                let mut valid = true;
                for part in val.split(',') {
                    let pt = part.trim();
                    if pt.is_empty() || !pt.bytes().all(|b| b.is_ascii_digit()) {
                        valid = false;
                        break;
                    }
                    let Ok(parsed_cl) = pt.parse::<usize>() else {
                        valid = false;
                        break;
                    };
                    if let Some(prev) = content_len_opt
                        && prev != parsed_cl
                    {
                        valid = false;
                        break;
                    }
                    content_len_opt = Some(parsed_cl);
                }
                if !valid {
                    let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return Ok(());
                }
            } else if kl == "transfer-encoding" {
                is_chunked = true;
            }
            // Strip hop-by-hop, Host, Authorization, Content-Length (re-emitted by HttpClient), and Accept-Encoding (prevent Brotli/Zstd corruption)
            if !matches!(
                kl.as_str(),
                "host"
                    | "authorization"
                    | "connection"
                    | "keep-alive"
                    | "proxy-authenticate"
                    | "proxy-authorization"
                    | "te"
                    | "trailers"
                    | "transfer-encoding"
                    | "upgrade"
                    | "content-length"
                    | "accept-encoding"
            ) {
                let sep = if kl == "cookie" { "; " } else { ", " };
                if let Some(existing_key) = headers
                    .keys()
                    .find(|ek| ek.eq_ignore_ascii_case(&kl))
                    .cloned()
                {
                    if let Some(existing_val) = headers.get_mut(&existing_key) {
                        existing_val.push_str(sep);
                        existing_val.push_str(&val);
                    }
                } else {
                    headers.insert(k.trim().to_string(), val);
                }
            }
        }
    }
    if is_chunked {
        let status_line = if content_len_opt.is_some() {
            "HTTP/1.1 400 Bad Request"
        } else {
            "HTTP/1.1 501 Not Implemented"
        };
        let msg = "Request transfer-encoding is not supported by cloud-run-proxy";
        let hdr = format!(
            "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            msg.len()
        );
        stream.write_all(hdr.as_bytes())?;
        stream.write_all(msg.as_bytes())?;
        return Ok(());
    }
    // Restrict upstream Accept-Encoding to encodings gcloud-http decompresses cleanly
    headers.insert("Accept-Encoding".into(), "gzip, deflate".into());

    const MAX_PROXY_BODY: usize = 64 * 1024 * 1024;
    let content_len = content_len_opt.unwrap_or(0);
    if content_len > MAX_PROXY_BODY {
        let msg = "Payload Too Large";
        let hdr = format!(
            "HTTP/1.1 413 Payload Too Large\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            msg.len()
        );
        stream.write_all(hdr.as_bytes())?;
        stream.write_all(msg.as_bytes())?;
        return Ok(());
    }

    // Read body incrementally instead of pre-allocating `vec![0u8; content_len]` before receiving bytes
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

    let ctx = RuntimeContext::new(GlobalFlags::default(), "cloud-run-proxy".into());
    let Ok(http) = HttpClient::from_context(&ctx) else {
        return Ok(());
    };
    let audience = url::Url::parse(target_base)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null")
        .unwrap_or_else(|| target_base.to_string());
    let tok = match explicit_token {
        Some(t) => t.to_string(),
        None => match AuthManager::get_identity_token(&ctx, &http, &audience) {
            Ok(t) => t,
            Err(e) => {
                let msg = format!("Proxy authentication error: {e}");
                let hdr = format!(
                    "HTTP/1.1 502 Bad Gateway\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    msg.len()
                );
                stream.write_all(hdr.as_bytes())?;
                stream.write_all(msg.as_bytes())?;
                return Ok(());
            }
        },
    };
    headers.insert("Authorization".into(), format!("Bearer {tok}"));
    if !body.is_empty()
        || matches!(
            method.to_ascii_uppercase().as_str(),
            "POST" | "PUT" | "PATCH"
        )
    {
        headers.insert("Content-Length".into(), body.len().to_string());
    }

    let full_url = format!("{target_base}{path}");
    let is_head = method.eq_ignore_ascii_case("HEAD");
    match http.execute_no_redirects(&HttpRequest {
        method,
        url: full_url,
        headers,
        body,
    }) {
        Ok(resp) => {
            use std::fmt::Write as _;
            let mut hdr = format!("HTTP/1.1 {} {}\r\n", resp.status, resp.reason);
            let mut upstream_cl: Option<&str> = None;
            let did_decompress = !is_head
                && resp.status != 204
                && resp.status != 304
                && !(100..200).contains(&resp.status)
                && resp
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-encoding"))
                    .is_some_and(|(_, v)| {
                        let low = v.to_ascii_lowercase();
                        low.contains("gzip") || low.contains("deflate")
                    });
            for (k, v) in &resp.headers {
                if k.eq_ignore_ascii_case("content-length") {
                    upstream_cl = Some(v.as_str());
                } else if k.eq_ignore_ascii_case("content-encoding") && did_decompress {
                    continue;
                } else if !matches!(
                    k.to_ascii_lowercase().as_str(),
                    "transfer-encoding" | "connection"
                ) {
                    let _ = write!(hdr, "{k}: {v}\r\n");
                }
            }
            if resp.status != 204 && resp.status != 304 && !(100..200).contains(&resp.status) {
                if is_head {
                    if let Some(cl) = upstream_cl {
                        let _ = write!(hdr, "Content-Length: {cl}\r\n");
                    }
                } else {
                    let _ = write!(hdr, "Content-Length: {}\r\n", resp.body.len());
                }
            }
            hdr.push_str("Connection: close\r\n\r\n");
            stream.write_all(hdr.as_bytes())?;
            if !is_head && resp.status != 204 && resp.status != 304 {
                stream.write_all(&resp.body)?;
            }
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
