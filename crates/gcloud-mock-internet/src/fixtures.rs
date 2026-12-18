use crate::state::MockHttpResponse;
use anyhow::{Context, Result};
use flate2::read::{GzDecoder, ZlibDecoder};
use indexmap::IndexMap;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedFixture {
    pub host: String,
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    pub status: u16,
    pub content_type: String,
    #[serde(default)]
    pub extra_headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_json: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_text: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RedactionConfig {
    pub real_project: Option<String>,
    pub real_email: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RecordModeConfig {
    pub output_path: PathBuf,
    pub redaction: RedactionConfig,
}

pub struct FixtureStore {
    fixtures: Mutex<Vec<RecordedFixture>>,
    record_cfg: Option<RecordModeConfig>,
    upstream_tls: Arc<ClientConfig>,
}

impl FixtureStore {
    pub fn empty() -> Self {
        Self {
            fixtures: Mutex::new(Vec::new()),
            record_cfg: None,
            upstream_tls: build_upstream_tls_config(),
        }
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Reading fixture file {}", path.display()))?;
        let list: Vec<RecordedFixture> = serde_json::from_str(&raw)
            .with_context(|| format!("Parsing fixture JSON {}", path.display()))?;
        Ok(Self {
            fixtures: Mutex::new(list),
            record_cfg: None,
            upstream_tls: build_upstream_tls_config(),
        })
    }

    pub fn for_recording(cfg: RecordModeConfig) -> Self {
        let existing = fs::read_to_string(&cfg.output_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<RecordedFixture>>(&s).ok())
            .unwrap_or_default();
        Self {
            fixtures: Mutex::new(existing),
            record_cfg: Some(cfg),
            upstream_tls: build_upstream_tls_config(),
        }
    }

    pub fn is_recording(&self) -> bool {
        self.record_cfg.is_some()
    }

    pub fn load_into(&self, path: &Path) -> Result<usize> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Reading fixture file {}", path.display()))?;
        let list: Vec<RecordedFixture> = serde_json::from_str(&raw)
            .with_context(|| format!("Parsing fixture JSON {}", path.display()))?;
        let count = list.len();
        *self.fixtures.lock().unwrap() = list;
        Ok(count)
    }

    /// Look up a recorded golden response by (host, method, path).
    pub fn lookup(&self, host: &str, method: &str, path: &str) -> Option<MockHttpResponse> {
        let list = self.fixtures.lock().unwrap();
        let found = list.iter().rev().find(|f| {
            f.host.eq_ignore_ascii_case(host)
                && f.method.eq_ignore_ascii_case(method)
                && f.path == path
        })?;
        let body = if let Some(ref j) = found.body_json {
            serde_json::to_vec(j).unwrap_or_default()
        } else if let Some(ref t) = found.body_text {
            t.as_bytes().to_vec()
        } else {
            Vec::new()
        };
        Some(MockHttpResponse {
            status: found.status,
            content_type: found.content_type.clone(),
            body,
            extra_headers: found.extra_headers.clone(),
        })
    }

    /// Forward an intercepted HTTPS request to real upstream Google Cloud, sanitize the response,
    /// persist it to disk as a deterministic replay fixture, and return the live response to the client.
    pub fn forward_and_record(
        &self,
        host: &str,
        method: &str,
        target: &str,
        headers: &IndexMap<String, String>,
        body: &[u8],
    ) -> Result<MockHttpResponse> {
        let resp = forward_https_upstream(&self.upstream_tls, host, method, target, headers, body)?;
        if let Some(ref cfg) = self.record_cfg {
            let (path, qs) = target.split_once('?').unwrap_or((target, ""));
            let query: BTreeMap<String, String> = url::form_urlencoded::parse(qs.as_bytes())
                .into_owned()
                .collect();
            let fixture = build_sanitized_fixture(host, method, path, query, &resp, &cfg.redaction);
            let mut list = self.fixtures.lock().unwrap();
            list.push(fixture);
            if let Some(parent) = cfg.output_path.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = fs::create_dir_all(parent);
            }
            let json = serde_json::to_string_pretty(&*list)?;
            fs::write(&cfg.output_path, json)?;
        }
        Ok(resp)
    }
}

pub fn build_sanitized_fixture(
    host: &str,
    method: &str,
    path: &str,
    query: BTreeMap<String, String>,
    resp: &MockHttpResponse,
    redaction: &RedactionConfig,
) -> RecordedFixture {
    let mut sanitized_path = path.to_string();
    let mut sanitized_query = query;
    if let Some(ref proj) = redaction.real_project {
        sanitized_path = sanitized_path.replace(proj, "demo-proj");
        for v in sanitized_query.values_mut() {
            *v = v.replace(proj, "demo-proj");
        }
    }
    if let Some(ref email) = redaction.real_email {
        sanitized_path = sanitized_path.replace(email, "test@example.com");
        for v in sanitized_query.values_mut() {
            *v = v.replace(email, "test@example.com");
        }
    }

    let (body_json, body_text) = match serde_json::from_slice::<Value>(&resp.body) {
        Ok(mut val) => {
            redact_json_value(&mut val, redaction);
            (Some(val), None)
        }
        Err(_) => {
            let mut txt = String::from_utf8_lossy(&resp.body).into_owned();
            if let Some(ref proj) = redaction.real_project {
                txt = txt.replace(proj, "demo-proj");
            }
            if let Some(ref email) = redaction.real_email {
                txt = txt.replace(email, "test@example.com");
            }
            (None, Some(txt))
        }
    };

    RecordedFixture {
        host: host.to_string(),
        method: method.to_string(),
        path: sanitized_path,
        query: sanitized_query,
        status: resp.status,
        content_type: resp.content_type.clone(),
        extra_headers: resp.extra_headers.clone(),
        body_json,
        body_text,
    }
}

fn redact_json_value(val: &mut Value, redaction: &RedactionConfig) {
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let kl = k.to_ascii_lowercase();
                if matches!(
                    kl.as_str(),
                    "access_token"
                        | "refresh_token"
                        | "id_token"
                        | "private_key"
                        | "privatekeydata"
                        | "client_secret"
                        | "authorization"
                ) {
                    *v = Value::String("REDACTED".to_string());
                } else {
                    redact_json_value(v, redaction);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                redact_json_value(item, redaction);
            }
        }
        Value::String(s) => {
            if s.starts_with("ya29.") {
                *s = "ya29.REDACTED".to_string();
                return;
            }
            if let Some(ref proj) = redaction.real_project {
                *s = s.replace(proj, "demo-proj");
            }
            if let Some(ref email) = redaction.real_email {
                *s = s.replace(email, "test@example.com");
            }
        }
        _ => {}
    }
}

#[allow(deprecated)]
fn build_upstream_tls_config() -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("valid TLS protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    Arc::new(cfg)
}

fn forward_https_upstream(
    tls_cfg: &Arc<ClientConfig>,
    host: &str,
    method: &str,
    target: &str,
    headers: &IndexMap<String, String>,
    body: &[u8],
) -> Result<MockHttpResponse> {
    let tcp = TcpStream::connect((host, 443))
        .with_context(|| format!("Connecting to upstream {host}:443"))?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));

    let server_name = ServerName::try_from(host.to_string())
        .map_err(|e| anyhow::anyhow!("Invalid SNI host {host}: {e}"))?;
    let conn = ClientConnection::new(tls_cfg.clone(), server_name)?;
    let mut tls = StreamOwned::new(conn, tcp);

    let mut wire = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n");
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("connection") {
            continue;
        }
        wire.push_str(&format!("{k}: {v}\r\n"));
    }
    wire.push_str("Connection: close\r\n\r\n");
    tls.write_all(wire.as_bytes())?;
    if !body.is_empty() {
        tls.write_all(body)?;
    }
    tls.flush()?;

    let mut reader = BufReader::new(tls);
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(502);

    let mut resp_headers = IndexMap::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.trim_end_matches(&['\r', '\n'][..]).split_once(':') {
            resp_headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_type = resp_headers
        .get("content-type")
        .cloned()
        .unwrap_or_else(|| "application/json; charset=UTF-8".to_string());
    let mut extra_headers = Vec::new();
    if let Some(ra) = resp_headers.get("retry-after") {
        extra_headers.push(("Retry-After".to_string(), ra.clone()));
    }

    let is_chunked = resp_headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let content_len = resp_headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok());

    let raw_body = if is_chunked {
        let mut out = Vec::new();
        loop {
            let mut sz_line = String::new();
            reader.read_line(&mut sz_line)?;
            let hex = sz_line.trim().split(';').next().unwrap_or("0");
            let sz = usize::from_str_radix(hex, 16).unwrap_or(0);
            if sz == 0 {
                break;
            }
            let mut chunk = vec![0u8; sz];
            reader.read_exact(&mut chunk)?;
            out.extend_from_slice(&chunk);
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
        }
        out
    } else if let Some(len) = content_len {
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

    let decoded = match resp_headers
        .get("content-encoding")
        .map(|v| v.to_ascii_lowercase())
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
    };

    Ok(MockHttpResponse {
        status,
        content_type,
        body: decoded,
        extra_headers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_fixture_sanitization_and_replay_roundtrip() {
        let resp = MockHttpResponse::json(
            200,
            &json!({
                "projectId": "secret-real-proj",
                "owner": "alice@real.example",
                "access_token": "ya29.super-secret-live-token",
                "nested": {
                    "token": "ya29.inline-token",
                    "refresh_token": "1//secret-refresh"
                }
            }),
        );
        let redaction = RedactionConfig {
            real_project: Some("secret-real-proj".into()),
            real_email: Some("alice@real.example".into()),
        };
        let fix = build_sanitized_fixture(
            "cloudresourcemanager.googleapis.com",
            "GET",
            "/v1/projects/secret-real-proj",
            BTreeMap::new(),
            &resp,
            &redaction,
        );
        assert_eq!(fix.path, "/v1/projects/demo-proj");
        let j = fix.body_json.as_ref().unwrap();
        assert_eq!(j["projectId"], "demo-proj");
        assert_eq!(j["owner"], "test@example.com");
        assert_eq!(j["access_token"], "REDACTED");
        assert_eq!(j["nested"]["token"], "ya29.REDACTED");
        assert_eq!(j["nested"]["refresh_token"], "REDACTED");

        // Round-trip save -> load -> lookup replay
        let tmp = std::env::temp_dir().join("gcloud-rs-fixture-test.json");
        fs::write(&tmp, serde_json::to_string_pretty(&vec![fix]).unwrap()).unwrap();
        let store = FixtureStore::from_file(&tmp).unwrap();
        let replayed = store
            .lookup(
                "cloudresourcemanager.googleapis.com",
                "GET",
                "/v1/projects/demo-proj",
            )
            .expect("should replay saved fixture");
        assert_eq!(replayed.status, 200);
        let parsed: Value = serde_json::from_slice(&replayed.body).unwrap();
        assert_eq!(parsed["projectId"], "demo-proj");
        let _ = fs::remove_file(tmp);
    }
}
