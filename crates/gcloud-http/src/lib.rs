use flate2::read::{GzDecoder, ZlibDecoder};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use indexmap::IndexMap;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: IndexMap<String, String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub reason: String,
    pub headers: IndexMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn json(&self) -> Result<Value> {
        if self.body.is_empty() {
            return Ok(Value::Object(serde_json::Map::new()));
        }
        serde_json::from_slice(&self.body)
            .map_err(|e| GcloudError::Message(format!("Failed to parse JSON response: {e}")))
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[derive(Debug, Clone)]
pub struct ProxyConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

pub struct HttpClient {
    tls_config: Arc<ClientConfig>,
    http_proxy: Option<ProxyConfig>,
    https_proxy: Option<ProxyConfig>,
    log_http: bool,
    timeout: Duration,
    tls_pool: Mutex<HashMap<(String, u16), StreamOwned<ClientConnection, TcpStream>>>,
}

impl HttpClient {
    pub fn from_context(ctx: &RuntimeContext) -> Result<Self> {
        let custom_ca = ctx
            .config
            .get_property("core", "custom_ca_certs_file", &ctx.flags);
        let tls_config = build_tls_config(custom_ca.as_deref())?;
        let http_proxy = resolve_proxy_config_for_scheme(ctx, false);
        let https_proxy = resolve_proxy_config_for_scheme(ctx, true);
        let log_http = ctx.config.get_bool("core", "log_http", &ctx.flags);
        Ok(Self {
            tls_config: Arc::new(tls_config),
            http_proxy,
            https_proxy,
            log_http,
            timeout: Duration::from_secs(60),
            tls_pool: Mutex::new(HashMap::new()),
        })
    }

    pub fn execute(&self, req: &HttpRequest) -> Result<HttpResponse> {
        let parsed = Url::parse(&req.url)
            .map_err(|e| GcloudError::Message(format!("Invalid URL '{}': {e}", req.url)))?;
        let scheme = parsed.scheme();
        let host_raw = parsed
            .host_str()
            .ok_or_else(|| GcloudError::Message(format!("URL missing host: {}", req.url)))?;
        // Strip IPv6 brackets (`[::1]` -> `::1`) for socket connect, TLS ServerName, and NO_PROXY
        let host = host_raw
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host_raw);
        let port = parsed
            .port_or_known_default()
            .ok_or_else(|| GcloudError::Message(format!("Unsupported scheme: {scheme}")))?;

        let host_header = if let Some(explicit_port) = parsed.port() {
            format!("{host_raw}:{explicit_port}")
        } else {
            host_raw.to_string()
        };

        let mut target = parsed.path().to_string();
        if target.is_empty() {
            target.push('/');
        }
        if let Some(q) = parsed.query() {
            target.push('?');
            target.push_str(q);
        }

        // Build exact HTTP/1.1 wire bytes preserving exact header ordering & casing
        let wire_bytes =
            build_http1_request_bytes(&req.method, &target, &host_header, &req.headers, &req.body);

        if self.log_http {
            eprintln!("========================");
            eprintln!("==== request start ====");
            eprintln!("uri: {}", req.url);
            eprintln!("method: {}", req.method);
            eprintln!("== headers start ==");
            for (k, v) in &req.headers {
                if k.eq_ignore_ascii_case("authorization")
                    || k.eq_ignore_ascii_case("proxy-authorization")
                    || k.eq_ignore_ascii_case("x-goog-api-key")
                {
                    eprintln!("{k}: --- Token Redacted ---");
                } else {
                    eprintln!("{k}: {v}");
                }
            }
            eprintln!("== headers end ==");
            if !req.body.is_empty() {
                eprintln!("== body start ==");
                eprintln!(
                    "{}",
                    redact_form_secrets(&String::from_utf8_lossy(&req.body))
                );
                eprintln!("== body end ==");
            }
            eprintln!("==== request end ====");
        }

        let resp = match scheme {
            "https" => self.send_https(host, host_raw, port, &req.method, &wire_bytes)?,
            "http" => self.send_http(host, port, &req.method, &wire_bytes, req)?,
            other => {
                return Err(GcloudError::Message(format!(
                    "Unsupported URL scheme: {other}"
                )));
            }
        };

        if self.log_http {
            eprintln!("---- response start ----");
            eprintln!("status: {}", resp.status);
            eprintln!("-- headers start --");
            for (k, v) in &resp.headers {
                eprintln!("{k}: {v}");
            }
            eprintln!("-- headers end --");
            if !resp.body.is_empty() {
                eprintln!("-- body start --");
                let raw_body = String::from_utf8_lossy(&resp.body);
                eprintln!("{}", redact_json_tokens(&raw_body));
                eprintln!("-- body end --");
            }
            eprintln!("---- response end ----");
            eprintln!("========================");
        }

        Ok(resp)
    }

    /// Execute a standard Google Cloud JSON API call with exact Python gcloud wire headers.
    pub fn api_request(
        &self,
        ctx: &RuntimeContext,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        json_body: Option<&Value>,
        extra_headers: Option<&IndexMap<String, String>>,
    ) -> Result<HttpResponse> {
        let body = if let Some(val) = json_body {
            python_json_dumps(val).into_bytes()
        } else {
            Vec::new()
        };

        let mut headers = IndexMap::new();
        headers.insert("user-agent".to_string(), ctx.build_user_agent());
        headers.insert("accept-encoding".to_string(), "gzip, deflate".to_string());
        headers.insert("accept".to_string(), "application/json".to_string());
        headers.insert("Connection".to_string(), "keep-alive".to_string());
        if !body.is_empty() {
            // Exact Python requests/urllib3 header casing & order for non-empty POST/PUT/PATCH bodies
            headers.insert("Content-Length".to_string(), body.len().to_string());
            headers.insert("content-type".to_string(), "application/json".to_string());
        } else {
            headers.insert("content-length".to_string(), "0".to_string());
        }
        if let Some(extra) = extra_headers {
            for (k, v) in extra {
                headers.insert(k.clone(), v.clone());
            }
        }
        if let Some(tok) = access_token
            && !tok.is_empty()
        {
            headers.insert("authorization".to_string(), format!("Bearer {tok}"));
        }
        if let Some(qp) = ctx
            .config
            .get_explicit_property("billing", "quota_project", &ctx.flags)
            && !qp.is_empty()
        {
            match qp.as_str() {
                "NONE" => {}
                "CURRENT_PROJECT" | "CURRENT_PROJECT_WITH_FALLBACK" => {
                    if let Some(p) = ctx.project() {
                        headers.insert("X-Goog-User-Project".to_string(), p);
                    }
                }
                _ => {
                    headers.insert("X-Goog-User-Project".to_string(), qp);
                }
            }
        }

        let req = HttpRequest {
            method: method.to_string(),
            url: url.to_string(),
            headers,
            body,
        };

        // Match Python gcloud/apitools automatic exponential backoff retry on transient
        // HTTP 429 (Quota/Rate Limit) and 5xx responses without affecting 2xx/400/401/403/404.
        let max_retries: u32 = 5;
        let is_idempotent = matches!(method, "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS");
        let mut attempt: u32 = 0;
        loop {
            let resp = self.execute(&req)?;
            let retryable = match resp.status {
                429 | 502 | 503 | 504 => true,
                500 => is_idempotent,
                _ => false,
            };
            if !retryable || attempt >= max_retries {
                return Ok(resp);
            }
            let retry_after_secs = resp
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
                .and_then(|(_, v)| v.trim().parse::<u64>().ok())
                .map(|s| s.min(16));
            let backoff_secs = retry_after_secs.unwrap_or_else(|| 1u64 << attempt.min(4));
            std::thread::sleep(Duration::from_secs(backoff_secs));
            attempt += 1;
        }
    }

    fn send_http(
        &self,
        host: &str,
        port: u16,
        method: &str,
        wire_bytes: &[u8],
        req: &HttpRequest,
    ) -> Result<HttpResponse> {
        let use_proxy = self
            .http_proxy
            .as_ref()
            .filter(|_| !should_bypass_proxy(host));
        let (mut stream, bytes_to_send) = if let Some(proxy) = use_proxy {
            let s = TcpStream::connect((proxy.host.as_str(), proxy.port))?;
            let _ = s.set_nodelay(true);
            s.set_read_timeout(Some(self.timeout))?;
            s.set_write_timeout(Some(self.timeout))?;
            // RFC 9110: plaintext HTTP proxy requests use absolute-form target + optional Proxy-Authorization
            let mut hdrs = req.headers.clone();
            if let (Some(u), Some(p)) = (&proxy.username, &proxy.password) {
                let b64 = base64_encode(format!("{u}:{p}").as_bytes());
                hdrs.insert("Proxy-Authorization".into(), format!("Basic {b64}"));
            }
            let parsed = Url::parse(&req.url).ok();
            let host_hdr = parsed
                .as_ref()
                .and_then(|u| {
                    u.host_str().map(|h| {
                        if let Some(p) = u.port() {
                            format!("{h}:{p}")
                        } else {
                            h.to_string()
                        }
                    })
                })
                .unwrap_or_else(|| host.to_string());
            let abs_wire =
                build_http1_request_bytes(&req.method, &req.url, &host_hdr, &hdrs, &req.body);
            (s, Some(abs_wire))
        } else {
            let s = TcpStream::connect((host, port))?;
            let _ = s.set_nodelay(true);
            s.set_read_timeout(Some(self.timeout))?;
            s.set_write_timeout(Some(self.timeout))?;
            (s, None)
        };
        stream.write_all(bytes_to_send.as_deref().unwrap_or(wire_bytes))?;
        stream.flush()?;
        read_http1_response(&mut stream, method)
    }

    fn send_https(
        &self,
        host: &str,
        host_raw: &str,
        port: u16,
        method: &str,
        wire_bytes: &[u8],
    ) -> Result<HttpResponse> {
        let key = (host.to_string(), port);
        let is_idempotent = matches!(method, "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS");
        // Reuse existing HTTP/1.1 keep-alive TLS tunnel when available (matches Python urllib3 pool).
        // Only fall back to a fresh socket on read failure for idempotent requests so non-idempotent
        // POST/PATCH mutations are never silently duplicated.
        let maybe_pooled = self.tls_pool.lock().unwrap().remove(&key);
        if let Some(mut pooled) = maybe_pooled
            && pooled.write_all(wire_bytes).is_ok()
            && pooled.flush().is_ok()
        {
            match read_http1_response(&mut pooled, method) {
                Ok(resp) => {
                    if !response_requests_close(&resp) {
                        self.tls_pool.lock().unwrap().insert(key, pooled);
                    }
                    return Ok(resp);
                }
                Err(e) if !is_idempotent => return Err(e),
                Err(_) => {}
            }
        }

        let use_proxy = self
            .https_proxy
            .as_ref()
            .filter(|_| !should_bypass_proxy(host));
        let tcp = if let Some(proxy) = use_proxy {
            let mut s = TcpStream::connect((proxy.host.as_str(), proxy.port)).map_err(|e| {
                GcloudError::Message(format!(
                    "Failed to connect to proxy {}:{}: {e}",
                    proxy.host, proxy.port
                ))
            })?;
            let _ = s.set_nodelay(true);
            s.set_read_timeout(Some(self.timeout))?;
            s.set_write_timeout(Some(self.timeout))?;

            // Exact Python urllib3 CONNECT framing
            let mut connect_req =
                format!("CONNECT {host_raw}:{port} HTTP/1.1\r\nHost: {host_raw}:{port}\r\n");
            if let (Some(u), Some(p)) = (&proxy.username, &proxy.password) {
                use std::fmt::Write as _;
                let creds = format!("{u}:{p}");
                let b64 = base64_encode(creds.as_bytes());
                let _ = write!(connect_req, "Proxy-Authorization: Basic {b64}\r\n");
            }
            connect_req.push_str("\r\n");
            s.write_all(connect_req.as_bytes())?;
            s.flush()?;

            // Read CONNECT response headers
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                s.read_exact(&mut byte)?;
                buf.push(byte[0]);
                if buf.ends_with(b"\r\n\r\n") {
                    break;
                }
                if buf.len() > 16384 {
                    return Err(GcloudError::Message(
                        "Proxy CONNECT response too large".into(),
                    ));
                }
            }
            let status_buf = String::from_utf8_lossy(&buf);
            let first_line = status_buf.lines().next().unwrap_or("");
            if !first_line.contains(" 200") {
                return Err(GcloudError::Message(format!(
                    "Proxy CONNECT failed: {first_line}"
                )));
            }
            s
        } else {
            let s = TcpStream::connect((host, port)).map_err(|e| {
                GcloudError::Message(format!("Failed to connect to {host}:{port}: {e}"))
            })?;
            let _ = s.set_nodelay(true);
            s.set_read_timeout(Some(self.timeout))?;
            s.set_write_timeout(Some(self.timeout))?;
            s
        };

        let server_name = ServerName::try_from(host.to_string())
            .map_err(|e| GcloudError::Message(format!("Invalid TLS server name '{host}': {e}")))?;
        let conn = ClientConnection::new(self.tls_config.clone(), server_name)
            .map_err(|e| GcloudError::Message(format!("TLS init failed: {e}")))?;
        let mut tls = StreamOwned::new(conn, tcp);
        tls.write_all(wire_bytes)?;
        tls.flush()?;
        let resp = read_http1_response(&mut tls, method)?;
        if !response_requests_close(&resp) {
            self.tls_pool.lock().unwrap().insert(key, tls);
        }
        Ok(resp)
    }
}

fn build_http1_request_bytes(
    method: &str,
    target: &str,
    host_header: &str,
    headers: &IndexMap<String, String>,
    body: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(512 + body.len());
    out.extend_from_slice(method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(target.as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\n");

    let has_host = headers.keys().any(|k| k.eq_ignore_ascii_case("host"));
    if !has_host {
        out.extend_from_slice(b"Host: ");
        out.extend_from_slice(host_header.as_bytes());
        out.extend_from_slice(b"\r\n");
    }

    for (k, v) in headers {
        out.extend_from_slice(k.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(v.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    out
}

fn response_requests_close(resp: &HttpResponse) -> bool {
    resp.headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("connection")
            && v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close"))
    })
}

fn redact_form_secrets(body: &str) -> String {
    let mut out = Vec::new();
    for pair in body.split('&') {
        if let Some((k, _)) = pair.split_once('=')
            && matches!(
                k,
                "client_secret" | "refresh_token" | "assertion" | "password"
            )
        {
            out.push(format!("{k}=---"));
        } else {
            out.push(pair.to_string());
        }
    }
    out.join("&")
}

fn redact_json_tokens(raw_body: &str) -> String {
    let mut s = raw_body.to_string();
    for key in ["accessToken", "access_token", "id_token", "refresh_token"] {
        let pat = format!("\"{key}\"");
        let mut search_from = 0usize;
        while let Some(rel) = s[search_from..].find(&pat) {
            let pos = search_from + rel;
            let after_key = pos + pat.len();
            let after = &s[after_key..];
            if let Some(colon) = after.find(':') {
                let val_part = &after[colon + 1..];
                if let Some(q1) = val_part.find('"') {
                    let rest = &val_part[q1 + 1..];
                    if let Some(q2) = rest.find('"') {
                        let abs_start = after_key + colon + 1 + q1 + 1;
                        let abs_end = abs_start + q2;
                        s.replace_range(abs_start..abs_end, "---");
                        search_from = abs_start + 3;
                        continue;
                    }
                }
            }
            search_from = after_key;
        }
    }
    s
}

fn read_http1_response<R: Read>(stream: &mut R, method: &str) -> Result<HttpResponse> {
    let mut reader = BufReader::new(stream);
    let (status, reason, headers) = loop {
        let mut status_line = String::new();
        reader.read_line(&mut status_line)?;
        let status_line = status_line.trim_end_matches(&['\r', '\n'][..]);
        let mut parts = status_line.splitn(3, ' ');
        let _http_ver = parts.next().unwrap_or("HTTP/1.1");
        let status: u16 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(|| {
            GcloudError::Message(format!("Malformed HTTP status line: {status_line}"))
        })?;
        let reason = parts.next().unwrap_or("").to_string();

        let mut headers = IndexMap::new();
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        // RFC 9110: skip 1xx interim responses (e.g. `100 Continue`) and read the final response
        if (100..200).contains(&status) && status != 101 {
            continue;
        }
        break (status, reason, headers);
    };

    let is_chunked = headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok());

    let no_body = method.eq_ignore_ascii_case("HEAD") || status == 204 || status == 304;
    let raw_body = if no_body {
        Vec::new()
    } else if is_chunked {
        read_chunked_body(&mut reader)?
    } else if let Some(len) = content_length {
        let mut buf = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut buf)?;
        }
        buf
    } else {
        let mut buf = Vec::new();
        let _ = reader.read_to_end(&mut buf);
        buf
    };

    let body = if raw_body.is_empty() {
        raw_body
    } else {
        match headers
            .get("content-encoding")
            .map(|s| s.to_ascii_lowercase())
        {
            Some(ref enc) if enc.contains("gzip") => {
                let mut dec = GzDecoder::new(raw_body.as_slice());
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                out
            }
            Some(ref enc) if enc.contains("deflate") => {
                let mut dec = ZlibDecoder::new(raw_body.as_slice());
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                out
            }
            _ => raw_body,
        }
    };

    Ok(HttpResponse {
        status,
        reason,
        headers,
        body,
    })
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let hex_len = line.trim().split(';').next().unwrap_or("0");
        let len = usize::from_str_radix(hex_len, 16)
            .map_err(|e| GcloudError::Message(format!("Invalid chunk size '{hex_len}': {e}")))?;
        if len == 0 {
            // Drain any optional HTTP trailers until the terminating blank CRLF line
            loop {
                let mut end = String::new();
                let n = reader.read_line(&mut end)?;
                if n == 0 || end == "\r\n" || end == "\n" {
                    break;
                }
            }
            break;
        }
        let mut chunk = vec![0u8; len];
        reader.read_exact(&mut chunk)?;
        out.extend_from_slice(&chunk);
        // Consume CRLF after chunk
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf);
    }
    Ok(out)
}

#[allow(deprecated)]
fn build_tls_config(custom_ca_file: Option<&str>) -> Result<ClientConfig> {
    let mut root_store = RootCertStore::empty();
    if let Some(ca_path) = custom_ca_file
        && !ca_path.is_empty()
    {
        if !Path::new(ca_path).exists() {
            return Err(GcloudError::Message(format!(
                "Custom CA certificates file not found: {ca_path}"
            )));
        }
        let file = File::open(ca_path)?;
        let mut reader = BufReader::new(file);
        for cert in rustls_pemfile::certs(&mut reader) {
            let cert = cert
                .map_err(|e| GcloudError::Message(format!("Invalid CA cert in {ca_path}: {e}")))?;
            let _ = root_store.add(cert);
        }
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| GcloudError::Message(format!("TLS config error: {e}")))?
                .with_root_certificates(root_store)
                .with_no_client_auth();
        return Ok(config);
    }
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| GcloudError::Message(format!("TLS config error: {e}")))?
            .with_root_certificates(root_store)
            .with_no_client_auth();

    Ok(config)
}

fn resolve_proxy_config_for_scheme(ctx: &RuntimeContext, is_https: bool) -> Option<ProxyConfig> {
    if let (Some(addr), Some(port_str)) = (
        ctx.config.get_property("proxy", "address", &ctx.flags),
        ctx.config.get_property("proxy", "port", &ctx.flags),
    ) && let Ok(port) = port_str.parse::<u16>()
    {
        return Some(ProxyConfig {
            host: addr,
            port,
            username: ctx.config.get_property("proxy", "username", &ctx.flags),
            password: ctx.config.get_property("proxy", "password", &ctx.flags),
        });
    }

    let env_vars: &[&str] = if is_https {
        &["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
    } else {
        &["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
    };
    for env_var in env_vars {
        if let Ok(raw) = std::env::var(env_var) {
            let val = raw.trim();
            if val.is_empty() {
                continue;
            }
            let normalized = if val.contains("://") {
                val.to_string()
            } else {
                format!("http://{val}")
            };
            if let Ok(u) = Url::parse(&normalized)
                && let (Some(h), Some(p)) = (u.host_str(), u.port_or_known_default())
            {
                let clean_h = h
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(h);
                return Some(ProxyConfig {
                    host: clean_h.to_string(),
                    port: p,
                    username: if u.username().is_empty() {
                        None
                    } else {
                        Some(u.username().to_string())
                    },
                    password: u.password().map(|s| s.to_string()),
                });
            }
        }
    }
    None
}

fn should_bypass_proxy(host: &str) -> bool {
    let clean = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase();
    if clean == "127.0.0.1" || clean == "localhost" || clean == "::1" {
        return true;
    }
    if let Ok(no_proxy) = std::env::var("NO_PROXY").or_else(|_| std::env::var("no_proxy")) {
        for entry in no_proxy.split(',') {
            let e = entry.trim();
            if e.is_empty() {
                continue;
            }
            if e == "*" {
                return true;
            }
            // Strip optional :port and leading dot (`.corp.local` -> `corp.local`)
            let no_port = if let Some(rest) = e.strip_prefix('[') {
                rest.split(']').next().unwrap_or("")
            } else {
                e.split(':').next().unwrap_or("")
            };
            let suffix = no_port.trim_start_matches('.').to_ascii_lowercase();
            if !suffix.is_empty() && (clean == suffix || clean.ends_with(&format!(".{suffix}"))) {
                return true;
            }
        }
    }
    false
}

/// Encode query parameters with exact Python `urllib.parse.urlencode` + sorted key order
/// matching `apitools` (`alt=json` + sorted query params).
pub fn build_query_string(params: &[(&str, &str)]) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    // Python 3.7+ urllib.parse.quote_plus safe chars: ALPHA / DIGIT / '-' / '.' / '_' / '~'
    const QUERY_SET: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');

    let mut pairs: Vec<(&str, &str)> = params.to_vec();
    pairs.sort_by(|a, b| a.0.cmp(b.0));

    pairs
        .into_iter()
        .map(|(k, v)| {
            let ek = utf8_percent_encode(k, QUERY_SET).to_string();
            let ev = utf8_percent_encode(v, QUERY_SET)
                .to_string()
                .replace("%20", "+");
            format!("{ek}={ev}")
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Format an API HTTP error identically to Python `gcloud`.
pub fn format_api_error(command: &str, resp: &HttpResponse) -> GcloudError {
    if let Ok(val) = resp.json()
        && let Some(err) = val.get("error")
    {
        let msg = if let Some(s) = err.as_str() {
            if let Some(desc) = val.get("error_description").and_then(|v| v.as_str()) {
                format!("{s}: {desc}")
            } else {
                s.to_string()
            }
        } else {
            err.get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown API error")
                .to_string()
        };
        return GcloudError::HttpError {
            command: command.to_string(),
            status: resp.status,
            message: format!("HTTPError {}: {}", resp.status, msg),
        };
    }
    GcloudError::HttpError {
        command: command.to_string(),
        status: resp.status,
        message: format!("HTTPError {}: {}", resp.status, resp.text()),
    }
}

/// Serialize a JSON Value matching Python `json.dumps(val, sort_keys=True)` exact spacing (`", "`, `": "`).
pub fn python_json_dumps(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(python_json_dumps).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    let ks = serde_json::to_string(k).unwrap();
                    let vs = python_json_dumps(&map[k]);
                    format!("{ks}: {vs}")
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_python_json_dumps_exact_spacing_and_key_order() {
        let v = json!({"z": 1, "a": {"b": true, "a": "hi"}});
        assert_eq!(
            python_json_dumps(&v),
            r#"{"a": {"a": "hi", "b": true}, "z": 1}"#
        );
    }

    #[test]
    fn test_query_string_sorted_and_encoded() {
        let qs = build_query_string(&[
            ("pageSize", "500"),
            ("filter", "lifecycleState:ACTIVE AND (id=demo-proj)"),
            ("alt", "json"),
        ]);
        assert_eq!(
            qs,
            "alt=json&filter=lifecycleState%3AACTIVE+AND+%28id%3Ddemo-proj%29&pageSize=500"
        );
    }
}
