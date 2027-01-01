use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use indexmap::IndexMap;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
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
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    /// True when configured via explicit gcloud `proxy/{type,address,port}` properties
    /// (which set `trust_env = False` upstream and therefore ignore `NO_PROXY`).
    pub from_gcloud_config: bool,
    /// Remote DNS resolution for SOCKS4a/SOCKS5h (matches `proxy/rdns`, default `true`).
    pub rdns: bool,
}

const MAX_HEADER_LINE_BYTES: usize = 64 * 1024;
const MAX_HEADER_COUNT: usize = 1024;
const MAX_HTTP_BODY_BYTES: usize = 512 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

pub type TokenRefresher =
    Arc<dyn Fn(&RuntimeContext, &HttpClient) -> Result<Option<String>> + Send + Sync>;

pub struct HttpClient {
    tls_config: Mutex<Option<Arc<ClientConfig>>>,
    custom_ca: Option<String>,
    disable_ssl_validation: bool,
    trust_env: bool,
    gcloud_proxy: Option<ProxyConfig>,
    log_http: bool,
    log_http_redact_token: bool,
    log_http_show_request_body: bool,
    dry_run: bool,
    timeout: Duration,
    negative_timeout_raw: Option<String>,
    command_dot_path: String,
    tls_pool: Mutex<HashMap<(String, u16), StreamOwned<ClientConnection, TcpStream>>>,
    token_refresher: Mutex<Option<TokenRefresher>>,
}

impl HttpClient {
    pub fn from_context(ctx: &RuntimeContext) -> Result<Self> {
        if let Some(raw_ra) = ctx
            .config
            .get_property("metrics", "request_attribution", &ctx.flags)
            && !raw_ra.is_empty()
        {
            ctx.config.validate_property_value(
                "metrics",
                "request_attribution",
                &raw_ra,
                &ctx.command_dot_path,
            )?;
        }
        if ctx.config.get_validated_bool_for_command(
            "context_aware",
            "use_client_certificate",
            &ctx.flags,
            false,
            &ctx.command_dot_path,
        )? {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Use of client certificate requires endpoint verification agent. Run `gcloud topic client-certificate` for installation guide.".into(),
            });
        }
        let gcloud_proxy = resolve_gcloud_proxy_config(ctx)?;
        let custom_ca = ctx
            .config
            .get_property("core", "custom_ca_certs_file", &ctx.flags);
        let disable_ssl_validation = ctx.config.get_validated_bool_for_command(
            "auth",
            "disable_ssl_validation",
            &ctx.flags,
            false,
            &ctx.command_dot_path,
        )?;
        let trust_env = gcloud_proxy.is_none();
        // Eagerly validate explicit `core/custom_ca_certs_file` (including `Some("")`, matching
        // upstream `ExistingAbsoluteFilepathValidator`), while deferring `REQUESTS_CA_BUNDLE` /
        // `CURL_CA_BUNDLE` loading until an actual `https://` connection is opened.
        let eager_tls = if custom_ca.is_some() || disable_ssl_validation {
            Some(Arc::new(build_tls_config(
                custom_ca.as_deref(),
                disable_ssl_validation,
                false,
                Some(&ctx.command_dot_path),
            )?))
        } else {
            None
        };
        let log_http = ctx.config.get_validated_bool_for_command(
            "core",
            "log_http",
            &ctx.flags,
            false,
            &ctx.command_dot_path,
        )?;
        // Upstream `http.py`/`transport.py` only reads `core/log_http_redact_token` and
        // `core/log_http_show_request_body` when `core/log_http` is true.
        let (log_http_redact_token, log_http_show_request_body) = if log_http {
            (
                parse_strict_bool_prop(ctx, "core", "log_http_redact_token", true)?,
                parse_strict_bool_prop(ctx, "core", "log_http_show_request_body", false)?,
            )
        } else {
            (true, false)
        };
        let dry_run = std::env::var("CLOUDSDK_CORE_DRY_RUN").as_deref() == Ok("1");
        let mut negative_timeout_raw = None;
        let timeout_secs = match ctx.config.get_property("core", "http_timeout", &ctx.flags) {
            Some(raw) => {
                let parsed =
                    gcloud_core::parse_py_int(&raw).ok_or_else(|| GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "The property [core/http_timeout] must have an integer value: [{raw}]"
                        ),
                    })?;
                if parsed < 0 {
                    // Upstream `core/transport.py:721-722`: integer parsing happens eagerly, while
                    // negative timeout only fails when socket I/O runs (so DRY_RUN=1 succeeds).
                    negative_timeout_raw = Some(raw);
                    300.0
                } else if parsed == 0 {
                    300.0
                } else {
                    (parsed as f64).clamp(1.0, 86_400.0 * 365.0)
                }
            }
            None => 300.0,
        };
        Ok(Self {
            tls_config: Mutex::new(eager_tls),
            custom_ca,
            disable_ssl_validation,
            trust_env,
            gcloud_proxy,
            log_http,
            log_http_redact_token,
            log_http_show_request_body,
            dry_run,
            timeout: Duration::from_secs_f64(timeout_secs),
            negative_timeout_raw,
            command_dot_path: ctx.command_dot_path.clone(),
            tls_pool: Mutex::new(HashMap::new()),
            token_refresher: Mutex::new(None),
        })
    }

    fn get_or_init_tls_config(&self) -> Result<Arc<ClientConfig>> {
        let mut guard = self.tls_config.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref cfg) = *guard {
            return Ok(cfg.clone());
        }
        let cfg = Arc::new(build_tls_config(
            self.custom_ca.as_deref(),
            self.disable_ssl_validation,
            self.trust_env,
            Some(&self.command_dot_path),
        )?);
        *guard = Some(cfg.clone());
        Ok(cfg)
    }

    pub fn set_token_refresher(&self, refresher: TokenRefresher) {
        if let Ok(mut guard) = self.token_refresher.lock() {
            *guard = Some(refresher);
        }
    }

    pub fn swap_token_refresher(
        &self,
        refresher: Option<TokenRefresher>,
    ) -> Option<TokenRefresher> {
        if let Ok(mut guard) = self.token_refresher.lock() {
            std::mem::replace(&mut *guard, refresher)
        } else {
            None
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn execute_no_redirects(&self, req: &HttpRequest) -> Result<HttpResponse> {
        self.execute_once(req)
    }

    pub fn execute(&self, req: &HttpRequest) -> Result<HttpResponse> {
        let mut current = req.clone();
        for hop in 0..=MAX_REDIRECTS {
            let resp = self.execute_once(&current)?;
            if !matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                return Ok(resp);
            }
            let Some(location) = resp
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                .map(|(_, v)| v.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                return Ok(resp);
            };
            if hop == MAX_REDIRECTS {
                return Err(GcloudError::Message("Too many HTTP redirects".into()));
            }
            let prev_url = Url::parse(&current.url).map_err(|e| {
                GcloudError::Message(format!(
                    "Invalid URL '{}': {e}",
                    redact_url_secrets(&current.url)
                ))
            })?;
            let next_url = prev_url.join(&location).map_err(|e| {
                GcloudError::Message(format!(
                    "Invalid redirect Location '{}': {e}",
                    redact_url_secrets(&location)
                ))
            })?;
            if prev_url.scheme() == "https" && next_url.scheme() != "https" {
                return Err(GcloudError::Message(format!(
                    "Refusing insecure HTTPS -> {} redirect to {}",
                    next_url.scheme(),
                    redact_url_secrets(next_url.as_str())
                )));
            }
            if prev_url.scheme() == "http"
                && next_url.scheme() == "http"
                && is_loopback_host(prev_url.host_str().unwrap_or(""))
                && !is_loopback_host(next_url.host_str().unwrap_or(""))
            {
                return Err(GcloudError::Message(format!(
                    "Refusing loopback HTTP -> non-loopback HTTP redirect to {}",
                    redact_url_secrets(next_url.as_str())
                )));
            }
            let same_origin = prev_url.scheme() == next_url.scheme()
                && prev_url.host_str() == next_url.host_str()
                && prev_url.port_or_known_default() == next_url.port_or_known_default();
            // Always strip any explicit Host header so the redirected request sends the new target's Host
            current
                .headers
                .retain(|k, _| !k.eq_ignore_ascii_case("host"));
            if !same_origin {
                current.headers.retain(|k, _| !is_sensitive_header(k));
            }
            let converts_to_get = (resp.status == 303
                && !current.method.eq_ignore_ascii_case("GET")
                && !current.method.eq_ignore_ascii_case("HEAD"))
                || ((resp.status == 301 || resp.status == 302)
                    && current.method.eq_ignore_ascii_case("POST"));
            if converts_to_get {
                current.method = "GET".to_string();
                current.body.clear();
                current
                    .headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("content-type"));
                upsert_header_ci(
                    &mut current.headers,
                    "content-length".to_string(),
                    "0".to_string(),
                );
            } else if !same_origin && !current.body.is_empty() {
                return Err(GcloudError::Message(format!(
                    "Refusing cross-origin {} redirect with request body to {}",
                    resp.status,
                    redact_url_secrets(next_url.as_str())
                )));
            }
            current.url = next_url.to_string();
        }
        Err(GcloudError::Message("Too many HTTP redirects".into()))
    }

    fn execute_once(&self, req: &HttpRequest) -> Result<HttpResponse> {
        if req.url.contains('\r') || req.url.contains('\n') || req.url.contains('\0') {
            return Err(GcloudError::Message(
                "Invalid URL: contains control characters".into(),
            ));
        }
        let parsed = Url::parse(&req.url).map_err(|e| {
            GcloudError::Message(format!(
                "Invalid URL '{}': {e}",
                redact_url_secrets(&req.url)
            ))
        })?;
        let scheme = parsed.scheme();
        let host_raw = parsed.host_str().ok_or_else(|| {
            GcloudError::Message(format!(
                "URL missing host: {}",
                redact_url_secrets(&req.url)
            ))
        })?;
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

        // Build exact HTTP/1.1 wire bytes preserving exact header ordering & casing (with CRLF protection)
        let wire_bytes =
            build_http1_request_bytes(&req.method, &target, &host_header, &req.headers, &req.body)?;

        let start_time = std::time::Instant::now();
        let token_uri = is_token_uri(&req.url);
        if self.log_http {
            eprintln!("=======================");
            eprintln!("==== request start ====");
            eprintln!(
                "uri: {}",
                if self.log_http_redact_token {
                    redact_url_secrets(&req.url)
                } else {
                    req.url.clone()
                }
            );
            eprintln!("method: {}", req.method);
            eprintln!("== headers start ==");
            let mut req_hdrs_sorted: Vec<(&String, &String)> = req.headers.iter().collect();
            req_hdrs_sorted.sort_by(|a, b| a.0.cmp(b.0));
            for (k, v) in req_hdrs_sorted {
                if self.log_http_redact_token && is_sensitive_header(k) {
                    eprintln!("{k}: --- Token Redacted ---");
                } else if self.log_http_redact_token
                    && (k.eq_ignore_ascii_case("location") || k.eq_ignore_ascii_case("referer"))
                {
                    eprintln!("{k}: {}", redact_url_secrets(v));
                } else {
                    eprintln!("{k}: {v}");
                }
            }
            eprintln!("== headers end ==");
            eprintln!("== body start ==");
            if req.body.is_empty() {
                eprintln!();
            } else if self.log_http_redact_token && token_uri {
                // Upstream `core/transport.py:479-489`: `log_http_redact_token` on token URIs
                // takes strict precedence over `log_http_show_request_body`.
                eprintln!(
                    "Body redacted: Contains oauth token. Set log_http_redact_token property to false to print the body of this request."
                );
            } else if !self.log_http_show_request_body && self.log_http_redact_token {
                eprintln!(
                    "{}",
                    redact_body_secrets(&String::from_utf8_lossy(&req.body))
                );
            } else {
                eprintln!("{}", String::from_utf8_lossy(&req.body));
            }
            eprintln!("== body end ==");
            eprintln!("==== request end ====");
        }

        // Upstream `core/transport.py`: `CLOUDSDK_CORE_DRY_RUN=1` blocks outbound HTTP after
        // request logging (so `--log-http` still prints) and aborts cleanly with `DryRun`.
        if self.dry_run {
            return Err(GcloudError::DryRun);
        }
        if let Some(ref raw) = self.negative_timeout_raw {
            return Err(GcloudError::CommandError {
                command: self.command_dot_path.clone(),
                message: format!(
                    "The property [core/http_timeout] must be a non-negative integer: [{raw}]"
                ),
            });
        }

        let req_closes = req.headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("connection")
                && v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close"))
        });
        let resp = match scheme {
            "https" => self.send_https(
                host,
                host_raw,
                port,
                parsed.port(),
                &req.method,
                &wire_bytes,
                req_closes,
            )?,
            "http" => self.send_http(
                host,
                &host_header,
                port,
                &parsed,
                &req.method,
                &wire_bytes,
                req,
            )?,
            other => {
                return Err(GcloudError::Message(format!(
                    "Unsupported URL scheme: {other}"
                )));
            }
        };

        if self.log_http {
            let elapsed_secs = start_time.elapsed().as_secs_f64();
            eprintln!("---- response start ----");
            eprintln!("status: {}", resp.status);
            eprintln!("-- headers start --");
            let mut resp_hdrs_sorted: Vec<(&String, &String)> = resp.headers.iter().collect();
            resp_hdrs_sorted.sort_by(|a, b| a.0.cmp(b.0));
            for (k, v) in resp_hdrs_sorted {
                if self.log_http_redact_token && is_sensitive_header(k) {
                    eprintln!("{k}: --- Token Redacted ---");
                } else if self.log_http_redact_token
                    && (k.eq_ignore_ascii_case("location") || k.eq_ignore_ascii_case("referer"))
                {
                    eprintln!("{k}: {}", redact_url_secrets(v));
                } else {
                    eprintln!("{k}: {v}");
                }
            }
            eprintln!("-- headers end --");
            eprintln!("-- body start --");
            if resp.body.is_empty() {
                eprintln!();
            } else if self.log_http_redact_token && token_uri {
                eprintln!(
                    "Body redacted: Contains oauth token. Set log_http_redact_token property to false to print the body of this response."
                );
            } else if self.log_http_redact_token {
                let raw_body = String::from_utf8_lossy(&resp.body);
                eprintln!("{}", redact_body_secrets(&raw_body));
            } else {
                eprintln!("{}", String::from_utf8_lossy(&resp.body));
            }
            eprintln!("-- body end --");
            eprintln!(
                "total round trip time (request+response): {:.3} secs",
                elapsed_secs
            );
            eprintln!("---- response end ----");
            eprintln!("----------------------");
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
        self.api_request_inner(
            ctx,
            method,
            url,
            access_token,
            json_body,
            extra_headers,
            true,
            true,
        )
    }

    /// Execute a standard Google Cloud JSON API call without following HTTP redirects
    /// (used for credential-minting / token-exchange endpoints).
    pub fn api_request_no_redirects(
        &self,
        ctx: &RuntimeContext,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        json_body: Option<&Value>,
        extra_headers: Option<&IndexMap<String, String>>,
    ) -> Result<HttpResponse> {
        self.api_request_inner(
            ctx,
            method,
            url,
            access_token,
            json_body,
            extra_headers,
            false,
            true,
        )
    }

    /// Execute a credential-minting JSON API call without redirects and WITHOUT injecting
    /// `X-Goog-User-Project` (matches upstream `enable_resource_quota=False` on `iamcredentials`).
    pub fn api_request_no_redirects_no_quota(
        &self,
        ctx: &RuntimeContext,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        json_body: Option<&Value>,
        extra_headers: Option<&IndexMap<String, String>>,
    ) -> Result<HttpResponse> {
        self.api_request_inner(
            ctx,
            method,
            url,
            access_token,
            json_body,
            extra_headers,
            false,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn api_request_inner(
        &self,
        ctx: &RuntimeContext,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        json_body: Option<&Value>,
        extra_headers: Option<&IndexMap<String, String>>,
        follow_redirects: bool,
        enable_resource_quota: bool,
    ) -> Result<HttpResponse> {
        let body = if let Some(val) = json_body {
            python_json_dumps(val).into_bytes()
        } else {
            Vec::new()
        };

        let mut final_url = url.to_string();
        let mut injected_api_key = false;
        // Upstream `api_lib/util/apis_internal.py:222-227`: forward `core/api_key` ONLY on
        // Google Cloud API requests (not credential-minting calls where `enable_resource_quota=false`),
        // placing `key=` in the apitools global-param slot right after `alt`/`fields` and setting
        // `X-Google-Project-Override: apikey`.
        if enable_resource_quota
            && let Some(api_key) = ctx
                .config
                .get_property("core", "api_key", &ctx.flags)
                .filter(|s| !s.is_empty())
        {
            let (new_url, added) = inject_api_key_query_param(&final_url, &api_key);
            final_url = new_url;
            injected_api_key = added;
        }
        let mut headers = IndexMap::new();
        headers.insert("user-agent".to_string(), ctx.build_user_agent());
        headers.insert("accept-encoding".to_string(), "gzip, deflate".to_string());
        headers.insert("accept".to_string(), "application/json".to_string());
        headers.insert("Connection".to_string(), "keep-alive".to_string());
        if injected_api_key {
            upsert_header_ci(
                &mut headers,
                "X-Google-Project-Override".to_string(),
                "apikey".to_string(),
            );
        }
        if !body.is_empty() {
            // Exact Python requests/urllib3 header casing & order for non-empty POST/PUT/PATCH bodies
            headers.insert("Content-Length".to_string(), body.len().to_string());
            headers.insert("content-type".to_string(), "application/json".to_string());
        } else {
            headers.insert("content-length".to_string(), "0".to_string());
        }
        if let Some(trace_tok) = ctx
            .config
            .get_property("core", "trace_token", &ctx.flags)
            .filter(|s| !s.is_empty())
        {
            // Upstream transport.py sends core/trace_token in the Cookie header (automatically
            // redacted in --log-http and stripped on cross-origin redirects).
            upsert_header_ci(&mut headers, "Cookie".to_string(), trace_tok);
        }
        if let Some(reason) = ctx
            .config
            .get_property("core", "request_reason", &ctx.flags)
            .filter(|s| !s.is_empty())
        {
            upsert_header_ci(&mut headers, "X-Goog-Request-Reason".to_string(), reason);
        }
        if let Some(org_restr) = ctx
            .config
            .get_property("resource_policy", "org_restriction_header", &ctx.flags)
            .filter(|s| !s.is_empty())
        {
            upsert_header_ci(
                &mut headers,
                "X-Goog-Allowed-Resources".to_string(),
                org_restr,
            );
        }
        if let Some(auth_sel) = ctx
            .config
            .get_property("auth", "authority_selector", &ctx.flags)
            .filter(|s| !s.is_empty())
        {
            upsert_header_ci(
                &mut headers,
                "x-goog-iam-authority-selector".to_string(),
                auth_sel,
            );
        }
        if let Some(auth_tok_file) = ctx
            .config
            .get_property("auth", "authorization_token_file", &ctx.flags)
            .filter(|s| !s.is_empty())
        {
            let raw_tok =
                std::fs::read_to_string(&auth_tok_file).map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "Failed to read auth/authorization_token_file [{auth_tok_file}]: {e}"
                    ),
                })?;
            // Upstream `core/credentials/transport.py:164-182`: truthiness is checked on raw file
            // content (`if authorization_token:`), then `.strip()` is sent as the header value.
            if !raw_tok.is_empty() {
                upsert_header_ci(
                    &mut headers,
                    "x-goog-iam-authorization-token".to_string(),
                    raw_tok.trim().to_string(),
                );
            }
        }
        if let Some(extra) = extra_headers {
            for (k, v) in extra {
                if k.eq_ignore_ascii_case("transfer-encoding")
                    || k.eq_ignore_ascii_case("content-length")
                {
                    return Err(GcloudError::Message(format!(
                        "Disallowed HTTP framing header '{k}' in extra_headers"
                    )));
                }
                upsert_header_ci(&mut headers, k.clone(), v.clone());
            }
        }
        let has_auth_token = access_token.is_some_and(|t| !t.is_empty());
        let creds_disabled = ctx.config.get_validated_bool_for_command(
            "auth",
            "disable_credentials",
            &ctx.flags,
            false,
            &ctx.command_dot_path,
        )?;
        if let Some(tok) = access_token
            && !tok.is_empty()
        {
            upsert_header_ci(
                &mut headers,
                "authorization".to_string(),
                format!("Bearer {tok}"),
            );
            if !creds_disabled && let Some(metric) = resolve_cred_metric_header(ctx) {
                if let Some(existing_key) = headers
                    .keys()
                    .find(|k| k.eq_ignore_ascii_case("x-goog-api-client"))
                    .cloned()
                {
                    if let Some(val) = headers.get_mut(&existing_key)
                        && !val.split_whitespace().any(|t| t == metric)
                    {
                        if !val.is_empty() {
                            val.push(' ');
                        }
                        val.push_str(metric);
                    }
                } else {
                    headers.insert("x-goog-api-client".to_string(), metric.to_string());
                }
            }
        }
        let mut quota_fallback = false;
        if enable_resource_quota && has_auth_token && !creds_disabled {
            // L1-L3 explicit user/flag/env setting overrides L4 command-group fallback / L5 default.
            // Upstream `creds.py:1677-1688` + `requests.py:147`: explicit empty string `""`
            // (e.g. `CLOUDSDK_BILLING_QUOTA_PROJECT=""`) disables quota project header without
            // falling back to `CURRENT_PROJECT`.
            let explicit_qp =
                ctx.config
                    .get_explicit_property("billing", "quota_project", &ctx.flags);
            let effective_qp = explicit_qp
                .unwrap_or_else(|| resolve_command_quota_policy(&ctx.command_dot_path).to_string());
            // Upstream `creds.py:1678-1688` matches sentinel values case-sensitively so a real
            // lowercase project ID like `--billing-project=legacy` is sent verbatim.
            match effective_qp.as_str() {
                "LEGACY" | "" => {
                    headers.retain(|k, _| !k.eq_ignore_ascii_case("x-goog-user-project"));
                }
                "CURRENT_PROJECT" => {
                    if is_user_account_active(ctx)
                        && let Some(p) = ctx.project()
                    {
                        upsert_header_ci(&mut headers, "X-Goog-User-Project".to_string(), p);
                    }
                }
                "CURRENT_PROJECT_WITH_FALLBACK" => {
                    if is_user_account_active(ctx)
                        && let Some(p) = ctx.project()
                    {
                        upsert_header_ci(&mut headers, "X-Goog-User-Project".to_string(), p);
                        quota_fallback = true;
                    }
                }
                _ => {
                    upsert_header_ci(
                        &mut headers,
                        "X-Goog-User-Project".to_string(),
                        effective_qp,
                    );
                }
            }
        }

        let mut req = HttpRequest {
            method: method.to_string(),
            url: final_url,
            headers,
            body,
        };

        // Match Python gcloud/apitools (`http_wrapper.py:CheckResponse`): automatic exponential
        // backoff retry on HTTP 429 and transient 5xx responses across API methods, plus single
        // HTTP 401 token-refresh retry (MAX_REFRESH_ATTEMPTS = 1).
        let max_retries: u32 = 5;
        let mut attempt: u32 = 0;
        let mut refreshed_on_401 = false;
        loop {
            let resp = if follow_redirects {
                self.execute(&req)?
            } else {
                self.execute_no_redirects(&req)?
            };
            if resp.status == 401 && has_auth_token && !refreshed_on_401 {
                let refresher = self.token_refresher.lock().ok().and_then(|g| g.clone());
                if let Some(f) = refresher {
                    refreshed_on_401 = true;
                    if let Ok(Some(new_tok)) = f(ctx, self)
                        && !new_tok.is_empty()
                    {
                        upsert_header_ci(
                            &mut req.headers,
                            "authorization".to_string(),
                            format!("Bearer {new_tok}"),
                        );
                        continue;
                    }
                }
            }
            if quota_fallback && resp.status == 403 && is_user_project_denied_error(&resp) {
                quota_fallback = false;
                req.headers
                    .retain(|k, _| !k.eq_ignore_ascii_case("x-goog-user-project"));
                continue;
            }
            // Match upstream `apitools/base/py/http_wrapper.py:204-207, 221-225`:
            // retry 429, all 5xx, AND any response carrying a positive integer `Retry-After` header.
            let retry_after_secs = resp
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
                .and_then(|(_, v)| parse_retry_after_secs(v));
            let retryable = resp.status == 429
                || (500..=599).contains(&resp.status)
                || retry_after_secs.is_some_and(|s| s > 0);
            if !retryable || attempt >= max_retries {
                return Ok(resp);
            }
            let backoff_secs = retry_after_secs
                .map(|s| s.min(16))
                .unwrap_or_else(|| 1u64 << attempt.min(4));
            std::thread::sleep(Duration::from_secs(backoff_secs));
            attempt += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send_http(
        &self,
        host: &str,
        host_header: &str,
        port: u16,
        parsed: &Url,
        method: &str,
        wire_bytes: &[u8],
        req: &HttpRequest,
    ) -> Result<HttpResponse> {
        let use_proxy: Option<ProxyConfig> = if let Some(ref p) = self.gcloud_proxy {
            // Explicit gcloud `proxy/*` properties ignore NO_PROXY (`trust_env = False` upstream).
            Some(p.clone())
        } else if !should_bypass_proxy(host, parsed.port()) {
            resolve_env_proxy_for_scheme(false)?
        } else {
            None
        };
        let (mut stream, bytes_to_send) = if let Some(ref proxy) = use_proxy {
            if proxy.scheme.starts_with("socks") {
                let s = connect_via_socks_proxy(proxy, host, port, self.timeout)?;
                (s, None)
            } else {
                let s =
                    connect_with_timeout(&proxy.host, proxy.port, self.timeout).map_err(|e| {
                        GcloudError::Message(format!(
                            "Failed to connect to proxy {}:{}: {e}",
                            proxy.host, proxy.port
                        ))
                    })?;
                let _ = s.set_nodelay(true);
                s.set_read_timeout(Some(self.timeout))?;
                s.set_write_timeout(Some(self.timeout))?;
                // RFC 9110: plaintext HTTP proxy requests use normalized absolute-form target (no userinfo/fragment)
                let mut hdrs = req.headers.clone();
                if proxy.username.as_deref().is_some_and(|s| !s.is_empty())
                    || proxy.password.as_deref().is_some_and(|s| !s.is_empty())
                {
                    let u = proxy.username.as_deref().unwrap_or("");
                    let p = proxy.password.as_deref().unwrap_or("");
                    let b64 = base64_encode(format!("{u}:{p}").as_bytes());
                    upsert_header_ci(
                        &mut hdrs,
                        "Proxy-Authorization".into(),
                        format!("Basic {b64}"),
                    );
                }
                let mut abs_target =
                    format!("{}://{host_header}{}", parsed.scheme(), parsed.path());
                if parsed.path().is_empty() {
                    abs_target.push('/');
                }
                if let Some(q) = parsed.query() {
                    abs_target.push('?');
                    abs_target.push_str(q);
                }
                let abs_wire = build_http1_request_bytes(
                    &req.method,
                    &abs_target,
                    host_header,
                    &hdrs,
                    &req.body,
                )?;
                (s, Some(abs_wire))
            }
        } else {
            let s = connect_with_timeout(host, port, self.timeout).map_err(|e| {
                GcloudError::Message(format!("Failed to connect to {host}:{port}: {e}"))
            })?;
            let _ = s.set_nodelay(true);
            s.set_read_timeout(Some(self.timeout))?;
            s.set_write_timeout(Some(self.timeout))?;
            (s, None)
        };
        stream.write_all(bytes_to_send.as_deref().unwrap_or(wire_bytes))?;
        stream.flush()?;
        let (resp, _should_close) = read_http1_response(&mut stream, method)?;
        Ok(resp)
    }

    #[allow(clippy::too_many_arguments)]
    fn send_https(
        &self,
        host: &str,
        host_raw: &str,
        port: u16,
        explicit_port: Option<u16>,
        method: &str,
        wire_bytes: &[u8],
        req_closes: bool,
    ) -> Result<HttpResponse> {
        let tls_config = self.get_or_init_tls_config()?;
        let key = (host.to_string(), port);
        let is_idempotent = matches!(method, "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS");
        // Reuse existing HTTP/1.1 keep-alive TLS tunnel when available (matches Python urllib3 pool).
        // Only fall back to a fresh socket on read failure for idempotent requests so non-idempotent
        // POST/PATCH mutations are never silently duplicated.
        let maybe_pooled = self
            .tls_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        if let Some(mut pooled) = maybe_pooled
            && pooled.write_all(wire_bytes).is_ok()
            && pooled.flush().is_ok()
        {
            match read_http1_response(&mut pooled, method) {
                Ok((resp, should_close)) => {
                    if !should_close && !req_closes {
                        self.tls_pool
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key, pooled);
                    }
                    return Ok(resp);
                }
                Err(e) if !is_idempotent => return Err(e),
                Err(_) => {}
            }
        }

        let use_proxy: Option<ProxyConfig> = if let Some(ref p) = self.gcloud_proxy {
            Some(p.clone())
        } else if !should_bypass_proxy(host, explicit_port) {
            resolve_env_proxy_for_scheme(true)?
        } else {
            None
        };
        let tcp = if let Some(ref proxy) = use_proxy {
            if proxy.scheme.starts_with("socks") {
                connect_via_socks_proxy(proxy, host, port, self.timeout)?
            } else {
                let mut s =
                    connect_with_timeout(&proxy.host, proxy.port, self.timeout).map_err(|e| {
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
                if proxy.username.as_deref().is_some_and(|s| !s.is_empty())
                    || proxy.password.as_deref().is_some_and(|s| !s.is_empty())
                {
                    use std::fmt::Write as _;
                    let u = proxy.username.as_deref().unwrap_or("");
                    let p = proxy.password.as_deref().unwrap_or("");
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
                if first_line.split_whitespace().nth(1) != Some("200") {
                    return Err(GcloudError::Message(format!(
                        "Proxy CONNECT failed: {first_line}"
                    )));
                }
                s
            }
        } else {
            let s = connect_with_timeout(host, port, self.timeout).map_err(|e| {
                GcloudError::Message(format!("Failed to connect to {host}:{port}: {e}"))
            })?;
            let _ = s.set_nodelay(true);
            s.set_read_timeout(Some(self.timeout))?;
            s.set_write_timeout(Some(self.timeout))?;
            s
        };

        let server_name = ServerName::try_from(host.to_string())
            .map_err(|e| GcloudError::Message(format!("Invalid TLS server name '{host}': {e}")))?;
        let conn = ClientConnection::new(tls_config, server_name)
            .map_err(|e| GcloudError::Message(format!("TLS init failed: {e}")))?;
        let mut tls = StreamOwned::new(conn, tcp);
        tls.write_all(wire_bytes)?;
        tls.flush()?;
        let (resp, should_close) = read_http1_response(&mut tls, method)?;
        if !should_close && !req_closes {
            self.tls_pool
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, tls);
        }
        Ok(resp)
    }
}

fn validate_http_token(label: &str, s: &str) -> Result<()> {
    if s.is_empty()
        || !s.bytes().all(|b| {
            matches!(
                b,
                b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.'
                | b'0'..=b'9' | b'A'..=b'Z' | b'^' | b'_' | b'`' | b'a'..=b'z' | b'|' | b'~'
            )
        })
    {
        return Err(GcloudError::Message(format!(
            "Invalid HTTP {label}: contains disallowed characters"
        )));
    }
    Ok(())
}

fn validate_no_crlf(label: &str, s: &str) -> Result<()> {
    if s.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
        return Err(GcloudError::Message(format!(
            "Invalid HTTP {label}: contains CR, LF, or NUL byte"
        )));
    }
    Ok(())
}

fn build_http1_request_bytes(
    method: &str,
    target: &str,
    host_header: &str,
    headers: &IndexMap<String, String>,
    body: &[u8],
) -> Result<Vec<u8>> {
    validate_http_token("method", method)?;
    validate_no_crlf("request-target", target)?;
    if target.bytes().any(|b| b == b' ' || b == b'\t') {
        return Err(GcloudError::Message(
            "Invalid HTTP request-target: contains whitespace".into(),
        ));
    }
    validate_no_crlf("Host header", host_header)?;

    let mut host_count = 0usize;
    let mut cl_count = 0usize;
    for (k, v) in headers {
        validate_http_token("header name", k)?;
        validate_no_crlf("header value", v)?;
        if k.eq_ignore_ascii_case("transfer-encoding") {
            return Err(GcloudError::Message(
                "Transfer-Encoding request header is not supported by raw-body HTTP/1.1 serializer"
                    .into(),
            ));
        }
        if k.eq_ignore_ascii_case("host") {
            host_count += 1;
            if host_count > 1 {
                return Err(GcloudError::Message(
                    "Duplicate Host header in HTTP/1.1 request".into(),
                ));
            }
        }
        if k.eq_ignore_ascii_case("content-length") {
            cl_count += 1;
            if cl_count > 1 {
                return Err(GcloudError::Message(
                    "Duplicate Content-Length header in HTTP/1.1 request".into(),
                ));
            }
            let vt = v.trim();
            if vt.is_empty() || !vt.bytes().all(|b| b.is_ascii_digit()) {
                return Err(GcloudError::Message(format!(
                    "Invalid Content-Length request header: '{v}'"
                )));
            }
            let parsed = vt.parse::<usize>().map_err(|_| {
                GcloudError::Message(format!("Invalid Content-Length request header: '{v}'"))
            })?;
            if parsed != body.len() {
                return Err(GcloudError::Message(format!(
                    "Content-Length header ({parsed}) does not match body length ({})",
                    body.len()
                )));
            }
        }
    }

    let mut out = Vec::with_capacity(512 + body.len());
    out.extend_from_slice(method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(target.as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\n");

    if host_count == 0 {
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
    // RFC 9110 §8.6: always emit `Content-Length` for non-empty bodies AND empty-body POST/PUT/PATCH
    // (required by strict servers such as AWS IMDSv2 `PUT /latest/api/token` which return HTTP 411).
    if cl_count == 0 && (!body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH")) {
        out.extend_from_slice(b"Content-Length: ");
        out.extend_from_slice(body.len().to_string().as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    Ok(out)
}

fn connect_with_timeout(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let addrs: Vec<_> = (host, port).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("Could not resolve {host}:{port}"),
        ));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err
        .unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::TimedOut, "Connection failed")))
}

fn upsert_header_ci(headers: &mut IndexMap<String, String>, key: String, val: String) {
    if let Some(existing_key) = headers
        .keys()
        .find(|k| k.eq_ignore_ascii_case(&key))
        .cloned()
    {
        headers.insert(existing_key, val);
    } else {
        headers.insert(key, val);
    }
}

fn is_loopback_host(host: &str) -> bool {
    let clean = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
        .trim_end_matches('.');
    if clean.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match clean.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(std::net::IpAddr::V6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

fn is_sensitive_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("proxy-authorization")
        || name.eq_ignore_ascii_case("x-serverless-authorization")
        || name.eq_ignore_ascii_case("x-goog-api-key")
        || name.eq_ignore_ascii_case("x-goog-encryption-key")
        || name.eq_ignore_ascii_case("x-goog-copy-source-encryption-key")
        || name.eq_ignore_ascii_case("x-goog-iam-authorization-token")
        || name.eq_ignore_ascii_case("x-aws-ec2-metadata-token")
        || name.eq_ignore_ascii_case("x-amz-security-token")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("set-cookie")
}

fn is_sensitive_body_key(key: &str) -> bool {
    let kl = key.to_ascii_lowercase();
    matches!(
        kl.as_str(),
        "token"
            | "accesstoken"
            | "access_token"
            | "idtoken"
            | "id_token"
            | "refreshtoken"
            | "refresh_token"
            | "privatekeydata"
            | "private_key"
            | "privatekey"
            | "secretdata"
            | "secretaccesskey"
            | "secret_access_key"
            | "plaintext"
            | "signedjwt"
            | "signedblob"
            | "keystring"
            | "client_secret"
            | "clientsecret"
            | "client_assertion"
            | "clientassertion"
            | "password"
            | "assertion"
            | "subject_token"
            | "subjecttoken"
            | "rapt_token"
            | "rapttoken"
            | "security_token"
            | "securitytoken"
            | "session_token"
            | "sessiontoken"
    )
}

fn is_token_uri(uri: &str) -> bool {
    let low = uri.to_ascii_lowercase();
    low.contains("/oauth2/v4/token")
        || low.contains("/oauth2/v3/token")
        || low.contains("/o/oauth2/token")
        || low.contains("/v1/token")
        || low.contains("oauth2.googleapis.com/token")
        || (low.contains("oauth2.") && low.contains("/token"))
        || low.contains("/latest/api/token")
        || low.contains(":generateaccesstoken")
        || low.contains(":generateidtoken")
        || low.contains("/computemetadata/v1/instance/service-accounts/")
}

fn redact_parsed_url_in_place(u: &mut Url) {
    if !u.username().is_empty() || u.password().is_some() {
        let _ = u.set_username("---");
        let _ = u.set_password(Some("---"));
    }
    if u.query().is_some() {
        let pairs: Vec<(String, String)> = u
            .query_pairs()
            .map(|(k, v)| {
                let kl = k.to_ascii_lowercase();
                if is_sensitive_body_key(&kl)
                    || matches!(
                        kl.as_str(),
                        "code" | "key" | "signature" | "x-goog-signature" | "x-goog-credential"
                    )
                {
                    (k.into_owned(), "---".to_string())
                } else {
                    (k.into_owned(), v.into_owned())
                }
            })
            .collect();
        let mut qp = u.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
    if let Some(frag) = u.fragment().map(str::to_string) {
        u.set_fragment(Some(&redact_form_secrets(&frag)));
    }
}

pub fn redact_url_secrets(raw_url: &str) -> String {
    if let Ok(mut u) = Url::parse(raw_url) {
        redact_parsed_url_in_place(&mut u);
        return u.to_string();
    }
    // Handle relative URLs (e.g. `Location: /oauth/callback?code=SECRET#access_token=Y`)
    const DUMMY_ORIGIN: &str = "http://relative.invalid";
    if let Ok(base) = Url::parse(DUMMY_ORIGIN)
        && let Ok(mut u) = base.join(raw_url)
    {
        redact_parsed_url_in_place(&mut u);
        let full = u.to_string();
        if let Some(rel) = full.strip_prefix(DUMMY_ORIGIN) {
            return rel.to_string();
        }
        return full;
    }
    // Fallback for unparseable URLs: redact any authority userinfo (`://user:pass@` or `//user:pass@`)
    // before query/fragment redaction.
    let mut sanitized = raw_url.to_string();
    let auth_start = sanitized
        .find("://")
        .map(|p| p + 3)
        .or_else(|| sanitized.starts_with("//").then_some(2));
    if let Some(auth_start) = auth_start {
        let auth_end = sanitized[auth_start..]
            .find(['/', '?', '#'])
            .map(|i| auth_start + i)
            .unwrap_or(sanitized.len());
        if let Some(at_rel) = sanitized[auth_start..auth_end].rfind('@') {
            sanitized.replace_range(auth_start..auth_start + at_rel, "---:---");
        }
    }
    redact_form_secrets(&sanitized)
}

fn redact_json_value(val: &mut Value, parent_key: Option<&str>, redacted: &mut bool) {
    match val {
        Value::Object(map) => {
            let in_secret_payload = parent_key.is_some_and(|p| p.eq_ignore_ascii_case("payload"));
            for (k, v) in map.iter_mut() {
                if is_sensitive_body_key(k) || (in_secret_payload && k.eq_ignore_ascii_case("data"))
                {
                    if !v.is_null() {
                        *v = Value::String("---".to_string());
                        *redacted = true;
                    }
                } else {
                    redact_json_value(v, Some(k), redacted);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                redact_json_value(item, parent_key, redacted);
            }
        }
        _ => {}
    }
}

pub fn redact_body_secrets(raw_body: &str) -> String {
    let trimmed = raw_body.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(mut val) = serde_json::from_str::<Value>(trimmed)
    {
        let mut redacted = false;
        redact_json_value(&mut val, None, &mut redacted);
        if !redacted {
            // Upstream `transport.py`: do not reformat/pretty-print JSON bodies that contain no secrets.
            return raw_body.to_string();
        }
        return if raw_body.contains('\n') {
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw_body.to_string())
        } else {
            serde_json::to_string(&val).unwrap_or_else(|_| raw_body.to_string())
        };
    }
    // Fallback redaction for form-urlencoded, mixed form+JSON, NDJSON, multipart, or truncated bodies:
    // always run case-insensitive inline JSON key redaction AND form key=value redaction.
    let mut out_lines = Vec::new();
    for line in raw_body.lines() {
        let lt = line.trim();
        if (lt.starts_with('{') || lt.starts_with('['))
            && let Ok(mut val) = serde_json::from_str::<Value>(lt)
        {
            let mut redacted = false;
            redact_json_value(&mut val, None, &mut redacted);
            if !redacted {
                out_lines.push(line.to_string());
            } else {
                out_lines.push(serde_json::to_string(&val).unwrap_or_else(|_| line.to_string()));
            }
        } else {
            let step1 = redact_inline_json_keys(line);
            let step2 = if step1.contains('=') {
                redact_form_secrets(&step1)
            } else {
                step1
            };
            out_lines.push(step2);
        }
    }
    out_lines.join("\n")
}

fn redact_inline_json_keys(line: &str) -> String {
    // Case-insensitively redact any `"<sensitive_key>" : "<value>"` JSON pair on the line
    // using an escape-aware string scanner so `\"` inside preceding string values never desyncs.
    let mut out = line.to_string();
    let mut idx = 0usize;
    while idx < out.len() {
        let Some(rel_open) = out[idx..].find('"') else {
            break;
        };
        let key_open = idx + rel_open;
        let key_close = {
            let bytes = out.as_bytes();
            let mut i = key_open + 1;
            let mut escaped = false;
            let mut found = None;
            while i < bytes.len() {
                if escaped {
                    escaped = false;
                } else if bytes[i] == b'\\' {
                    escaped = true;
                } else if bytes[i] == b'"' {
                    found = Some(i);
                    break;
                }
                i += 1;
            }
            match found {
                Some(pos) => pos,
                None => break,
            }
        };
        let raw_key = &out[key_open + 1..key_close];
        let decoded_key: Option<String> = if raw_key.contains('\\') {
            serde_json::from_str::<String>(&out[key_open..=key_close]).ok()
        } else {
            None
        };
        let key_to_check = decoded_key.as_deref().unwrap_or(raw_key);
        if !key_to_check.is_empty() && is_sensitive_body_key(key_to_check) {
            let after_key = &out[key_close + 1..];
            let ws_before_colon = after_key.len() - after_key.trim_start().len();
            let colon_pos = key_close + 1 + ws_before_colon;
            if out.as_bytes().get(colon_pos) == Some(&b':') {
                let after_colon = &out[colon_pos + 1..];
                let ws_after_colon = after_colon.len() - after_colon.trim_start().len();
                let q_pos = colon_pos + 1 + ws_after_colon;
                if out.as_bytes().get(q_pos) == Some(&b'"') {
                    let bytes = out.as_bytes();
                    let mut i = q_pos + 1;
                    let mut escaped = false;
                    while i < bytes.len() {
                        if escaped {
                            escaped = false;
                        } else if bytes[i] == b'\\' {
                            escaped = true;
                        } else if bytes[i] == b'"' {
                            break;
                        }
                        i += 1;
                    }
                    let end = (i + 1).min(out.len());
                    out.replace_range(q_pos..end, "\"---\"");
                    idx = q_pos + 5;
                    continue;
                }
            }
        }
        idx = key_close + 1;
    }
    out
}

fn redact_form_secrets(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut seg_start = 0usize;
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i <= bytes.len() {
        let is_delim = i == bytes.len() || matches!(bytes[i], b'&' | b'?' | b'#');
        if is_delim {
            let pair = &body[seg_start..i];
            if let Some((k, _)) = pair.split_once('=') {
                let trimmed_k = k.trim();
                let decoded_k = percent_encoding::percent_decode_str(trimmed_k)
                    .decode_utf8_lossy()
                    .into_owned();
                if is_sensitive_body_key(trimmed_k)
                    || is_sensitive_body_key(&decoded_k)
                    || matches!(
                        decoded_k.to_ascii_lowercase().as_str(),
                        "code" | "key" | "signature" | "x-goog-signature" | "x-goog-credential"
                    )
                {
                    out.push_str(k);
                    out.push_str("=---");
                } else {
                    out.push_str(pair);
                }
            } else {
                out.push_str(pair);
            }
            if i < bytes.len() {
                out.push(bytes[i] as char);
            }
            seg_start = i + 1;
        }
        i += 1;
    }
    out
}

fn read_line_bounded<R: BufRead>(reader: &mut R, max_len: usize) -> Result<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_len + 1) as u64);
    let n = limited.read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_len {
        return Err(GcloudError::Message(
            "HTTP header or chunk line exceeds maximum allowed length".into(),
        ));
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn read_exact_bounded<R: Read>(reader: &mut R, len: usize) -> Result<Vec<u8>> {
    if len > MAX_HTTP_BODY_BYTES {
        return Err(GcloudError::Message(format!(
            "HTTP response body length {len} exceeds maximum limit of {MAX_HTTP_BODY_BYTES} bytes"
        )));
    }
    let mut out = Vec::with_capacity(len.min(64 * 1024));
    let mut remaining = len;
    let mut chunk = [0u8; 16384];
    while remaining > 0 {
        let to_read = remaining.min(chunk.len());
        let n = reader.read(&mut chunk[..to_read])?;
        if n == 0 {
            return Err(GcloudError::Message(
                "Unexpected EOF reading HTTP response body".into(),
            ));
        }
        out.extend_from_slice(&chunk[..n]);
        remaining -= n;
    }
    Ok(out)
}

fn read_to_end_bounded<R: Read>(reader: &mut R, max_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut limited = reader.take((max_len as u64).saturating_add(1));
    limited.read_to_end(&mut out)?;
    if out.len() > max_len {
        return Err(GcloudError::Message(format!(
            "HTTP response body exceeds maximum limit of {max_len} bytes"
        )));
    }
    Ok(out)
}

fn read_http1_response<R: Read>(stream: &mut R, method: &str) -> Result<(HttpResponse, bool)> {
    const MAX_INTERIM_RESPONSES: usize = 16;
    let mut reader = BufReader::new(stream);
    let mut interim_count = 0usize;
    let (http_ver, status, reason, headers) = loop {
        let status_line =
            read_line_bounded(&mut reader, MAX_HEADER_LINE_BYTES)?.ok_or_else(|| {
                GcloudError::Message("Unexpected EOF reading HTTP status line".into())
            })?;
        let status_line = status_line.trim_end_matches(&['\r', '\n'][..]);
        let mut parts = status_line.splitn(3, ' ');
        let http_ver = parts.next().unwrap_or("HTTP/1.1").to_string();
        let status: u16 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(|| {
            GcloudError::Message(format!("Malformed HTTP status line: {status_line}"))
        })?;
        let reason = parts.next().unwrap_or("").to_string();

        let mut headers: IndexMap<String, String> = IndexMap::new();
        let mut header_count = 0usize;
        let mut saw_header_terminator = false;
        while let Some(line) = read_line_bounded(&mut reader, MAX_HEADER_LINE_BYTES)? {
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                saw_header_terminator = true;
                break;
            }
            header_count += 1;
            if header_count > MAX_HEADER_COUNT {
                return Err(GcloudError::Message(
                    "HTTP response exceeded maximum header count".into(),
                ));
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().to_string();
                if key == "location" {
                    // RFC 9110: Location is a singleton URI-reference, never comma-joined.
                    headers.entry(key).or_insert(val);
                } else if let Some(existing) = headers.get_mut(&key) {
                    existing.push_str(", ");
                    existing.push_str(&val);
                } else {
                    headers.insert(key, val);
                }
            }
        }
        if !saw_header_terminator {
            return Err(GcloudError::Message(
                "Unexpected EOF reading HTTP response headers".into(),
            ));
        }
        // RFC 9110: skip 1xx interim responses (e.g. `100 Continue`) and read the final response
        if (100..200).contains(&status) && status != 101 {
            interim_count += 1;
            if interim_count > MAX_INTERIM_RESPONSES {
                return Err(GcloudError::Message(
                    "HTTP response exceeded maximum 1xx interim responses".into(),
                ));
            }
            continue;
        }
        break (http_ver, status, reason, headers);
    };

    let te_tokens: Vec<String> = headers
        .get("transfer-encoding")
        .map(|v| {
            v.split(',')
                .map(|t| t.trim().to_ascii_lowercase())
                .filter(|t| !t.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let has_te = !te_tokens.is_empty();
    let is_chunked = te_tokens.last().map(|s| s.as_str()) == Some("chunked");
    let content_length = if let Some(raw_cl) = headers.get("content-length") {
        let mut parsed_cl: Option<usize> = None;
        for part in raw_cl.split(',') {
            let t = part.trim();
            if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
                return Err(GcloudError::Message(format!(
                    "Malformed Content-Length header: '{raw_cl}'"
                )));
            }
            let n = t.parse::<usize>().map_err(|_| {
                GcloudError::Message(format!("Malformed Content-Length header: '{raw_cl}'"))
            })?;
            if let Some(prev) = parsed_cl
                && prev != n
            {
                return Err(GcloudError::Message(format!(
                    "Conflicting Content-Length headers: '{raw_cl}'"
                )));
            }
            parsed_cl = Some(n);
        }
        parsed_cl
    } else {
        None
    };

    let conn_tokens: Vec<String> = headers
        .get("connection")
        .map(|v| {
            v.split(',')
                .map(|t| t.trim().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    // RFC 9112 §6.3: if both Transfer-Encoding and Content-Length are present, do not reuse the connection.
    let mut should_close = (has_te && content_length.is_some())
        || conn_tokens.iter().any(|t| t == "close")
        || (!http_ver.eq_ignore_ascii_case("HTTP/1.1")
            && !conn_tokens.iter().any(|t| t == "keep-alive"));

    let no_body =
        method.eq_ignore_ascii_case("HEAD") || status == 101 || status == 204 || status == 304;
    if status == 101 {
        should_close = true;
    }
    let raw_body = if no_body {
        Vec::new()
    } else if is_chunked {
        read_chunked_body(&mut reader)?
    } else if has_te {
        // Non-chunked Transfer-Encoding: ignore Content-Length and read until EOF (RFC 9112 §6.3)
        should_close = true;
        read_to_end_bounded(&mut reader, MAX_HTTP_BODY_BYTES)?
    } else if let Some(len) = content_length {
        read_exact_bounded(&mut reader, len)?
    } else {
        should_close = true;
        read_to_end_bounded(&mut reader, MAX_HTTP_BODY_BYTES)?
    };
    if !reader.buffer().is_empty() {
        // Unconsumed trailing bytes in BufReader would desynchronize a pooled keep-alive socket.
        should_close = true;
    }

    let body = if raw_body.is_empty() {
        raw_body
    } else {
        match headers
            .get("content-encoding")
            .map(|s| s.to_ascii_lowercase())
        {
            Some(ref enc) if enc.contains("gzip") => {
                let mut dec = MultiGzDecoder::new(raw_body.as_slice());
                read_to_end_bounded(&mut dec, MAX_HTTP_BODY_BYTES)?
            }
            Some(ref enc) if enc.contains("deflate") => {
                let mut dec = ZlibDecoder::new(raw_body.as_slice());
                match read_to_end_bounded(&mut dec, MAX_HTTP_BODY_BYTES) {
                    Ok(decoded) => decoded,
                    Err(_) => {
                        let mut raw_dec = DeflateDecoder::new(raw_body.as_slice());
                        read_to_end_bounded(&mut raw_dec, MAX_HTTP_BODY_BYTES)?
                    }
                }
            }
            _ => raw_body,
        }
    };

    Ok((
        HttpResponse {
            status,
            reason,
            headers,
            body,
        },
        should_close,
    ))
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let Some(line) = read_line_bounded(reader, MAX_HEADER_LINE_BYTES)? else {
            return Err(GcloudError::Message(
                "Unexpected EOF reading HTTP chunk size".into(),
            ));
        };
        let hex_len = line.trim().split(';').next().unwrap_or("").trim();
        if hex_len.is_empty() || !hex_len.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GcloudError::Message(format!(
                "Invalid chunk size '{hex_len}'"
            )));
        }
        let len = usize::from_str_radix(hex_len, 16)
            .map_err(|e| GcloudError::Message(format!("Invalid chunk size '{hex_len}': {e}")))?;
        if len == 0 {
            // Drain any optional HTTP trailers until the terminating blank CRLF line
            let mut trailer_count = 0usize;
            let mut saw_trailer_end = false;
            while let Some(end) = read_line_bounded(reader, MAX_HEADER_LINE_BYTES)? {
                if end == "\r\n" || end == "\n" {
                    saw_trailer_end = true;
                    break;
                }
                trailer_count += 1;
                if trailer_count > MAX_HEADER_COUNT {
                    return Err(GcloudError::Message(
                        "HTTP chunked trailers exceeded maximum count".into(),
                    ));
                }
            }
            if !saw_trailer_end {
                return Err(GcloudError::Message(
                    "Unexpected EOF reading HTTP chunked terminator".into(),
                ));
            }
            break;
        }
        if out.len().saturating_add(len) > MAX_HTTP_BODY_BYTES {
            return Err(GcloudError::Message(format!(
                "Chunked HTTP body exceeds maximum limit of {MAX_HTTP_BODY_BYTES} bytes"
            )));
        }
        let chunk = read_exact_bounded(reader, len)?;
        out.extend_from_slice(&chunk);
        // Consume CRLF (or LF) after chunk
        let mut cr = [0u8; 1];
        reader.read_exact(&mut cr)?;
        if cr[0] == b'\r' {
            let mut lf = [0u8; 1];
            reader.read_exact(&mut lf)?;
            if lf[0] != b'\n' {
                return Err(GcloudError::Message(
                    "Malformed chunk terminator (expected CRLF)".into(),
                ));
            }
        } else if cr[0] != b'\n' {
            return Err(GcloudError::Message(
                "Malformed chunk terminator (expected CRLF)".into(),
            ));
        }
    }
    Ok(out)
}

#[derive(Debug)]
struct NoCertificateVerification;

#[allow(deprecated)]
impl rustls::client::danger::ServerCertVerifier for NoCertificateVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[allow(deprecated)]
fn build_tls_config(
    custom_ca_file: Option<&str>,
    disable_ssl_validation: bool,
    trust_env: bool,
    command: Option<&str>,
) -> Result<ClientConfig> {
    let make_err = |msg: String| match command {
        Some(cmd) => GcloudError::CommandError {
            command: cmd.to_string(),
            message: msg,
        },
        None => GcloudError::Message(msg),
    };
    // Upstream `core/properties/validators.py:112-119` (`ExistingAbsoluteFilepathValidator`):
    // checks `os.path.isfile` BEFORE `os.path.isabs`, and validates before `disable_ssl_validation`.
    if let Some(ca_path) = custom_ca_file {
        if !Path::new(ca_path).is_file() {
            return Err(make_err(
                "Invalid value for property [core/custom_ca_certs_file]: The provided path must exist."
                    .to_string(),
            ));
        }
        if !Path::new(ca_path).is_absolute() {
            return Err(make_err(
                "Invalid value for property [core/custom_ca_certs_file]: The provided path must be absolute."
                    .to_string(),
            ));
        }
    }
    if disable_ssl_validation {
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| GcloudError::Message(format!("TLS config error: {e}")))?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(NoCertificateVerification))
                .with_no_client_auth();
        return Ok(config);
    }
    // Upstream `requests/sessions.py:766-771`: when `core/custom_ca_certs_file` is unset and
    // `trust_env` is true (no explicit gcloud proxy/* overrides), honor `REQUESTS_CA_BUNDLE`
    // then `CURL_CA_BUNDLE`.
    let env_ca_file = if custom_ca_file.is_none() && trust_env {
        std::env::var("REQUESTS_CA_BUNDLE")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("CURL_CA_BUNDLE")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
    } else {
        None
    };
    let effective_ca = custom_ca_file.or(env_ca_file.as_deref());
    let mut root_store = RootCertStore::empty();
    if let Some(ca_path) = effective_ca
        && !ca_path.is_empty()
    {
        let file = File::open(ca_path).map_err(|e| {
            GcloudError::Message(format!(
                "Could not find a suitable TLS CA certificate bundle, invalid path: {ca_path} ({e})"
            ))
        })?;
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

fn parse_strict_bool_prop(
    ctx: &RuntimeContext,
    section: &str,
    name: &str,
    default_val: bool,
) -> Result<bool> {
    ctx.config.get_validated_bool_for_command(
        section,
        name,
        &ctx.flags,
        default_val,
        &ctx.command_dot_path,
    )
}

fn resolve_gcloud_proxy_config(ctx: &RuntimeContext) -> Result<Option<ProxyConfig>> {
    let cmd_err = |message: String| GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message,
    };
    // Upstream `proxy_config.py:37-49` + `http_proxy_types.py:IsProxyConfigured`:
    // do NOT trim whitespace-only `proxy/address` to None — `"   "` is truthy and MUST
    // trigger partial-proxy validation failure rather than silently bypassing.
    let proxy_addr = ctx
        .config
        .get_property("proxy", "address", &ctx.flags)
        .filter(|s| !s.is_empty());
    // Do NOT silently swallow empty string `""` for `proxy/port` or `proxy/type`:
    // upstream validates `Some("")` and raises InvalidValueError.
    let proxy_port_raw = ctx.config.get_property("proxy", "port", &ctx.flags);
    let proxy_type_raw = ctx.config.get_property("proxy", "type", &ctx.flags);

    // Upstream `proxy_config.py:37-60`: validate individual proxy properties BEFORE
    // checking all-or-none completeness!
    if let Some(ref ptype) = proxy_type_raw
        && !matches!(
            ptype.as_str(),
            "http" | "http_no_tunnel" | "socks4" | "socks5"
        )
    {
        return Err(cmd_err(format!(
            "Invalid value for property [proxy/type]: [{ptype}] is not one of ['http', 'http_no_tunnel', 'socks4', 'socks5']."
        )));
    }
    let parsed_port_i64 = if let Some(ref port_str) = proxy_port_raw {
        let p_i64 = gcloud_core::parse_py_int(port_str).ok_or_else(|| {
            cmd_err(format!(
                "The property [proxy/port] must have an integer value: [{port_str}]"
            ))
        })?;
        // Upstream `proxy_config.py` + `http_proxy_types.py:IsProxyConfigured`:
        // `proxy/port = 0` is falsy (treated as unset when checking proxy completeness).
        if p_i64 == 0 { None } else { Some(p_i64) }
    } else {
        None
    };

    if proxy_addr.is_some() || parsed_port_i64.is_some() || proxy_type_raw.is_some() {
        // Match upstream http_proxy.py: require all three of proxy/type, proxy/address, proxy/port
        // BEFORE checking port range (fail closed instead of silently falling back to direct/env).
        let (Some(ptype), Some(addr), Some(port_i64)) =
            (proxy_type_raw.as_deref(), proxy_addr, parsed_port_i64)
        else {
            return Err(cmd_err(
                "Please set all or none of the following properties: proxy/type, proxy/address and proxy/port"
                    .into(),
            ));
        };
        let port = if (1..=65535).contains(&port_i64) {
            port_i64 as u16
        } else {
            return Err(cmd_err(format!(
                "The property [proxy/port] must have a valid port value (1-65535): [{port_i64}]"
            )));
        };
        let rdns = parse_strict_bool_prop(ctx, "proxy", "rdns", true)?;
        let scheme = match ptype {
            "socks4" => {
                if rdns {
                    "socks4a"
                } else {
                    "socks4"
                }
            }
            "socks5" => {
                if rdns {
                    "socks5h"
                } else {
                    "socks5"
                }
            }
            _ => "http",
        };
        let clean_addr = addr
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(&addr);
        return Ok(Some(ProxyConfig {
            scheme: scheme.to_string(),
            host: clean_addr.to_string(),
            port,
            username: ctx
                .config
                .get_property("proxy", "username", &ctx.flags)
                .filter(|s| !s.is_empty()),
            password: ctx
                .config
                .get_property("proxy", "password", &ctx.flags)
                .filter(|s| !s.is_empty()),
            from_gcloud_config: true,
            rdns,
        }));
    }
    Ok(None)
}

fn resolve_env_proxy_for_scheme(is_https: bool) -> Result<Option<ProxyConfig>> {
    // Match Python `urllib.request.getproxies_environment()`: within each tier (scheme-specific,
    // then `all_proxy`), if the lowercase env var is present it exclusively overrides the
    // uppercase var (so `https_proxy=""` explicitly clears `HTTPS_PROXY`).
    let tiers: &[(&str, &str)] = if is_https {
        &[("https_proxy", "HTTPS_PROXY"), ("all_proxy", "ALL_PROXY")]
    } else {
        &[("http_proxy", "HTTP_PROXY"), ("all_proxy", "ALL_PROXY")]
    };
    for &(lower_var, upper_var) in tiers {
        let (env_var, raw) = if let Ok(v) = std::env::var(lower_var) {
            (lower_var, v)
        } else if let Ok(v) = std::env::var(upper_var) {
            (upper_var, v)
        } else {
            continue;
        };
        let val = raw.trim();
        if val.is_empty() {
            continue;
        }
        let normalized = if val.contains("://") {
            val.to_string()
        } else {
            format!("http://{val}")
        };
        let u = Url::parse(&normalized)
            .map_err(|e| GcloudError::Message(format!("Invalid proxy URL in {env_var}: {e}")))?;
        let scheme = u.scheme().to_ascii_lowercase();
        if !matches!(
            scheme.as_str(),
            "http" | "socks4" | "socks4a" | "socks5" | "socks5h"
        ) {
            return Err(GcloudError::Message(format!(
                "Unsupported proxy scheme '{scheme}' in {env_var}: refusing to downgrade proxy connection to plaintext HTTP"
            )));
        }
        let h = u.host_str().ok_or_else(|| {
            GcloudError::Message(format!("Proxy URL in {env_var} is missing host"))
        })?;
        let p = u
            .port_or_known_default()
            .or_else(|| {
                matches!(scheme.as_str(), "socks4" | "socks4a" | "socks5" | "socks5h")
                    .then_some(1080)
            })
            .filter(|&p| p >= 1)
            .ok_or_else(|| {
                GcloudError::Message(format!(
                    "Proxy URL in {env_var} has missing or invalid port"
                ))
            })?;
        let clean_h = h
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(h);
        let rdns = matches!(scheme.as_str(), "socks4a" | "socks5h");
        return Ok(Some(ProxyConfig {
            scheme,
            host: clean_h.to_string(),
            port: p,
            username: if u.username().is_empty() {
                None
            } else {
                Some(
                    percent_encoding::percent_decode_str(u.username())
                        .decode_utf8_lossy()
                        .into_owned(),
                )
            },
            password: u.password().map(|s| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .into_owned()
            }),
            from_gcloud_config: false,
            rdns,
        }));
    }
    Ok(None)
}

fn connect_via_socks_proxy(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
) -> Result<TcpStream> {
    let mut s = connect_with_timeout(&proxy.host, proxy.port, timeout).map_err(|e| {
        GcloudError::Message(format!(
            "Failed to connect to SOCKS proxy {}:{}: {e}",
            proxy.host, proxy.port
        ))
    })?;
    let _ = s.set_nodelay(true);
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;

    if proxy.scheme == "socks4" || proxy.scheme == "socks4a" {
        let mut req = Vec::with_capacity(64);
        req.push(0x04); // VER = 4
        req.push(0x01); // CMD = CONNECT
        req.extend_from_slice(&target_port.to_be_bytes());
        let user = proxy.username.as_deref().unwrap_or("");
        if let Ok(ipv4) = target_host.parse::<std::net::Ipv4Addr>() {
            req.extend_from_slice(&ipv4.octets());
            req.extend_from_slice(user.as_bytes());
            req.push(0x00);
        } else if proxy.scheme == "socks4a" || proxy.rdns {
            req.extend_from_slice(&[0, 0, 0, 1]);
            req.extend_from_slice(user.as_bytes());
            req.push(0x00);
            req.extend_from_slice(target_host.as_bytes());
            req.push(0x00);
        } else {
            let addr = (target_host, target_port)
                .to_socket_addrs()?
                .find_map(|a| match a {
                    std::net::SocketAddr::V4(v4) => Some(*v4.ip()),
                    _ => None,
                })
                .ok_or_else(|| {
                    GcloudError::Message(format!(
                        "SOCKS4 proxy requires IPv4 address for {target_host}"
                    ))
                })?;
            req.extend_from_slice(&addr.octets());
            req.extend_from_slice(user.as_bytes());
            req.push(0x00);
        }
        s.write_all(&req)?;
        s.flush()?;
        let mut resp = [0u8; 8];
        s.read_exact(&mut resp)?;
        if resp[1] != 0x5A {
            return Err(GcloudError::Message(format!(
                "SOCKS4 proxy CONNECT rejected (code 0x{:02x})",
                resp[1]
            )));
        }
        return Ok(s);
    }

    // SOCKS5 / SOCKS5h (RFC 1928 + RFC 1929 username/password auth)
    let has_auth = proxy.username.as_deref().is_some_and(|u| !u.is_empty())
        || proxy.password.as_deref().is_some_and(|p| !p.is_empty());
    if has_auth {
        s.write_all(&[0x05, 0x02, 0x00, 0x02])?;
    } else {
        s.write_all(&[0x05, 0x01, 0x00])?;
    }
    s.flush()?;
    let mut greet = [0u8; 2];
    s.read_exact(&mut greet)?;
    if greet[0] != 0x05 {
        return Err(GcloudError::Message("Invalid SOCKS5 proxy response".into()));
    }
    match greet[1] {
        0x00 => {}
        0x02 => {
            let u = proxy.username.as_deref().unwrap_or("").as_bytes();
            let p = proxy.password.as_deref().unwrap_or("").as_bytes();
            if u.len() > 255 || p.len() > 255 {
                return Err(GcloudError::Message(
                    "SOCKS5 credentials exceed 255 bytes".into(),
                ));
            }
            let mut auth_req = Vec::with_capacity(3 + u.len() + p.len());
            auth_req.push(0x01);
            auth_req.push(u.len() as u8);
            auth_req.extend_from_slice(u);
            auth_req.push(p.len() as u8);
            auth_req.extend_from_slice(p);
            s.write_all(&auth_req)?;
            s.flush()?;
            let mut auth_resp = [0u8; 2];
            s.read_exact(&mut auth_resp)?;
            if auth_resp[1] != 0x00 {
                return Err(GcloudError::Message("SOCKS5 authentication failed".into()));
            }
        }
        other => {
            return Err(GcloudError::Message(format!(
                "SOCKS5 proxy auth method 0x{other:02x} unsupported"
            )));
        }
    }
    let mut req = vec![0x05, 0x01, 0x00];
    if let Ok(ipv4) = target_host.parse::<std::net::Ipv4Addr>() {
        req.push(0x01);
        req.extend_from_slice(&ipv4.octets());
    } else if let Ok(ipv6) = target_host.parse::<std::net::Ipv6Addr>() {
        req.push(0x04);
        req.extend_from_slice(&ipv6.octets());
    } else if proxy.scheme == "socks5h" || proxy.rdns {
        let hb = target_host.as_bytes();
        if hb.len() > 255 {
            return Err(GcloudError::Message(
                "Target hostname too long for SOCKS5".into(),
            ));
        }
        req.push(0x03);
        req.push(hb.len() as u8);
        req.extend_from_slice(hb);
    } else {
        let addr = (target_host, target_port)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| {
                GcloudError::Message(format!("Failed to resolve {target_host} for SOCKS5"))
            })?;
        match addr {
            std::net::SocketAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.ip().octets());
            }
            std::net::SocketAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.ip().octets());
            }
        }
    }
    req.extend_from_slice(&target_port.to_be_bytes());
    s.write_all(&req)?;
    s.flush()?;
    let mut hdr = [0u8; 4];
    s.read_exact(&mut hdr)?;
    if hdr[0] != 0x05 || hdr[1] != 0x00 {
        return Err(GcloudError::Message(format!(
            "SOCKS5 CONNECT failed (reply code 0x{:02x})",
            hdr[1]
        )));
    }
    let skip_len = match hdr[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l)?;
            l[0] as usize + 2
        }
        _ => 0,
    };
    if skip_len > 0 {
        let mut sink = vec![0u8; skip_len];
        s.read_exact(&mut sink)?;
    }
    Ok(s)
}

fn parse_retry_after_secs(val: &str) -> Option<u64> {
    let trimmed = val.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs);
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        let diff = dt.signed_duration_since(chrono::Utc::now()).num_seconds();
        return Some(diff.max(0) as u64);
    }
    None
}

/// Resolve the L4/L5 default `billing/quota_project` policy for a command dot-path
/// (matching upstream SDK 594.0.0 `DisableUserProjectQuota`, `EnableUserProjectQuotaWithFallback`,
/// `EnableUserProjectQuota`, and default `CURRENT_PROJECT`).
fn resolve_command_quota_policy(command_dot_path: &str) -> &'static str {
    let mut stripped = command_dot_path
        .strip_prefix("gcloud.")
        .unwrap_or(command_dot_path);
    for track in ["alpha.", "beta.", "preview."] {
        if let Some(rest) = stripped.strip_prefix(track) {
            stripped = rest;
            break;
        }
    }
    const DISABLED: &[&str] = &[
        "ai",
        "ai-platform",
        "alloydb",
        "api-gateway",
        "app",
        "audit-manager",
        "auth",
        "beyondcorp",
        "bigtable",
        "billing",
        "cloud-shell",
        "components",
        "composer",
        "compute",
        "container",
        "data-fusion",
        "dataflow",
        "dataproc",
        "datastore",
        "deployment-manager",
        "dns",
        "domains",
        "emulators",
        "endpoints",
        "error-reporting",
        "firebase.test",
        "functions",
        "iam",
        "kms",
        "mps",
        "onboarding",
        "organizations",
        "privateca",
        "projects",
        "publicca",
        "pubsub",
        "quotas",
        "resource-manager",
        "runtime-config",
        "services",
        "source",
        "storage",
        "tasks",
        "transcoder",
        "vector-search.collections.data-objects",
        "zone-management.auth",
    ];
    const FALLBACK: &[&str] = &[
        "builds",
        "compute.os-login",
        "logging",
        "org-policies",
        "sql",
    ];
    const ENABLED: &[&str] = &[
        "billing.budgets",
        "blockchain-node-engine",
        "cbrs-spectrum-access.analytics.setup",
        "cbrs-spectrum-access.migrate",
        "cbrs-spectrum-access.provision",
        "compute.instances.ops-agents",
        "compute.networks.vpc-access",
        "compute.os-config",
        "container.fleet.list",
        "firebase",
        "iam.simulator",
        "kms.inventory",
        "policy-intelligence",
        "secrets",
        "spectrum-access.provision",
    ];
    let matches_prefix =
        |cmd: &str, pfx: &str| -> bool { cmd == pfx || cmd.starts_with(&format!("{pfx}.")) };
    let mut best_len = 0usize;
    let mut best_policy = "CURRENT_PROJECT";
    for &p in DISABLED {
        if matches_prefix(stripped, p) && p.len() > best_len {
            best_len = p.len();
            best_policy = "LEGACY";
        }
    }
    for &p in FALLBACK {
        if matches_prefix(stripped, p) && p.len() > best_len {
            best_len = p.len();
            best_policy = "CURRENT_PROJECT_WITH_FALLBACK";
        }
    }
    for &p in ENABLED {
        if matches_prefix(stripped, p) && p.len() > best_len {
            best_len = p.len();
            best_policy = "CURRENT_PROJECT";
        }
    }
    best_policy
}

fn is_user_account_credential_json(val: &Value) -> bool {
    match val.get("type").and_then(|v| v.as_str()).unwrap_or("") {
        "authorized_user" | "" | "external_account_authorized_user" => true,
        "external_account" => {
            let not_impersonated = val
                .get("service_account_impersonation_url")
                .and_then(|v| v.as_str())
                .is_none_or(|s| s.is_empty());
            let has_wf_project = val
                .get("workforce_pool_user_project")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty());
            let is_wf_audience = val
                .get("audience")
                .and_then(|v| v.as_str())
                .is_some_and(|aud| {
                    let s = aud
                        .strip_prefix("//iam.googleapis.com/locations/")
                        .unwrap_or("");
                    s.split_once('/').is_some_and(|(loc, rest)| {
                        !loc.is_empty() && rest.starts_with("workforcePools/")
                    })
                });
            not_impersonated && (has_wf_project || is_wf_audience)
        }
        _ => false,
    }
}

/// Upstream `google.auth.metrics._metric_header_for_usage`: emit `cred-type/{u,sa,jwt,mds,imp}`
/// on `x-goog-api-client` for credential classes that define a usage metric (static access tokens
/// from `CLOUDSDK_AUTH_ACCESS_TOKEN` / `--access-token-file` omit it UNLESS wrapped by
/// impersonation, matching upstream `impersonated_credentials.py:280-281`).
fn resolve_cred_metric_header(ctx: &RuntimeContext) -> Option<&'static str> {
    if ctx
        .config
        .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Some("cred-type/imp");
    }
    if std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .ok()
        .is_some_and(|s| !s.is_empty())
    {
        return None;
    }
    if ctx
        .config
        .get_explicit_property("auth", "access_token_file", &ctx.flags)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return None;
    }
    let classify_cred_json = |val: &Value| -> Option<&'static str> {
        let ctype = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match ctype {
            "authorized_user" => Some("cred-type/u"),
            "impersonated_service_account" => Some("cred-type/imp"),
            "service_account" => {
                let sa_univ = val
                    .get("universe_domain")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("googleapis.com");
                let has_subject = val
                    .get("subject")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.is_empty());
                let use_ssj = !has_subject
                    && (sa_univ != "googleapis.com"
                        || ctx
                            .config
                            .get_validated_bool(
                                "auth",
                                "service_account_use_self_signed_jwt",
                                &ctx.flags,
                                false,
                            )
                            .unwrap_or(false));
                if use_ssj {
                    Some("cred-type/jwt")
                } else {
                    Some("cred-type/sa")
                }
            }
            "" if val.get("refresh_token").is_some() => Some("cred-type/u"),
            _ => None,
        }
    };
    if let Some(cred_file) =
        ctx.config
            .get_explicit_property("auth", "credential_file_override", &ctx.flags)
        && !cred_file.trim().is_empty()
    {
        if let Ok(raw) = std::fs::read_to_string(cred_file.trim())
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
        {
            return classify_cred_json(&val);
        }
        return None;
    }
    if let Some(acct) = ctx
        .config
        .get_explicit_property("core", "account", &ctx.flags)
        && !acct.trim().is_empty()
    {
        let acct_trim = acct.trim();
        let db_path = ctx.config.config_dir.join("credentials.db");
        if db_path.exists()
            && let Ok(conn) = rusqlite::Connection::open_with_flags(
                &db_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
        {
            let universe = ctx.universe_domain();
            let db_key = if acct_trim.contains('#') || universe == "googleapis.com" {
                acct_trim.to_string()
            } else {
                format!("{acct_trim}#{universe}")
            };
            if let Ok(mut stmt) =
                conn.prepare("SELECT value FROM credentials WHERE account_id = ?1")
                && let Ok(mut rows) = stmt.query(rusqlite::params![db_key])
                && let Ok(Some(row)) = rows.next()
            {
                let raw = row.get::<_, String>(0).ok().or_else(|| {
                    row.get::<_, Vec<u8>>(0)
                        .ok()
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                });
                if let Some(raw_json) = raw
                    && let Ok(val) = serde_json::from_str::<Value>(&raw_json)
                {
                    return classify_cred_json(&val);
                }
            }
        }
        // If explicit `--account` / `core/account` is not in `credentials.db`, check if it is
        // backed by the GCE metadata server (matching `compute_engine/credentials.py:131-132`).
        if ctx.config.check_gce_metadata_enabled(&ctx.flags)
            && gcloud_core::config::query_gce_metadata(
                &ctx.config.config_dir,
                &format!("/computeMetadata/v1/instance/service-accounts/{acct_trim}/email"),
            )
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Some("cred-type/mds");
        }
        return None;
    }
    // GCE metadata service account active when no explicit account is set.
    if ctx.config.check_gce_metadata_enabled(&ctx.flags) && ctx.account().is_some() {
        return Some("cred-type/mds");
    }
    None
}

fn is_user_account_active(ctx: &RuntimeContext) -> bool {
    if std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .ok()
        .is_some_and(|s| !s.is_empty())
    {
        return false;
    }
    if ctx
        .config
        .get_explicit_property("auth", "access_token_file", &ctx.flags)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    if ctx
        .config
        .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    if let Some(cred_file) =
        ctx.config
            .get_explicit_property("auth", "credential_file_override", &ctx.flags)
        && !cred_file.trim().is_empty()
    {
        if let Ok(raw) = std::fs::read_to_string(cred_file.trim())
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
        {
            return is_user_account_credential_json(&val);
        }
        return false;
    }
    if let Some(acct) = ctx
        .config
        .get_explicit_property("core", "account", &ctx.flags)
        && !acct.trim().is_empty()
    {
        let acct_trim = acct.trim();
        let db_path = ctx.config.config_dir.join("credentials.db");
        if db_path.exists()
            && let Ok(conn) = rusqlite::Connection::open_with_flags(
                &db_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
        {
            let universe = ctx.universe_domain();
            let db_key = if acct_trim.contains('#') || universe == "googleapis.com" {
                acct_trim.to_string()
            } else {
                format!("{acct_trim}#{universe}")
            };
            if let Ok(mut stmt) =
                conn.prepare("SELECT value FROM credentials WHERE account_id = ?1")
                && let Ok(mut rows) = stmt.query(rusqlite::params![db_key])
                && let Ok(Some(row)) = rows.next()
            {
                let raw = row.get::<_, String>(0).ok().or_else(|| {
                    row.get::<_, Vec<u8>>(0)
                        .ok()
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                });
                if let Some(raw_json) = raw
                    && let Ok(val) = serde_json::from_str::<Value>(&raw_json)
                {
                    return is_user_account_credential_json(&val);
                }
            }
        }
        return !acct_trim.ends_with(".gserviceaccount.com");
    }
    false
}

/// Exact match for upstream `google.auth.transport._http_client` / `requests.py`:
/// only trigger `CURRENT_PROJECT_WITH_FALLBACK` when HTTP 403 contains a structured
/// `google.rpc.ErrorInfo` detail with `reason == "USER_PROJECT_DENIED"` and `domain == "googleapis.com"`.
fn is_user_project_denied_error(resp: &HttpResponse) -> bool {
    let Ok(val) = resp.json() else {
        return false;
    };
    let Some(details) = val
        .get("error")
        .and_then(|e| e.get("details"))
        .and_then(|d| d.as_array())
    else {
        return false;
    };
    details.iter().any(|item| {
        item.get("@type").and_then(|v| v.as_str())
            == Some("type.googleapis.com/google.rpc.ErrorInfo")
            && item.get("reason").and_then(|v| v.as_str()) == Some("USER_PROJECT_DENIED")
            && item.get("domain").and_then(|v| v.as_str()) == Some("googleapis.com")
    })
}

/// Upstream `requests.utils.is_valid_cidr` + `address_in_network`: IPv4-only with `1 <= prefix <= 32`.
fn ipv4_in_cidr(ip: std::net::Ipv4Addr, cidr: &str) -> bool {
    let Some((net_str, prefix_str)) = cidr.split_once('/') else {
        return false;
    };
    let Ok(prefix) = prefix_str.trim().parse::<u32>() else {
        return false;
    };
    if !(1..=32).contains(&prefix) {
        return false;
    }
    let Ok(net_ip) = net_str.trim().parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    let mask = !0u32 << (32 - prefix);
    (u32::from(ip) & mask) == (u32::from(net_ip) & mask)
}

fn should_bypass_proxy(host: &str, explicit_port: Option<u16>) -> bool {
    let clean = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase();
    // Upstream `requests.utils.should_bypass_proxies`: only IPv4 addresses take the IP/CIDR
    // branch; IPv6 addresses fall through to the hostname/host_with_port suffix branch.
    let target_ipv4 = clean.parse::<std::net::Ipv4Addr>().ok();
    // Match Python `requests.utils.should_bypass_proxies`: `os.environ.get("no_proxy") or os.environ.get("NO_PROXY")`.
    let no_proxy = std::env::var("no_proxy")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("NO_PROXY").ok().filter(|s| !s.is_empty()));
    if let Some(no_proxy) = no_proxy {
        for entry in no_proxy.split(',') {
            let e = entry.trim();
            if e.is_empty() {
                continue;
            }
            if e == "*" {
                return true;
            }
            if let Some(tip) = target_ipv4 {
                if e.contains('/') {
                    if ipv4_in_cidr(tip, e) {
                        return true;
                    }
                } else if let Ok(eip) = e.parse::<std::net::Ipv4Addr>()
                    && tip == eip
                {
                    return true;
                }
                continue;
            }
            // Upstream `requests.utils.should_bypass_proxies`:
            // For non-IPv4 targets (hostnames and IPv6), match `hostname.endswith(entry)` OR
            // (when URL had an explicit port) `host_with_port.endswith(entry)`, without stripping `*`.
            let e_low = e.to_ascii_lowercase();
            if clean.ends_with(&e_low) {
                return true;
            }
            if let Some(p) = explicit_port {
                let host_with_port = format!("{clean}:{p}");
                if host_with_port.ends_with(&e_low) {
                    return true;
                }
            }
        }
    }
    false
}

/// RFC 3986 percent-encode a single URL path segment (unreserved chars only: ALPHA / DIGIT / '-' / '.' / '_' / '~'),
/// ensuring `?`, `#`, `/`, `%`, and `..` can never alter the URL path, query, or fragment.
pub fn encode_path_segment(s: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const PATH_SEG_SET: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~')
        .remove(b'@');
    if s == "." {
        return "%2E".to_string();
    }
    if s == ".." {
        return "%2E%2E".to_string();
    }
    utf8_percent_encode(s, PATH_SEG_SET).to_string()
}

/// Returns true if a URL path segment is a WHATWG dot-segment (`.`, `..`, `%2e`, `%2e%2e`, etc.).
pub fn is_dot_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "." | "%2e" | ".." | ".%2e" | "%2e." | "%2e%2e"
    )
}

/// Validate a single resource identifier segment against path traversal (`.`, `..`, `%2e`, `/`, `\`),
/// query/fragment injection (`?`, `#`), control characters, and empty segments.
pub fn validate_path_segment(seg: &str, label: &str) -> Result<()> {
    if seg.is_empty() {
        return Err(GcloudError::Message(format!(
            "Invalid {label}: value must not be empty"
        )));
    }
    if seg.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(GcloudError::Message(format!(
            "Invalid {label}: contains control characters"
        )));
    }
    if seg.contains(['/', '\\', '?', '#']) || is_dot_segment(seg) {
        return Err(GcloudError::Message(format!(
            "Invalid {label} '{seg}': path traversal or reserved URL characters are not allowed"
        )));
    }
    // Also reject percent-decoded dot segments or slash/backslash smuggling
    let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
    if decoded.contains(['/', '\\', '?', '#']) || is_dot_segment(&decoded) {
        return Err(GcloudError::Message(format!(
            "Invalid {label} '{seg}': encoded path traversal or separator is not allowed"
        )));
    }
    Ok(())
}

/// Encode a multi-segment GCP resource name (preserving `/` separators while rejecting `.`, `..`,
/// `%2e`, `\`, `?`, `#`, and control characters, and RFC 3986-encoding each segment).
pub fn encode_resource_path(s: &str) -> Result<String> {
    if s.is_empty() {
        return Err(GcloudError::Message(
            "Invalid resource path: value must not be empty".into(),
        ));
    }
    if s.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(GcloudError::Message(
            "Invalid resource path: contains control characters".into(),
        ));
    }
    if s.contains(['\\', '?', '#']) {
        return Err(GcloudError::Message(format!(
            "Invalid resource path '{s}': contains forbidden URL characters"
        )));
    }
    let mut encoded = Vec::new();
    for seg in s.split('/') {
        if seg.is_empty() {
            return Err(GcloudError::Message(format!(
                "Invalid resource path '{s}': empty path segment is not allowed"
            )));
        }
        let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
        if is_dot_segment(seg)
            || is_dot_segment(&decoded)
            || decoded.contains(['/', '\\', '?', '#'])
        {
            return Err(GcloudError::Message(format!(
                "Invalid resource path '{s}': path traversal segment '{seg}' is not allowed"
            )));
        }
        encoded.push(encode_path_segment(seg));
    }
    Ok(encoded.join("/"))
}

/// Insert `key=<api_key>` in the apitools global-param slot immediately after `alt` / `fields`
/// while preserving any URL `#fragment` and existing query param encoding.
fn inject_api_key_query_param(url: &str, api_key: &str) -> (String, bool) {
    let (without_frag, frag) = match url.split_once('#') {
        Some((before, f)) => (before, Some(f)),
        None => (url, None),
    };
    let (base, query) = match without_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (without_frag, None),
    };
    let existing: Vec<&str> = query
        .map(|q| q.split('&').filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    if existing
        .iter()
        .any(|p| p.split_once('=').map(|(k, _)| k).unwrap_or(p) == "key")
    {
        return (url.to_string(), false);
    }
    let key_pair = build_query_string(&[("key", api_key)]);
    let insert_idx = existing
        .iter()
        .take_while(|p| {
            let k = p.split_once('=').map(|(k, _)| k).unwrap_or(p);
            matches!(k, "alt" | "fields")
        })
        .count();
    let mut parts: Vec<String> = Vec::with_capacity(existing.len() + 1);
    for (i, p) in existing.iter().enumerate() {
        if i == insert_idx {
            parts.push(key_pair.clone());
        }
        parts.push((*p).to_string());
    }
    if insert_idx == existing.len() {
        parts.push(key_pair);
    }
    let mut out = format!("{base}?{}", parts.join("&"));
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    (out, true)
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

    // Match upstream `apitools/base/py/base_api.py`: global system query parameters
    // (`alt`, `fields`) precede method-specific parameters, with each group sorted alphabetically.
    let mut pairs: Vec<(&str, &str)> = params.to_vec();
    pairs.sort_by(|a, b| {
        let rank = |k: &str| match k {
            "alt" => 0u8,
            "fields" => 1u8,
            _ => 2u8,
        };
        rank(a.0).cmp(&rank(b.0)).then_with(|| a.0.cmp(b.0))
    });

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

fn python_json_escape_string(s: &str) -> String {
    // Match Python `json.dumps(s, ensure_ascii=True)`: escape non-ASCII chars as `\uXXXX`
    // (with UTF-16 surrogate pairs for supplementary plane code points > U+FFFF).
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if c.is_ascii() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

/// Serialize a JSON Value matching Python `json.dumps(val, sort_keys=True)` exact spacing (`", "`, `": "`)
/// and `ensure_ascii=True` (`\uXXXX` escapes).
pub fn python_json_dumps(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => python_json_escape_string(s),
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
                    let ks = python_json_escape_string(k);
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
