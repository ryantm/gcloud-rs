use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest};
use indexmap::IndexMap;
use rsa::RsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountEntry {
    pub account: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceAccountKey {
    #[serde(rename = "type")]
    pub key_type: String,
    pub project_id: Option<String>,
    pub private_key_id: Option<String>,
    pub private_key: String,
    pub client_email: String,
    pub client_id: Option<String>,
    pub token_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizedUserCreds {
    #[serde(rename = "type")]
    pub cred_type: Option<String>,
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub token_uri: Option<String>,
    pub account: Option<String>,
}

pub struct AuthManager;

impl AuthManager {
    pub fn credentials_db_path(ctx: &RuntimeContext) -> PathBuf {
        ctx.config.config_dir.join("credentials.db")
    }

    pub fn access_tokens_db_path(ctx: &RuntimeContext) -> PathBuf {
        ctx.config.config_dir.join("access_tokens.db")
    }

    pub fn adc_path(ctx: &RuntimeContext) -> PathBuf {
        if let Ok(p) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
            && !p.is_empty()
        {
            return PathBuf::from(p);
        }
        ctx.config
            .config_dir
            .join("application_default_credentials.json")
    }

    /// Resolve an OAuth2 access token using Python gcloud's exact precedence order.
    /// Returns an empty string when `auth/disable_credentials=true` so HTTP clients send
    /// anonymous/unauthenticated requests (required for GCS/Spanner/PubSub emulators).
    pub fn get_access_token(ctx: &RuntimeContext, http: &HttpClient) -> Result<String> {
        if ctx
            .config
            .get_bool("auth", "disable_credentials", &ctx.flags)
        {
            return Ok(String::new());
        }

        let base_token = Self::get_base_access_token(ctx, http)?;

        // Service account impersonation via IAM Credentials API (`--impersonate-service-account`)
        // Supports comma-separated delegation chains (`sa1,sa2` -> delegates=[sa1], target=sa2).
        if let Some(target_sa_chain) =
            ctx.config
                .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
            && !target_sa_chain.is_empty()
        {
            let parts: Vec<&str> = target_sa_chain
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            if let Some(&final_sa) = parts.last() {
                let base = ctx.resolve_api_base_url(
                    "iamcredentials",
                    "https://iamcredentials.googleapis.com/",
                );
                let url = format!(
                    "{}v1/projects/-/serviceAccounts/{}:generateAccessToken?alt=json",
                    base, final_sa
                );
                let mut body_obj = serde_json::Map::new();
                body_obj.insert(
                    "scope".into(),
                    serde_json::json!(["https://www.googleapis.com/auth/cloud-platform"]),
                );
                if parts.len() > 1 {
                    let delegates: Vec<String> = parts[..parts.len() - 1]
                        .iter()
                        .map(|d| format!("projects/-/serviceAccounts/{d}"))
                        .collect();
                    body_obj.insert("delegates".into(), serde_json::json!(delegates));
                }
                let body = serde_json::Value::Object(body_obj);
                let resp =
                    http.api_request(ctx, "POST", &url, Some(&base_token), Some(&body), None)?;
                if !resp.is_success() {
                    return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
                }
                let val = resp.json()?;
                let imp_tok = val
                    .get("accessToken")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        GcloudError::AuthError(
                            "IAM Credentials generateAccessToken response missing accessToken"
                                .into(),
                        )
                    })?;
                return Ok(imp_tok.to_string());
            }
        }

        Ok(base_token)
    }

    fn get_base_access_token(ctx: &RuntimeContext, http: &HttpClient) -> Result<String> {
        // 1. auth/access_token_file (CLOUDSDK_AUTH_ACCESS_TOKEN_FILE)
        if let Some(tok_file) = ctx
            .config
            .get_property("auth", "access_token_file", &ctx.flags)
        {
            let tok = fs::read_to_string(&tok_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read access_token_file [{tok_file}]: {e}"
                ))
            })?;
            let tok = tok.trim().to_string();
            if !tok.is_empty() {
                return Ok(tok);
            }
        }

        // 2. Direct env token override
        if let Ok(tok) = std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN") {
            let tok = tok.trim().to_string();
            if !tok.is_empty() {
                return Ok(tok);
            }
        }

        // 3. Active account from credentials.db / access_tokens.db
        if let Some(account) = ctx.account() {
            if let Ok(Some(cached)) = Self::read_cached_token(ctx, &account) {
                return Ok(cached);
            }
            if let Ok(Some(cred_json)) = Self::read_stored_credential(ctx, &account) {
                let (token, expiry) = Self::exchange_credential_json(ctx, http, &cred_json)?;
                let _ = Self::write_cached_token(ctx, &account, &token, expiry);
                return Ok(token);
            }
        }

        // 4. Application Default Credentials file
        let adc = Self::adc_path(ctx);
        if adc.exists()
            && let Ok(raw) = fs::read_to_string(&adc)
        {
            let (token, _) = Self::exchange_credential_json(ctx, http, &raw)?;
            return Ok(token);
        }

        Err(GcloudError::AuthError(
            "You do not currently have an active account selected.\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nIf you have already logged in with a different account, run:\n\n  $ gcloud config set account ACCOUNT\n\nto select an already authenticated account to use.".into(),
        ))
    }

    pub fn get_adc_access_token(ctx: &RuntimeContext, http: &HttpClient) -> Result<String> {
        let adc = Self::adc_path(ctx);
        if !adc.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.application-default.print-access-token".into(),
                message: "Your default credentials were not found. To set up Application Default Credentials, see https://cloud.google.com/docs/authentication/external/set-up-adc for more information.".into(),
            });
        }
        let raw = fs::read_to_string(&adc)?;
        let (token, _) = Self::exchange_credential_json(ctx, http, &raw)?;
        Ok(token)
    }

    fn init_credentials_db(path: &Path) -> Result<Connection> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)
            .map_err(|e| GcloudError::AuthError(format!("Failed to open credentials.db: {e}")))?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS credentials (account_id TEXT PRIMARY KEY, value BLOB)",
            [],
        )
        .map_err(|e| GcloudError::AuthError(format!("Failed to init credentials table: {e}")))?;
        Ok(conn)
    }

    fn init_access_tokens_db(path: &Path) -> Result<Connection> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)
            .map_err(|e| GcloudError::AuthError(format!("Failed to open access_tokens.db: {e}")))?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS access_tokens (account_id TEXT PRIMARY KEY, access_token TEXT, token_expiry TIMESTAMP, rapt_token TEXT, id_token TEXT, regional_access_boundary TEXT, regional_access_boundary_expiry TIMESTAMP)",
            [],
        )
        .map_err(|e| GcloudError::AuthError(format!("Failed to init access_tokens table: {e}")))?;
        Ok(conn)
    }

    pub fn read_stored_credential(ctx: &RuntimeContext, account: &str) -> Result<Option<String>> {
        let db_path = Self::credentials_db_path(ctx);
        if !db_path.exists() {
            return Ok(None);
        }
        let conn = Self::init_credentials_db(&db_path)?;
        let mut stmt = conn
            .prepare("SELECT value FROM credentials WHERE account_id = ?1")
            .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        let mut rows = stmt
            .query(params![account])
            .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        if let Some(row) = rows
            .next()
            .map_err(|e| GcloudError::AuthError(e.to_string()))?
        {
            // Python gcloud stores value as TEXT or BLOB
            if let Ok(s) = row.get::<_, String>(0) {
                return Ok(Some(s));
            }
            if let Ok(b) = row.get::<_, Vec<u8>>(0) {
                return Ok(Some(String::from_utf8_lossy(&b).into_owned()));
            }
        }
        Ok(None)
    }

    pub fn read_cached_token(ctx: &RuntimeContext, account: &str) -> Result<Option<String>> {
        let db_path = Self::access_tokens_db_path(ctx);
        if !db_path.exists() {
            return Ok(None);
        }
        let conn = Self::init_access_tokens_db(&db_path)?;
        let mut stmt = conn
            .prepare("SELECT access_token, token_expiry FROM access_tokens WHERE account_id = ?1")
            .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        let mut rows = stmt
            .query(params![account])
            .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        if let Some(row) = rows
            .next()
            .map_err(|e| GcloudError::AuthError(e.to_string()))?
        {
            let token: Option<String> = row.get(0).ok();
            let expiry_str: Option<String> = row.get(1).ok();
            if let (Some(tok), Some(exp)) = (token, expiry_str)
                && !tok.is_empty()
                && !is_expired(&exp)
            {
                return Ok(Some(tok));
            }
        }
        Ok(None)
    }

    pub fn write_cached_token(
        ctx: &RuntimeContext,
        account: &str,
        token: &str,
        expiry: DateTime<Utc>,
    ) -> Result<()> {
        let db_path = Self::access_tokens_db_path(ctx);
        let conn = Self::init_access_tokens_db(&db_path)?;
        // Python sqlite3 TIMESTAMP converter splits on ASCII space (`YYYY-MM-DD HH:MM:SS.ffffff`);
        // writing RFC3339 with 'T' would crash Python `gcloud` with ValueError!
        let exp_str = expiry.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
        conn.execute(
            "INSERT OR REPLACE INTO access_tokens (account_id, access_token, token_expiry) VALUES (?1, ?2, ?3)",
            params![account, token, exp_str],
        )
        .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        Ok(())
    }

    pub fn store_service_account_key(
        ctx: &RuntimeContext,
        key_file: &Path,
        account_override: Option<&str>,
    ) -> Result<ServiceAccountKey> {
        let raw = fs::read_to_string(key_file).map_err(|e| GcloudError::CommandError {
            command: "gcloud.auth.activate-service-account".into(),
            message: format!("Could not read json file {}: {e}", key_file.display()),
        })?;
        let key: ServiceAccountKey =
            serde_json::from_str(&raw).map_err(|e| GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: format!("Failed to parse service account key file: {e}"),
            })?;
        if key.key_type != "service_account" {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: format!(
                    "The .json key file is not in a valid format (expected type 'service_account', got '{}').",
                    key.key_type
                ),
            });
        }
        if RsaPrivateKey::from_pkcs8_pem(&key.private_key).is_err() {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: "The private key in the service account key file is not a valid PKCS8 PEM RSA key.".into(),
            });
        }
        if let Some(acc) = account_override
            && acc != key.client_email
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: format!(
                    "The given account name [{acc}] does not match the client_email [{}] in the key file.",
                    key.client_email
                ),
            });
        }
        let account = account_override.unwrap_or(&key.client_email);
        let db_path = Self::credentials_db_path(ctx);
        let conn = Self::init_credentials_db(&db_path)?;
        conn.execute(
            "INSERT OR REPLACE INTO credentials (account_id, value) VALUES (?1, ?2)",
            params![account, raw],
        )
        .map_err(|e| GcloudError::AuthError(e.to_string()))?;

        // Set active account in configuration
        ctx.config.set_property("core", "account", account)?;
        Ok(key)
    }

    pub fn list_accounts(ctx: &RuntimeContext) -> Result<Vec<AccountEntry>> {
        let db_path = Self::credentials_db_path(ctx);
        let active = ctx.account();
        let mut accounts = Vec::new();
        if db_path.exists() {
            let conn = Self::init_credentials_db(&db_path)?;
            let mut stmt = conn
                .prepare("SELECT account_id FROM credentials ORDER BY account_id ASC")
                .map_err(|e| GcloudError::AuthError(e.to_string()))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|e| GcloudError::AuthError(e.to_string()))?;
            for acc in rows.flatten() {
                let status = if active.as_deref() == Some(acc.as_str()) {
                    "ACTIVE".to_string()
                } else {
                    String::new()
                };
                accounts.push(AccountEntry {
                    account: acc,
                    status,
                });
            }
        }
        Ok(accounts)
    }

    pub fn revoke_accounts(
        ctx: &RuntimeContext,
        target_accounts: &[String],
        revoke_all: bool,
    ) -> Result<Vec<String>> {
        let db_path = Self::credentials_db_path(ctx);
        if !db_path.exists() {
            return Ok(Vec::new());
        }
        let conn = Self::init_credentials_db(&db_path)?;
        let active = ctx.account();
        let to_remove: Vec<String> = if revoke_all {
            Self::list_accounts(ctx)?
                .into_iter()
                .map(|a| a.account)
                .collect()
        } else if target_accounts.is_empty() {
            active.iter().cloned().collect()
        } else {
            target_accounts.to_vec()
        };

        let mut removed = Vec::new();
        for acc in &to_remove {
            let n = conn
                .execute(
                    "DELETE FROM credentials WHERE account_id = ?1",
                    params![acc],
                )
                .unwrap_or(0);
            if n > 0 {
                removed.push(acc.clone());
                if active.as_deref() == Some(acc.as_str()) {
                    let _ = ctx.config.unset_property("core", "account");
                }
            }
        }
        let tok_db = Self::access_tokens_db_path(ctx);
        if tok_db.exists()
            && let Ok(tconn) = Self::init_access_tokens_db(&tok_db)
        {
            for acc in &removed {
                let _ = tconn.execute(
                    "DELETE FROM access_tokens WHERE account_id = ?1",
                    params![acc],
                );
            }
        }
        Ok(removed)
    }

    pub fn exchange_credential_json(
        ctx: &RuntimeContext,
        http: &HttpClient,
        raw_json: &str,
    ) -> Result<(String, DateTime<Utc>)> {
        let val: Value = serde_json::from_str(raw_json)
            .map_err(|e| GcloudError::AuthError(format!("Malformed credentials JSON: {e}")))?;
        let cred_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match cred_type {
            "service_account" => {
                let sa: ServiceAccountKey = serde_json::from_value(val).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid service account JSON: {e}"))
                })?;
                Self::exchange_service_account(ctx, http, &sa)
            }
            "authorized_user" | "" => {
                let au: AuthorizedUserCreds = serde_json::from_value(val).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid authorized_user JSON: {e}"))
                })?;
                Self::exchange_refresh_token(ctx, http, &au)
            }
            other => Err(GcloudError::AuthError(format!(
                "Unsupported credential type: {other}"
            ))),
        }
    }

    fn exchange_service_account(
        ctx: &RuntimeContext,
        http: &HttpClient,
        sa: &ServiceAccountKey,
    ) -> Result<(String, DateTime<Utc>)> {
        let token_uri = sa
            .token_uri
            .as_deref()
            .unwrap_or("https://oauth2.googleapis.com/token");
        let now = Utc::now().timestamp();
        let exp = now + 3600;

        let header = serde_json::json!({
            "alg": "RS256",
            "typ": "JWT",
            "kid": sa.private_key_id.as_deref().unwrap_or("")
        });
        let claims = serde_json::json!({
            "iss": sa.client_email,
            "scope": "https://www.googleapis.com/auth/cloud-platform",
            "aud": token_uri,
            "exp": exp,
            "iat": now
        });
        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
        let claims_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{header_b64}.{claims_b64}");

        let priv_key = RsaPrivateKey::from_pkcs8_pem(&sa.private_key).map_err(|e| {
            GcloudError::AuthError(format!(
                "Failed to parse service account RSA private key: {e}"
            ))
        })?;
        let signing_key = SigningKey::<Sha256>::new(priv_key);
        let sig = signing_key.sign(signing_input.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
        let assertion = format!("{signing_input}.{sig_b64}");

        let form_body = format!(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={assertion}"
        );
        Self::post_token_form(ctx, http, token_uri, &form_body)
    }

    fn exchange_refresh_token(
        ctx: &RuntimeContext,
        http: &HttpClient,
        au: &AuthorizedUserCreds,
    ) -> Result<(String, DateTime<Utc>)> {
        let token_uri = au
            .token_uri
            .as_deref()
            .unwrap_or("https://oauth2.googleapis.com/token");
        let form_body = gcloud_http::build_query_string(&[
            ("client_id", &au.client_id),
            ("client_secret", &au.client_secret),
            ("grant_type", "refresh_token"),
            ("refresh_token", &au.refresh_token),
        ]);
        Self::post_token_form(ctx, http, token_uri, &form_body)
    }

    fn post_token_form(
        ctx: &RuntimeContext,
        http: &HttpClient,
        token_uri: &str,
        form_body: &str,
    ) -> Result<(String, DateTime<Utc>)> {
        let mut headers = IndexMap::new();
        headers.insert("user-agent".into(), ctx.build_user_agent());
        headers.insert("accept-encoding".into(), "gzip, deflate".into());
        headers.insert("accept".into(), "application/json".into());
        headers.insert("Connection".into(), "keep-alive".into());
        headers.insert(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        );
        headers.insert("content-length".into(), form_body.len().to_string());

        let resp = http.execute(&HttpRequest {
            method: "POST".into(),
            url: token_uri.into(),
            headers,
            body: form_body.as_bytes().to_vec(),
        })?;
        if !resp.is_success() {
            return Err(GcloudError::AuthError(format!(
                "OAuth2 token exchange failed (HTTP {}): {}",
                resp.status,
                resp.text()
            )));
        }
        let json = resp.json()?;
        let access_token = json
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| GcloudError::AuthError("OAuth2 response missing access_token".into()))?
            .to_string();
        let expires_in = json
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .unwrap_or(3600);
        let expiry = Utc::now() + Duration::seconds(expires_in);
        Ok((access_token, expiry))
    }
}

fn is_expired(expiry_str: &str) -> bool {
    // Support RFC3339 or Python datetime string "YYYY-MM-DD HH:MM:SS..."
    let now = Utc::now() + Duration::seconds(60);
    if let Ok(dt) = DateTime::parse_from_rfc3339(expiry_str) {
        return dt.with_timezone(&Utc) <= now;
    }
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(
        expiry_str.split('.').next().unwrap_or(expiry_str),
        "%Y-%m-%d %H:%M:%S",
    ) {
        return ndt.and_utc() <= now;
    }
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(
        expiry_str.split('.').next().unwrap_or(expiry_str),
        "%Y-%m-%dT%H:%M:%S",
    ) {
        return ndt.and_utc() <= now;
    }
    true
}
