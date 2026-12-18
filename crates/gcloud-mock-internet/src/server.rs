use crate::recorder::{RecordedExchange, WireRecorder};
use crate::state::MockGcpBackend;
use crate::tls::MockCa;
use anyhow::Result;
use indexmap::IndexMap;
use rustls::{ServerConnection, StreamOwned};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

pub struct MockGCloudInternet {
    pub addr: SocketAddr,
    pub ca: Arc<MockCa>,
    pub recorder: Arc<WireRecorder>,
    pub backend: Arc<MockGcpBackend>,
    shutdown: Arc<AtomicBool>,
    _handle: Option<thread::JoinHandle<()>>,
}

impl MockGCloudInternet {
    pub fn start(bind_addr: &str) -> Result<Self> {
        Self::start_with_backend(bind_addr, MockGcpBackend::new())
    }

    pub fn start_with_backend(bind_addr: &str, backend: MockGcpBackend) -> Result<Self> {
        let ca = Arc::new(MockCa::generate()?);
        let recorder = Arc::new(WireRecorder::new());
        let backend = Arc::new(backend);
        let shutdown = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;

        let ca_c = ca.clone();
        let rec_c = recorder.clone();
        let back_c = backend.clone();
        let sd_c = shutdown.clone();

        let handle = thread::spawn(move || {
            while !sd_c.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_nodelay(true);
                        let ca_t = ca_c.clone();
                        let rec_t = rec_c.clone();
                        let back_t = back_c.clone();
                        thread::spawn(move || {
                            let _ = handle_connection(stream, ca_t, rec_t, back_t);
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_micros(100));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            addr,
            ca,
            recorder,
            backend,
            shutdown,
            _handle: Some(handle),
        })
    }

    pub fn reset_for_run(&self) {
        self.recorder.clear();
        self.backend.reset();
    }

    pub fn recorded_exchanges(&self) -> Vec<RecordedExchange> {
        self.recorder.snapshot()
    }
}

impl Drop for MockGCloudInternet {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

fn handle_connection(
    mut stream: TcpStream,
    ca: Arc<MockCa>,
    recorder: Arc<WireRecorder>,
    backend: Arc<MockGcpBackend>,
) -> Result<()> {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let mut raw_first = Vec::new();
    let Some(first_req) = read_raw_http_request(&mut stream, &mut raw_first)? else {
        return Ok(());
    };

    if first_req.method.eq_ignore_ascii_case("CONNECT") {
        let connect_target = first_req.target.clone();
        let host = connect_target
            .split(':')
            .next()
            .unwrap_or(&connect_target)
            .to_string();

        stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
        stream.flush()?;

        let srv_cfg = ca.server_config_for_host(&host)?;
        let conn = ServerConnection::new(srv_cfg)?;
        let mut tls = StreamOwned::new(conn, stream);

        // Handle one or more HTTP/1.1 keep-alive requests inside this TLS tunnel
        let mut first_in_tunnel = true;
        loop {
            let mut raw_bytes = Vec::new();
            let req = match read_raw_http_request(&mut tls, &mut raw_bytes) {
                Ok(Some(r)) => r,
                _ => break,
            };
            let req_host = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("host"))
                .map(|(_, v)| v.split(':').next().unwrap_or(v).to_string())
                .unwrap_or_else(|| host.clone());

            let resp = backend.handle(&req_host, &req.method, &req.target, &req.headers, &req.body);
            recorder.record(RecordedExchange {
                connect_target: if first_in_tunnel {
                    Some(connect_target.clone())
                } else {
                    None
                },
                raw_connect_bytes: if first_in_tunnel {
                    Some(raw_first.clone())
                } else {
                    None
                },
                host: req_host,
                method: req.method.clone(),
                target: req.target.clone(),
                headers: req.headers.clone(),
                body: req.body.clone(),
                raw_request_bytes: raw_bytes,
                response_status: resp.status,
                response_body: resp.body.clone(),
            });
            first_in_tunnel = false;

            let keep_alive = !req.headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("connection") && v.eq_ignore_ascii_case("close")
            });
            write_http1_response(&mut tls, &resp, keep_alive)?;
            if !keep_alive {
                break;
            }
        }
    } else {
        // Direct plain HTTP request
        let req_host = first_req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.split(':').next().unwrap_or(v).to_string())
            .unwrap_or_else(|| "localhost".to_string());

        let resp = backend.handle(
            &req_host,
            &first_req.method,
            &first_req.target,
            &first_req.headers,
            &first_req.body,
        );
        recorder.record(RecordedExchange {
            connect_target: None,
            raw_connect_bytes: None,
            host: req_host,
            method: first_req.method,
            target: first_req.target,
            headers: first_req.headers,
            body: first_req.body,
            raw_request_bytes: raw_first,
            response_status: resp.status,
            response_body: resp.body.clone(),
        });
        write_http1_response(&mut stream, &resp, false)?;
    }

    Ok(())
}

struct ParsedRawRequest {
    method: String,
    target: String,
    headers: IndexMap<String, String>,
    body: Vec<u8>,
}

fn read_raw_http_request<R: Read>(
    stream: &mut R,
    raw_out: &mut Vec<u8>,
) -> Result<Option<ParsedRawRequest>> {
    let mut reader = BufReader::new(stream);
    let mut header_buf = Vec::with_capacity(1024);
    loop {
        let mut line = Vec::new();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            if header_buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        header_buf.extend_from_slice(&line);
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        if header_buf.len() > 65536 {
            anyhow::bail!("HTTP request headers too large");
        }
    }

    raw_out.extend_from_slice(&header_buf);

    let header_str = String::from_utf8_lossy(&header_buf);
    let mut lines = header_str.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut rl_parts = req_line.splitn(3, ' ');
    let method = rl_parts.next().unwrap_or("").to_string();
    let target = rl_parts.next().unwrap_or("").to_string();

    let mut headers = IndexMap::new();
    let mut content_length: usize = 0;
    let mut is_chunked = false;

    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if key.eq_ignore_ascii_case("content-length") {
                content_length = val.parse().unwrap_or(0);
            }
            if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            headers.insert(key, val);
        }
    }

    let body = if is_chunked {
        let mut decoded = Vec::new();
        loop {
            let mut sz_line = String::new();
            reader.read_line(&mut sz_line)?;
            raw_out.extend_from_slice(sz_line.as_bytes());
            let hex = sz_line.trim().split(';').next().unwrap_or("0");
            let sz = usize::from_str_radix(hex, 16).unwrap_or(0);
            if sz == 0 {
                let mut tail = String::new();
                let _ = reader.read_line(&mut tail);
                raw_out.extend_from_slice(tail.as_bytes());
                break;
            }
            let mut chunk = vec![0u8; sz];
            reader.read_exact(&mut chunk)?;
            raw_out.extend_from_slice(&chunk);
            decoded.extend_from_slice(&chunk);
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
            raw_out.extend_from_slice(&crlf);
        }
        decoded
    } else if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf)?;
        raw_out.extend_from_slice(&buf);
        buf
    } else {
        Vec::new()
    };

    Ok(Some(ParsedRawRequest {
        method,
        target,
        headers,
        body,
    }))
}

fn write_http1_response<W: Write>(
    stream: &mut W,
    resp: &crate::state::MockHttpResponse,
    keep_alive: bool,
) -> Result<()> {
    let reason = match resp.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "OK",
    };
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let mut hdr = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: {}\r\n",
        resp.status,
        reason,
        resp.content_type,
        resp.body.len(),
        conn
    );
    for (k, v) in &resp.extra_headers {
        hdr.push_str(&format!("{k}: {v}\r\n"));
    }
    hdr.push_str("\r\n");
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()?;
    Ok(())
}
