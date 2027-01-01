use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest};
use indexmap::IndexMap;
use rsa::RsaPrivateKey;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const CLOUDSDK_CLIENT_ID: &str = "32555940559.apps.googleusercontent.com";
const CLOUDSDK_CLIENT_NOTSOSECRET: &str = "ZmssLNjJy2998hD4CTg2ejr2";

const CLOUDSDK_SCOPES: &[&str] = &[
    "openid",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/cloud-platform",
    "https://www.googleapis.com/auth/appengine.admin",
    "https://www.googleapis.com/auth/sqlservice.login",
    "https://www.googleapis.com/auth/compute",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountEntry {
    pub account: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub universe_domain: Option<String>,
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
    pub universe_domain: Option<String>,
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

fn read_sqlite_text_or_blob(row: &rusqlite::Row<'_>, idx: usize) -> Option<String> {
    match row.get_ref(idx).ok()? {
        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
            Some(String::from_utf8_lossy(b).into_owned())
        }
        _ => None,
    }
}

impl AuthManager {
    pub fn credentials_db_path(ctx: &RuntimeContext) -> PathBuf {
        ctx.config.config_dir.join("credentials.db")
    }

    pub fn access_tokens_db_path(ctx: &RuntimeContext) -> PathBuf {
        ctx.config.config_dir.join("access_tokens.db")
    }

    /// Returns the well-known ADC file path (`<CLOUDSDK_CONFIG>/application_default_credentials.json`),
    /// IGNORING `$GOOGLE_APPLICATION_CREDENTIALS`. Upstream `auth application-default revoke` and
    /// `set-quota-project` ONLY ever touch this well-known file so user service-account key files
    /// pointed to by `$GOOGLE_APPLICATION_CREDENTIALS` are NEVER deleted or mutated.
    pub fn well_known_adc_path(ctx: &RuntimeContext) -> PathBuf {
        ctx.config
            .config_dir
            .join("application_default_credentials.json")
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

    /// Resolve an OAuth2 access token AND its real expiration timestamp (when available).
    /// Honors `auth/disable_credentials=true` for HTTP API calls (returning empty token).
    pub fn get_access_token_with_expiry(
        ctx: &RuntimeContext,
        http: &HttpClient,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        if ctx
            .config
            .get_validated_bool("auth", "disable_credentials", &ctx.flags, false)?
        {
            return Ok((String::new(), None));
        }
        http.set_token_refresher(std::sync::Arc::new(
            Self::force_refresh_effective_access_token,
        ));
        Self::get_access_token_with_options(ctx, http, None, None)
    }

    /// Force-refresh the active credential's access token (used on HTTP 401 retry).
    /// Returns `Ok(None)` for static tokens that cannot be refreshed.
    pub fn force_refresh_access_token(
        ctx: &RuntimeContext,
        http: &HttpClient,
    ) -> Result<Option<String>> {
        if ctx
            .config
            .get_validated_bool("auth", "disable_credentials", &ctx.flags, false)?
        {
            return Ok(None);
        }
        if std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
            .ok()
            .is_some_and(|s| !s.is_empty())
        {
            return Ok(None);
        }
        if ctx
            .config
            .get_property("auth", "access_token_file", &ctx.flags)
            .is_some_and(|s| !s.is_empty())
        {
            return Ok(None);
        }
        // Evict cached access token for active account so the next lookup performs a fresh exchange.
        if let Some(account) = ctx.account() {
            let tok_db = Self::access_tokens_db_path(ctx);
            if tok_db.exists()
                && let Ok(tconn) = Self::init_access_tokens_db(&tok_db)
            {
                let db_key = Self::format_db_account_id(ctx, &account);
                let _ = tconn.execute(
                    "DELETE FROM access_tokens WHERE account_id = ?1",
                    params![db_key],
                );
            }
        }
        let (tok, _) = Self::get_base_access_token_with_expiry(ctx, http)?;
        if tok.is_empty() {
            Ok(None)
        } else {
            Ok(Some(tok))
        }
    }

    /// Force-refresh the effective access token (impersonated if configured, else base token)
    /// used for HTTP 401 retry on normal API requests.
    pub fn force_refresh_effective_access_token(
        ctx: &RuntimeContext,
        http: &HttpClient,
    ) -> Result<Option<String>> {
        if ctx
            .config
            .get_validated_bool("auth", "disable_credentials", &ctx.flags, false)?
        {
            return Ok(None);
        }
        if std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
            .ok()
            .is_some_and(|s| !s.is_empty())
        {
            return Ok(None);
        }
        if ctx
            .config
            .get_property("auth", "access_token_file", &ctx.flags)
            .is_some_and(|s| !s.is_empty())
        {
            return Ok(None);
        }
        // Upstream `googlecloudsdk/core/credentials/requests.py:120-124`:
        // Do NOT refresh and retry HTTP 401 for still-valid `external_account` credentials.
        if let Some(override_path) = ctx
            .config
            .get_property("auth", "credential_file_override", &ctx.flags)
            .filter(|s| !s.is_empty())
            && let Ok(raw) = fs::read_to_string(&override_path)
            && let Ok(v) = serde_json::from_str::<Value>(&raw)
            && v.get("type").and_then(|t| t.as_str()) == Some("external_account")
        {
            return Ok(None);
        }
        if let Some(account) = ctx.account() {
            let db_path = Self::credentials_db_path(ctx);
            if db_path.exists()
                && let Ok(conn) = Self::open_readonly_db(&db_path)
            {
                let db_key = Self::format_db_account_id(ctx, &account);
                if let Ok(Some(raw)) = conn.query_row(
                    "SELECT value FROM credentials WHERE account_id = ?1",
                    params![db_key],
                    |row| Ok(read_sqlite_text_or_blob(row, 0)),
                ) && let Ok(v) = serde_json::from_str::<Value>(&raw)
                    && v.get("type").and_then(|t| t.as_str()) == Some("external_account")
                {
                    return Ok(None);
                }
            }
            let tok_db = Self::access_tokens_db_path(ctx);
            if tok_db.exists()
                && let Ok(tconn) = Self::init_access_tokens_db(&tok_db)
            {
                let db_key = Self::format_db_account_id(ctx, &account);
                let _ = tconn.execute(
                    "DELETE FROM access_tokens WHERE account_id = ?1",
                    params![db_key],
                );
            }
        }
        let (tok, _) = Self::get_access_token_with_options(ctx, http, None, None)?;
        if tok.is_empty() {
            Ok(None)
        } else {
            Ok(Some(tok))
        }
    }

    /// Resolve an OAuth2 access token with optional explicit `lifetime_secs` (for impersonation)
    /// and `scopes` (for impersonation or service-account JWT exchange).
    /// Matches upstream `store.Load()` used by `gcloud auth print-access-token` (intentionally
    /// ignores `auth/disable_credentials=true`, unlike `LoadIfEnabled()` for API requests).
    pub fn get_access_token_with_options(
        ctx: &RuntimeContext,
        http: &HttpClient,
        lifetime_secs: Option<u64>,
        scopes: Option<&[String]>,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        let has_impersonation = ctx
            .config
            .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
            .is_some_and(|s| !s.is_empty());
        let has_cli_impersonation = ctx
            .flags
            .impersonate_service_account
            .as_deref()
            .is_some_and(|s| !s.is_empty());

        if lifetime_secs.is_some() && !has_cli_impersonation {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Invalid value for [--lifetime]: Lifetime can only be specified when using --impersonate-service-account.".into(),
            });
        }

        if !has_impersonation
            && let Some(custom_scopes) = scopes
            && !custom_scopes.is_empty()
        {
            // Respect top-precedence static token overrides: fail closed instead of silently
            // bypassing --access-token-file / CLOUDSDK_AUTH_ACCESS_TOKEN to a stored SA key.
            let has_static_token = ctx
                .config
                .get_explicit_property("auth", "access_token_file", &ctx.flags)
                .is_some_and(|s| !s.is_empty())
                || std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
                    .ok()
                    .is_some_and(|s| !s.is_empty());
            if has_static_token {
                return Err(GcloudError::AuthError(
                    "Custom [--scopes] cannot be applied to a static access token (--access-token-file / CLOUDSDK_AUTH_ACCESS_TOKEN).".into(),
                ));
            }
            // Support impersonated_service_account and external_account JSON in
            // auth/credential_file_override with --scopes (both are Scoped credentials upstream).
            if let Some(cred_file) =
                ctx.config
                    .get_explicit_property("auth", "credential_file_override", &ctx.flags)
                && !cred_file.is_empty()
            {
                let raw = fs::read_to_string(&cred_file).map_err(|e| {
                    GcloudError::AuthError(format!(
                        "Failed to read credential_file_override [{cred_file}]: {e}"
                    ))
                })?;
                if let Ok(val) = serde_json::from_str::<Value>(&raw)
                    && matches!(
                        val.get("type").and_then(|v| v.as_str()),
                        Some("impersonated_service_account" | "external_account")
                    )
                {
                    let mut scope_list: Vec<String> = custom_scopes.to_vec();
                    for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                        if !scope_list.iter().any(|s| s == extra) {
                            scope_list.push(extra.to_string());
                        }
                    }
                    let (tok, exp, _) = Self::exchange_credential_json_with_options(
                        ctx,
                        http,
                        &raw,
                        Some(&scope_list),
                        lifetime_secs,
                        false,
                        true,
                        false,
                    )?;
                    return Ok((tok, Some(exp)));
                }
            }
            let from_override = ctx
                .config
                .get_explicit_property("auth", "credential_file_override", &ctx.flags)
                .is_some_and(|s| !s.is_empty());
            if let Some(sa) = Self::load_active_service_account_key(ctx)? {
                let mut scope_list: Vec<String> = custom_scopes.to_vec();
                for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                    if !scope_list.iter().any(|s| s == extra) {
                        scope_list.push(extra.to_string());
                    }
                }
                let scope_str = scope_list.join(" ");
                let active_univ = ctx.universe_domain();
                let (tok, exp) = Self::exchange_service_account_with_scope_for_universe(
                    ctx,
                    http,
                    &sa,
                    &scope_str,
                    &active_univ,
                    from_override,
                )?;
                return Ok((tok, Some(exp)));
            }
            if let Some(au) = Self::load_active_authorized_user(ctx)? {
                for s in custom_scopes {
                    let trusted = CLOUDSDK_SCOPES.contains(&s.as_str())
                        || s == "https://www.googleapis.com/auth/drive";
                    if !trusted {
                        return Err(GcloudError::AuthError(format!(
                            "Invalid value for [--scopes]: Invalid scopes value [{s}]. Only standard gcloud scopes are allowed for user credentials."
                        )));
                    }
                }
                let (tok, exp, _) = Self::exchange_refresh_token_with_scopes_opts(
                    ctx,
                    http,
                    &au,
                    Some(custom_scopes),
                    from_override,
                )?;
                return Ok((tok, Some(exp)));
            }
            if let Some(raw_ext) = Self::load_active_credential_json(ctx)?
                && let Ok(val) = serde_json::from_str::<Value>(&raw_ext)
                && val.get("type").and_then(|v| v.as_str()) == Some("external_account")
            {
                let mut scope_list: Vec<String> = custom_scopes.to_vec();
                for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                    if !scope_list.iter().any(|s| s == extra) {
                        scope_list.push(extra.to_string());
                    }
                }
                let (tok, exp, _) = Self::exchange_credential_json_with_options(
                    ctx,
                    http,
                    &raw_ext,
                    Some(&scope_list),
                    lifetime_secs,
                    false,
                    false,
                    false,
                )?;
                return Ok((tok, Some(exp)));
            }
            if ctx
                .config
                .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?
            {
                let gce_target = ctx
                    .account()
                    .filter(|a| Self::is_gce_metadata_account(ctx, a))
                    .or_else(|| Self::gce_default_account(ctx));
                if let Some(gce_acct) = gce_target {
                    Self::check_gce_universe_domain(ctx)?;
                    if ctx.user_output_enabled() {
                        eprintln!(
                            "WARNING: `--scopes` flag may not work as expected and will be ignored for account type gce."
                        );
                    }
                    let mut scope_list: Vec<String> = custom_scopes.to_vec();
                    for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                        if !scope_list.iter().any(|s| s == extra) {
                            scope_list.push(extra.to_string());
                        }
                    }
                    let (tok, exp) =
                        Self::fetch_metadata_access_token_for_scopes(&gce_acct, Some(&scope_list))?;
                    return Ok((tok, Some(exp)));
                }
            }
            return Err(GcloudError::AuthError(
                "You do not currently have an active account selected.\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nIf you have already logged in with a different account, run:\n\n  $ gcloud config set account ACCOUNT\n\nto select an already authenticated account to use.".into(),
            ));
        }

        let (base_token, base_expiry) = Self::get_base_access_token_with_expiry(ctx, http)?;
        Self::maybe_impersonate(
            ctx,
            http,
            base_token,
            base_expiry,
            lifetime_secs,
            scopes,
            false,
        )
    }

    fn load_active_credential_json(ctx: &RuntimeContext) -> Result<Option<String>> {
        if let Some(cred_file) =
            ctx.config
                .get_explicit_property("auth", "credential_file_override", &ctx.flags)
            && !cred_file.is_empty()
        {
            let raw = fs::read_to_string(&cred_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            return Ok(Some(raw));
        }
        if let Some(account) = ctx.account() {
            return Self::read_stored_credential(ctx, &account);
        }
        Ok(None)
    }

    fn load_active_service_account_key(ctx: &RuntimeContext) -> Result<Option<ServiceAccountKey>> {
        if let Some(cred_file) =
            ctx.config
                .get_explicit_property("auth", "credential_file_override", &ctx.flags)
            && !cred_file.is_empty()
        {
            let raw = fs::read_to_string(&cred_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            let val: Value = serde_json::from_str(&raw).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Malformed JSON in credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            if val.get("type").and_then(|v| v.as_str()) == Some("service_account") {
                return serde_json::from_value(val).map(Some).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid service account JSON: {e}"))
                });
            }
            return Ok(None);
        }
        if let Some(account) = ctx.account() {
            if let Some(cred_json) = Self::read_stored_credential(ctx, &account)?
                && let Ok(val) = serde_json::from_str::<Value>(&cred_json)
                && val.get("type").and_then(|v| v.as_str()) == Some("service_account")
            {
                return serde_json::from_value(val).map(Some).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid service account JSON: {e}"))
                });
            }
            return Ok(None);
        }
        // Standard gcloud CLI commands never fall back to GOOGLE_APPLICATION_CREDENTIALS or ADC.
        Ok(None)
    }

    fn load_active_authorized_user(ctx: &RuntimeContext) -> Result<Option<AuthorizedUserCreds>> {
        if let Some(cred_file) =
            ctx.config
                .get_explicit_property("auth", "credential_file_override", &ctx.flags)
            && !cred_file.is_empty()
        {
            let raw = fs::read_to_string(&cred_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            let val: Value = serde_json::from_str(&raw).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Malformed JSON in credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            if matches!(
                val.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                "authorized_user" | ""
            ) && val.get("refresh_token").is_some()
            {
                return serde_json::from_value(val).map(Some).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid authorized_user JSON: {e}"))
                });
            }
            return Ok(None);
        }
        if let Some(account) = ctx.account() {
            if let Some(cred_json) = Self::read_stored_credential(ctx, &account)?
                && let Ok(val) = serde_json::from_str::<Value>(&cred_json)
                && matches!(
                    val.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                    "authorized_user" | ""
                )
                && val.get("refresh_token").is_some()
            {
                return serde_json::from_value(val).map(Some).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid authorized_user JSON: {e}"))
                });
            }
            return Ok(None);
        }
        Ok(None)
    }

    /// Resolve an OAuth2 access token using Python gcloud's exact precedence order.
    /// Returns an empty string when `auth/disable_credentials=true` so HTTP clients send
    /// anonymous/unauthenticated requests (required for GCS/Spanner/PubSub emulators).
    pub fn get_access_token(ctx: &RuntimeContext, http: &HttpClient) -> Result<String> {
        Ok(Self::get_access_token_with_expiry(ctx, http)?.0)
    }

    fn parse_impersonation_chain(raw: &str) -> Result<Vec<&str>> {
        let mut parts = Vec::new();
        for seg in raw.split(',') {
            let trimmed = seg.trim();
            if trimmed.is_empty() {
                return Err(GcloudError::AuthError(format!(
                    "Invalid impersonate_service_account value: [{raw}]"
                )));
            }
            if trimmed.contains(['/', '\\', '?', '#'])
                || trimmed.contains("..")
                || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
            {
                return Err(GcloudError::AuthError(format!(
                    "Invalid impersonate_service_account email: [{trimmed}]"
                )));
            }
            parts.push(trimmed);
        }
        if parts.is_empty() {
            return Err(GcloudError::AuthError(format!(
                "Invalid impersonate_service_account value: [{raw}]"
            )));
        }
        Ok(parts)
    }

    #[allow(clippy::too_many_arguments)]
    fn maybe_impersonate(
        ctx: &RuntimeContext,
        http: &HttpClient,
        base_token: String,
        base_expiry: Option<DateTime<Utc>>,
        lifetime_secs: Option<u64>,
        scopes: Option<&[String]>,
        is_adc: bool,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        if let Some(target_sa_chain) =
            ctx.config
                .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
            && !target_sa_chain.is_empty()
        {
            let parts = Self::parse_impersonation_chain(&target_sa_chain)?;
            let final_sa = *parts.last().expect("non-empty impersonation chain");
            Self::warn_impersonation_once(ctx, final_sa);
            let base = ctx.try_resolve_api_base_url(
                "iamcredentials",
                "https://iamcredentials.googleapis.com/",
            )?;
            let encoded_sa = gcloud_http::encode_path_segment(final_sa);
            let url = format!(
                "{}v1/projects/-/serviceAccounts/{}:generateAccessToken",
                base, encoded_sa
            );
            validate_token_endpoint_url(&url)?;
            let mut body_obj = serde_json::Map::new();
            let scope_list: Vec<String> = match scopes {
                Some(s) if !s.is_empty() => {
                    let mut list = s.to_vec();
                    if !is_adc {
                        for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                            if !list.iter().any(|x| x == extra) {
                                list.push(extra.to_string());
                            }
                        }
                    }
                    list
                }
                _ if is_adc => vec!["https://www.googleapis.com/auth/cloud-platform".to_string()],
                _ => CLOUDSDK_SCOPES.iter().map(|s| (*s).to_string()).collect(),
            };
            body_obj.insert("scope".into(), serde_json::json!(scope_list));
            let eff_lifetime = lifetime_secs.unwrap_or(3600);
            body_obj.insert(
                "lifetime".into(),
                serde_json::json!(format!("{eff_lifetime}s")),
            );
            if parts.len() > 1 {
                let delegates: Vec<String> = parts[..parts.len() - 1]
                    .iter()
                    .map(|d| (*d).to_string())
                    .collect();
                body_obj.insert("delegates".into(), serde_json::json!(delegates));
            } else {
                body_obj.insert("delegates".into(), serde_json::Value::Null);
            }
            let body = serde_json::Value::Object(body_obj);
            http.set_token_refresher(std::sync::Arc::new(Self::force_refresh_access_token));
            let resp = http.api_request_no_redirects_no_quota(
                ctx,
                "POST",
                &url,
                Some(&base_token),
                Some(&body),
                None,
            );
            http.set_token_refresher(std::sync::Arc::new(
                Self::force_refresh_effective_access_token,
            ));
            let resp = resp?;
            if !resp.is_success() {
                return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
            }
            let val = resp.json()?;
            let imp_tok = val
                .get("accessToken")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    GcloudError::AuthError(
                        "IAM Credentials generateAccessToken response missing accessToken".into(),
                    )
                })?;
            let exp = val
                .get("expireTime")
                .and_then(|v| v.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc));
            return Ok((imp_tok.to_string(), exp));
        }
        Ok((base_token, base_expiry))
    }

    /// Mint an audience-bound OIDC identity token (for `cloud-run-proxy` and `auth print-identity-token`).
    pub fn get_identity_token(
        ctx: &RuntimeContext,
        http: &HttpClient,
        audience: &str,
    ) -> Result<String> {
        Self::get_identity_token_with_options(ctx, http, Some(audience), false, None, false, true)
    }

    /// Mint an OIDC identity token with full upstream `gcloud auth print-identity-token` options.
    pub fn get_identity_token_with_options(
        ctx: &RuntimeContext,
        http: &HttpClient,
        audience: Option<&str>,
        include_email: bool,
        gce_token_format: Option<&str>,
        gce_include_license: bool,
        honor_disable_credentials: bool,
    ) -> Result<String> {
        if honor_disable_credentials
            && ctx.config.get_validated_bool_for_command(
                "auth",
                "disable_credentials",
                &ctx.flags,
                false,
                &ctx.command_dot_path,
            )?
        {
            return Err(GcloudError::AuthError(
                "Credentials are disabled (auth/disable_credentials=true).".into(),
            ));
        }
        // 1. Impersonation ALWAYS takes precedence (fail closed on invalid chain or API errors; never fall back)
        // Upstream `surface/auth/print_identity_token.py:33-64`:
        // `do_impersonation = args.IsSpecified('impersonate_service_account')` — ONLY CLI
        // `--impersonate-service-account` triggers impersonation for print-identity-token
        // (NOT config-only `auth/impersonate_service_account`).
        if let Some(target_sa_chain) = ctx
            .flags
            .impersonate_service_account
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            if gce_token_format.is_some() || gce_include_license {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message:
                        "Invalid account type for `--token-format` or `--include-license`. Requires a valid GCE service account."
                            .into(),
                });
            }
            let aud = audience
                .filter(|s| !s.is_empty())
                .unwrap_or(CLOUDSDK_CLIENT_ID);
            let parts = Self::parse_impersonation_chain(target_sa_chain)?;
            let final_sa = *parts.last().expect("non-empty impersonation chain");
            Self::warn_impersonation_once(ctx, final_sa);
            let prev_refresher = http
                .swap_token_refresher(Some(std::sync::Arc::new(Self::force_refresh_access_token)));
            let id_res = (|| -> Result<String> {
                let (base_token, _) = Self::get_base_access_token_with_expiry(ctx, http)?;
                let base = ctx.try_resolve_api_base_url(
                    "iamcredentials",
                    "https://iamcredentials.googleapis.com/",
                )?;
                let encoded_sa = gcloud_http::encode_path_segment(final_sa);
                let url = format!(
                    "{}v1/projects/-/serviceAccounts/{}:generateIdToken",
                    base, encoded_sa
                );
                validate_token_endpoint_url(&url)?;
                let mut body_obj = serde_json::Map::new();
                body_obj.insert("audience".into(), serde_json::json!(aud));
                body_obj.insert("includeEmail".into(), serde_json::json!(include_email));
                if parts.len() > 1 {
                    let delegates: Vec<String> = parts[..parts.len() - 1]
                        .iter()
                        .map(|d| (*d).to_string())
                        .collect();
                    body_obj.insert("delegates".into(), serde_json::json!(delegates));
                } else {
                    body_obj.insert("delegates".into(), Value::Null);
                }
                let body = Value::Object(body_obj);
                let resp = http.api_request_no_redirects_no_quota(
                    ctx,
                    "POST",
                    &url,
                    Some(&base_token),
                    Some(&body),
                    None,
                )?;
                if !resp.is_success() {
                    return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
                }
                let val = resp.json()?;
                val.get("token")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .ok_or_else(|| {
                        GcloudError::AuthError(
                            "IAM Credentials generateIdToken response missing token".into(),
                        )
                    })
            })();
            let _ = http.swap_token_refresher(prev_refresher);
            return id_res;
        }
        // 1b. Static access-token overrides take top precedence and cannot mint OIDC identity
        // tokens without impersonation — fail closed instead of falling through to ambient SA/ADC/metadata.
        if ctx
            .config
            .get_explicit_property("auth", "access_token_file", &ctx.flags)
            .is_some_and(|p| !p.trim().is_empty())
            || std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN").is_ok_and(|t| !t.is_empty())
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "No identity token can be obtained from the current credentials.".into(),
            });
        }
        // 2. credential_file_override (fail closed — never fall through to active account / ADC / metadata)
        if let Some(cred_file) =
            ctx.config
                .get_explicit_property("auth", "credential_file_override", &ctx.flags)
            && !cred_file.is_empty()
        {
            let raw = fs::read_to_string(&cred_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            let val: Value = serde_json::from_str(&raw).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Malformed JSON in credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            match val.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                "service_account" => {
                    if include_email {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--include-email`. Requires an impersonate service account.".into(),
                        });
                    }
                    if gce_token_format.is_some() || gce_include_license {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--token-format` or `--include-license`. Requires a valid GCE service account.".into(),
                        });
                    }
                    let aud = audience
                        .filter(|s| !s.is_empty())
                        .unwrap_or(CLOUDSDK_CLIENT_ID);
                    let sa: ServiceAccountKey = serde_json::from_value(val).map_err(|e| {
                        GcloudError::AuthError(format!("Invalid service account JSON: {e}"))
                    })?;
                    return Self::exchange_service_account_id_token_opts(ctx, http, &sa, aud, true);
                }
                "authorized_user" | "" => {
                    if audience.is_some_and(|a| !a.is_empty()) {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--audiences`. Requires valid service account.".into(),
                        });
                    }
                    if include_email {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--include-email`. Requires an impersonate service account.".into(),
                        });
                    }
                    if gce_token_format.is_some() || gce_include_license {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--token-format` or `--include-license`. Requires a valid GCE service account.".into(),
                        });
                    }
                    let au: AuthorizedUserCreds = serde_json::from_value(val).map_err(|e| {
                        GcloudError::AuthError(format!("Invalid authorized_user JSON: {e}"))
                    })?;
                    let (_, _, id_tok_opt) =
                        Self::exchange_refresh_token_with_scopes_opts(ctx, http, &au, None, true)?;
                    if let Some(id_tok) = id_tok_opt
                        && audience.is_none_or(|a| jwt_id_token_valid_for_audience(&id_tok, a))
                    {
                        return Ok(id_tok);
                    }
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "No identity token can be obtained from the current credentials."
                            .into(),
                    });
                }
                "impersonated_service_account" => {
                    if gce_token_format.is_some() || gce_include_license {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--token-format` or `--include-license`. Requires a valid GCE service account.".into(),
                        });
                    }
                    let aud = audience
                        .filter(|s| !s.is_empty())
                        .unwrap_or(CLOUDSDK_CLIENT_ID);
                    let src = val.get("source_credentials").ok_or_else(|| {
                        GcloudError::AuthError(
                            "impersonated_service_account missing source_credentials".into(),
                        )
                    })?;
                    let imp_url = val
                        .get("service_account_impersonation_url")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| {
                            GcloudError::AuthError(
                                "impersonated_service_account missing service_account_impersonation_url"
                                    .into(),
                            )
                        })?;
                    let id_url = imp_url.replace(":generateAccessToken", ":generateIdToken");
                    validate_token_endpoint_url(&id_url)?;
                    let src_raw = serde_json::to_string(src).unwrap_or_default();
                    let src_is_au = matches!(
                        src.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                        "authorized_user" | ""
                    );
                    let iam_scopes = vec!["https://www.googleapis.com/auth/iam".to_string()];
                    let (src_tok, _, _) = Self::exchange_credential_json_with_options(
                        ctx,
                        http,
                        &src_raw,
                        if src_is_au { None } else { Some(&iam_scopes) },
                        None,
                        true,
                        false,
                        false,
                    )?;
                    let mut body_obj = serde_json::Map::new();
                    body_obj.insert("audience".into(), serde_json::json!(aud));
                    body_obj.insert("includeEmail".into(), serde_json::json!(include_email));
                    if let Some(dels) = val.get("delegates") {
                        body_obj.insert("delegates".into(), dels.clone());
                    }
                    let body = Value::Object(body_obj);
                    let resp = http.api_request_no_redirects_no_quota(
                        ctx,
                        "POST",
                        &id_url,
                        Some(&src_tok),
                        Some(&body),
                        None,
                    )?;
                    if !resp.is_success() {
                        return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
                    }
                    let resp_val = resp.json()?;
                    return resp_val
                        .get("token")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .ok_or_else(|| {
                            GcloudError::AuthError(
                                "IAM Credentials generateIdToken response missing token".into(),
                            )
                        });
                }
                _ => {
                    return Err(GcloudError::AuthError(format!(
                        "credential_file_override [{cred_file}] does not support minting OIDC identity tokens."
                    )));
                }
            }
        }
        // 3. Explicit active account (fail closed — never fall through to ADC / metadata for a different identity!)
        let check_gce = ctx
            .config
            .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?;
        if let Some(account) = ctx.account() {
            let Some(cred_json) = Self::read_stored_credential(ctx, &account)? else {
                // Allow GCE VM metadata account if explicitly matching; verify existence and
                // universe domain BEFORE fetching `/identity` (matching upstream `store.py`).
                if check_gce && Self::is_gce_metadata_account(ctx, &account) {
                    Self::check_gce_universe_domain(ctx)?;
                    if include_email {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid account type for `--include-email`. Requires an impersonate service account.".into(),
                        });
                    }
                    if gce_include_license && gce_token_format != Some("full") {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "`--include-license` can only be specified when `--token-format=full`.".into(),
                        });
                    }
                    let gce_aud = audience
                        .filter(|s| !s.is_empty())
                        .unwrap_or(CLOUDSDK_CLIENT_ID);
                    if let Ok(tok) = Self::fetch_metadata_identity_token_for(
                        &account,
                        gce_aud,
                        gce_token_format,
                        gce_include_license,
                    ) {
                        return Ok(tok);
                    }
                }
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "Your current active account [{account}] does not have any valid credentials\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nFor service account, please activate it first:\n\n  $ gcloud auth activate-service-account ACCOUNT"
                    ),
                });
            };
            let val: Value = serde_json::from_str(&cred_json).map_err(|e| {
                GcloudError::AuthError(format!("Malformed credentials for [{account}]: {e}"))
            })?;
            let cred_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if cred_type == "service_account" {
                if include_email {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "Invalid account type for `--include-email`. Requires an impersonate service account.".into(),
                    });
                }
                if gce_token_format.is_some() || gce_include_license {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "Invalid account type for `--token-format` or `--include-license`. Requires a valid GCE service account.".into(),
                    });
                }
                let aud = audience
                    .filter(|s| !s.is_empty())
                    .unwrap_or(CLOUDSDK_CLIENT_ID);
                let sa: ServiceAccountKey = serde_json::from_value(val).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid service account JSON: {e}"))
                })?;
                return Self::exchange_service_account_id_token(ctx, http, &sa, aud);
            }
            if audience.is_some_and(|a| !a.is_empty()) {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message:
                        "Invalid account type for `--audiences`. Requires valid service account."
                            .into(),
                });
            }
            if include_email {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Invalid account type for `--include-email`. Requires an impersonate service account.".into(),
                });
            }
            if gce_token_format.is_some() || gce_include_license {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message:
                        "Invalid account type for `--token-format` or `--include-license`. Requires a valid GCE service account."
                            .into(),
                });
            }
            // Upstream `print_identity_token.py`: `refresh_user_account_credentials=True`
            // always refreshes authorized_user credentials via POST /token instead of reusing
            // a stale cached id_token.
            if matches!(cred_type, "authorized_user" | "") {
                let au: AuthorizedUserCreds = serde_json::from_value(val).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid authorized_user JSON: {e}"))
                })?;
                let (access_tok, exp, id_tok_opt) =
                    Self::exchange_refresh_token_full(ctx, http, &au)?;
                let _ = Self::write_cached_token_with_id_token(
                    ctx,
                    &account,
                    &access_tok,
                    exp,
                    id_tok_opt.as_deref(),
                );
                if let Some(refreshed_id_tok) = id_tok_opt
                    && audience
                        .is_none_or(|a| jwt_id_token_valid_for_audience(&refreshed_id_tok, a))
                {
                    return Ok(refreshed_id_tok);
                }
            }
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "No identity token can be obtained from the current credentials.".into(),
            });
        }
        // 4. GCE metadata server (standard gcloud CLI never falls back to ADC / GOOGLE_APPLICATION_CREDENTIALS)
        if check_gce && Self::gce_default_account(ctx).is_some() {
            Self::check_gce_universe_domain(ctx)?;
            if include_email {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Invalid account type for `--include-email`. Requires an impersonate service account.".into(),
                });
            }
            if gce_include_license && gce_token_format != Some("full") {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message:
                        "`--include-license` can only be specified when `--token-format=full`."
                            .into(),
                });
            }
            let gce_aud = audience
                .filter(|s| !s.is_empty())
                .unwrap_or(CLOUDSDK_CLIENT_ID);
            if let Ok(tok) =
                Self::fetch_metadata_identity_token(gce_aud, gce_token_format, gce_include_license)
            {
                return Ok(tok);
            }
        }
        Err(GcloudError::AuthError(
            "You do not currently have an active account selected.\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nIf you have already logged in with a different account, run:\n\n  $ gcloud config set account ACCOUNT\n\nto select an already authenticated account to use.".into(),
        ))
    }

    fn gce_metadata_accounts(ctx: &RuntimeContext) -> Vec<String> {
        let mut gce_accounts: Vec<String> = Vec::new();
        if let Some(sa_list) = gcloud_core::config::query_gce_metadata(
            &ctx.config.config_dir,
            "/computeMetadata/v1/instance/service-accounts/",
        ) {
            for line in sa_list.lines() {
                let s = line.trim().trim_end_matches('/');
                if !s.is_empty()
                    && s != "default"
                    && s != gcloud_core::config::CLOUDTOP_COMMON_SERVICE_ACCOUNT
                    && !gce_accounts.iter().any(|x| x == s)
                {
                    gce_accounts.push(s.to_string());
                }
            }
        }
        if let Some(def_email) = gcloud_core::config::query_gce_metadata(
            &ctx.config.config_dir,
            "/computeMetadata/v1/instance/service-accounts/default/email",
        ) {
            let e = def_email.trim().to_string();
            if !e.is_empty()
                && e != gcloud_core::config::CLOUDTOP_COMMON_SERVICE_ACCOUNT
                && !gce_accounts.iter().any(|x| x == &e)
            {
                gce_accounts.push(e);
            }
        }
        gce_accounts
    }

    fn gce_default_account(ctx: &RuntimeContext) -> Option<String> {
        gcloud_core::config::query_gce_metadata(
            &ctx.config.config_dir,
            "/computeMetadata/v1/instance/service-accounts/default/email",
        )
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != gcloud_core::config::CLOUDTOP_COMMON_SERVICE_ACCOUNT)
    }

    fn is_gce_metadata_account(ctx: &RuntimeContext, account: &str) -> bool {
        Self::gce_metadata_accounts(ctx)
            .iter()
            .any(|g| g == account)
    }

    /// Upstream `core/credentials/store.py:169-204` (`_HandleGceUniverseDomain`):
    /// verify that GCE metadata credentials match an explicitly configured `core/universe_domain`
    /// so GCE tokens are never leaked across universes.
    fn check_gce_universe_domain(ctx: &RuntimeContext) -> Result<()> {
        let gce_univ = gcloud_core::config::query_gce_metadata(
            &ctx.config.config_dir,
            "/computeMetadata/v1/universe/universe-domain",
        )
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "googleapis.com".to_string());
        let ctx_univ = ctx.validated_universe_domain()?;
        if ctx_univ != gce_univ {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Your credentials are from \"{gce_univ}\", but your [core/universe_domain] property is set to \"{ctx_univ}\". Update your active account to an account from \"{ctx_univ}\" or update the [core/universe_domain] property to \"{gce_univ}\"."
                ),
            });
        }
        Ok(())
    }

    fn warn_impersonation_once(ctx: &RuntimeContext, final_sa: &str) {
        static IMPERSONATION_WARNED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        let verbosity = ctx
            .config
            .get_property("core", "verbosity", &ctx.flags)
            .unwrap_or_default();
        if !matches!(verbosity.as_str(), "error" | "critical" | "none")
            && !IMPERSONATION_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            eprintln!(
                "WARNING: This command is using service account impersonation. All API calls will be executed as [{final_sa}]."
            );
        }
    }

    fn get_base_access_token_with_expiry(
        ctx: &RuntimeContext,
        http: &HttpClient,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        // Upstream store.py precedence: CLOUDSDK_AUTH_ACCESS_TOKEN > auth/access_token_file
        // Check non-empty raw string BEFORE trimming so whitespace-only values fail closed.
        if let Ok(raw_tok) = std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
            && !raw_tok.is_empty()
        {
            let tok = raw_tok.trim().to_string();
            if tok.is_empty() {
                return Err(GcloudError::AuthError(
                    "No access token could be obtained from the current credentials.".into(),
                ));
            }
            return Ok((tok, None));
        }

        if let Some(tok_file) = ctx
            .config
            .get_property("auth", "access_token_file", &ctx.flags)
            && !tok_file.is_empty()
        {
            let tok = fs::read_to_string(&tok_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read access_token_file [{tok_file}]: {e}"
                ))
            })?;
            let tok = tok.trim().to_string();
            if tok.is_empty() {
                return Err(GcloudError::AuthError(format!(
                    "The access_token_file [{tok_file}] is empty."
                )));
            }
            return Ok((tok, None));
        }

        if let Some(cred_file) =
            ctx.config
                .get_explicit_property("auth", "credential_file_override", &ctx.flags)
            && !cred_file.is_empty()
        {
            let raw = fs::read_to_string(&cred_file).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read credential_file_override [{cred_file}]: {e}"
                ))
            })?;
            let (token, expiry, _) = Self::exchange_credential_json_with_options(
                ctx, http, &raw, None, None, false, true, false,
            )?;
            return Ok((token, Some(expiry)));
        }

        if let Some(account) = ctx.account() {
            if let Some(cred_json) = Self::read_stored_credential(ctx, &account)? {
                // Upstream `core/credentials/creds.py:210-235`: evaluate
                // `auth/service_account_use_self_signed_jwt` BEFORE returning a cached
                // OAuth2 token from `access_tokens.db` so invalid values error immediately
                // and enabling SSJ mints a self-signed JWT instead of reusing an OAuth2 token.
                let use_ssj = if let Ok(v) = serde_json::from_str::<Value>(&cred_json)
                    && v.get("type").and_then(|t| t.as_str()) == Some("service_account")
                    && let Ok(sa) = serde_json::from_value::<ServiceAccountKey>(v)
                {
                    Self::should_use_self_signed_jwt(ctx, &sa)?
                } else {
                    false
                };
                if !use_ssj
                    && let Some((cached, exp)) = Self::read_cached_token_with_expiry(ctx, &account)?
                {
                    return Ok((cached, exp));
                }
                let (token, expiry, id_token) =
                    Self::exchange_credential_json_full(ctx, http, &cred_json)?;
                if !use_ssj {
                    let _ = Self::write_cached_token_with_id_token(
                        ctx,
                        &account,
                        &token,
                        expiry,
                        id_token.as_deref(),
                    );
                }
                return Ok((token, Some(expiry)));
            }
            // Support GCE VM service account when active account is on GCE metadata server;
            // verify existence and universe domain BEFORE requesting `/token`.
            if ctx
                .config
                .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?
                && Self::is_gce_metadata_account(ctx, &account)
            {
                Self::check_gce_universe_domain(ctx)?;
                if let Ok((tok, exp)) = Self::fetch_metadata_access_token_for(&account) {
                    return Ok((tok, Some(exp)));
                }
            }
            return Err(GcloudError::AuthError(format!(
                "Your current active account [{account}] does not have any valid credentials\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nFor service account, please activate it first:\n\n  $ gcloud auth activate-service-account ACCOUNT"
            )));
        }

        // Standard gcloud CLI never falls back to GOOGLE_APPLICATION_CREDENTIALS or ADC.
        if ctx
            .config
            .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?
            && Self::gce_default_account(ctx).is_some()
        {
            Self::check_gce_universe_domain(ctx)?;
            if let Ok((tok, exp)) = Self::fetch_metadata_access_token() {
                return Ok((tok, Some(exp)));
            }
        }

        Err(GcloudError::AuthError(
            "You do not currently have an active account selected.\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nIf you have already logged in with a different account, run:\n\n  $ gcloud config set account ACCOUNT\n\nto select an already authenticated account to use.".into(),
        ))
    }

    pub fn get_adc_access_token_with_options(
        ctx: &RuntimeContext,
        http: &HttpClient,
        lifetime_secs: Option<u64>,
        scopes: Option<&[String]>,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        let has_impersonation = ctx
            .config
            .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
            .is_some_and(|s| !s.is_empty());
        // When not using CLI --impersonate-service-account, pass scopes/lifetime into the
        // credential exchange itself (and fail closed if unsupported) so --scopes is never ignored.
        let (exch_scopes, exch_lifetime) = if has_impersonation {
            (None, None)
        } else {
            (scopes, lifetime_secs)
        };
        // When CLI `--impersonate-service-account` is specified on an `impersonated_service_account`
        // ADC file, upstream overrides the target principal directly from `source_credentials`
        // (1 impersonation hop, never double-impersonating through the ADC's original target).
        let exchange_adc_raw = |raw: &str| -> Result<(String, Option<DateTime<Utc>>)> {
            if has_impersonation
                && let Ok(val) = serde_json::from_str::<Value>(raw)
                && val.get("type").and_then(|v| v.as_str()) == Some("impersonated_service_account")
                && let Some(src) = val.get("source_credentials")
            {
                let src_raw = serde_json::to_string(src).unwrap_or_default();
                let src_is_au = matches!(
                    src.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                    "authorized_user" | ""
                );
                let iam_scope = vec!["https://www.googleapis.com/auth/iam".to_string()];
                let (src_tok, src_exp, _) = Self::exchange_credential_json_with_options(
                    ctx,
                    http,
                    &src_raw,
                    if src_is_au { None } else { Some(&iam_scope) },
                    None,
                    true,
                    false,
                    false,
                )?;
                return Self::maybe_impersonate(
                    ctx,
                    http,
                    src_tok,
                    Some(src_exp),
                    lifetime_secs,
                    scopes,
                    true,
                );
            }
            let (token, expiry, _) = Self::exchange_credential_json_with_options(
                ctx,
                http,
                raw,
                exch_scopes,
                exch_lifetime,
                true,
                false,
                true,
            )?;
            Self::maybe_impersonate(ctx, http, token, Some(expiry), lifetime_secs, scopes, true)
        };
        if let Ok(gac) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
            && !gac.is_empty()
        {
            let raw = fs::read_to_string(&gac).map_err(|e| {
                GcloudError::CommandError {
                    command: "gcloud.auth.application-default.print-access-token".into(),
                    message: format!(
                        "File {gac} was not found or could not be read (GOOGLE_APPLICATION_CREDENTIALS): {e}"
                    ),
                }
            })?;
            return exchange_adc_raw(&raw);
        }
        let adc = Self::adc_path(ctx);
        if adc.exists() {
            let raw = fs::read_to_string(&adc)?;
            return exchange_adc_raw(&raw);
        }
        let gce_scopes: Option<Vec<String>> = if !has_impersonation {
            scopes.filter(|s| !s.is_empty()).map(|s| {
                let mut list = s.to_vec();
                for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                    if !list.iter().any(|x| x == extra) {
                        list.push(extra.to_string());
                    }
                }
                list
            })
        } else {
            None
        };
        let (base_tok, base_exp) = if let Ok((tok, exp)) =
            Self::fetch_metadata_access_token_for_scopes("default", gce_scopes.as_deref())
        {
            if !has_impersonation && lifetime_secs.is_some() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Custom --lifetime is not supported for GCE metadata credentials without --impersonate-service-account.".into(),
                });
            }
            if gce_scopes.is_some() && ctx.user_output_enabled() {
                eprintln!(
                    "WARNING: `--scopes` flag may not work as expected and will be ignored for account type gce."
                );
            }
            (tok, Some(exp))
        } else {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.application-default.print-access-token".into(),
                message: "Your default credentials were not found. To set up Application Default Credentials, see https://cloud.google.com/docs/authentication/external/set-up-adc for more information.".into(),
            });
        };
        Self::maybe_impersonate(ctx, http, base_tok, base_exp, lifetime_secs, scopes, true)
    }

    pub fn get_adc_access_token_with_expiry(
        ctx: &RuntimeContext,
        http: &HttpClient,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        Self::get_adc_access_token_with_options(ctx, http, None, None)
    }

    pub fn get_adc_access_token(ctx: &RuntimeContext, http: &HttpClient) -> Result<String> {
        Ok(Self::get_adc_access_token_with_expiry(ctx, http)?.0)
    }

    fn fetch_metadata_raw(path_and_query: &str) -> Result<String> {
        use std::io::{Read, Write};
        use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
        if std::env::var("NO_GCE_CHECK")
            .ok()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        {
            return Err(GcloudError::AuthError(
                "GCE metadata disabled via NO_GCE_CHECK=true".into(),
            ));
        }
        let env_host = std::env::var("GCE_METADATA_HOST")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("GCE_METADATA_ROOT")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });
        let format_host_addr = |raw: &str| -> (String, String) {
            if raw.starts_with('[') {
                if raw.contains("]:") {
                    (raw.to_string(), raw.to_string())
                } else {
                    (raw.to_string(), format!("{raw}:80"))
                }
            } else if raw.matches(':').count() >= 2 {
                // Unbracketed IPv6 literal
                (format!("[{raw}]"), format!("[{raw}]:80"))
            } else if raw.contains(':') {
                (raw.to_string(), raw.to_string())
            } else {
                (raw.to_string(), format!("{raw}:80"))
            }
        };
        let raw_host = env_host
            .as_deref()
            .unwrap_or("metadata.google.internal")
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/');

        let (host_header, addr_str) = format_host_addr(raw_host);

        let fallback_ip = std::env::var("GCE_METADATA_IP")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "169.254.169.254".to_string());
        let (_, fallback_addr) = format_host_addr(
            fallback_ip
                .trim_start_matches("http://")
                .trim_start_matches("https://")
                .trim_end_matches('/'),
        );
        let addrs: Vec<SocketAddr> = match addr_str.to_socket_addrs() {
            Ok(it) => {
                let v: Vec<SocketAddr> = it.collect();
                if v.is_empty() && env_host.is_none() {
                    fallback_addr.parse().into_iter().collect()
                } else {
                    v
                }
            }
            Err(_) if env_host.is_none() => fallback_addr.parse().into_iter().collect(),
            Err(_) => Vec::new(),
        };
        if addrs.is_empty() {
            return Err(GcloudError::AuthError("Metadata server unreachable".into()));
        }
        let mut last_err = None;
        let mut connected = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(500)) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let mut s = connected.ok_or_else(|| {
            GcloudError::AuthError(format!(
                "Metadata connect failed: {}",
                last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "no reachable address".into())
            ))
        })?;
        let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        let _ = s.set_write_timeout(Some(std::time::Duration::from_secs(2)));
        let req = format!(
            "GET {path_and_query} HTTP/1.1\r\nHost: {host_header}\r\nMetadata-Flavor: Google\r\nConnection: close\r\n\r\n"
        );
        s.write_all(req.as_bytes())?;
        // Frame HTTP/1.1 response properly (headers up to `\r\n\r\n`, then exact `Content-Length`
        // or chunked body) so keep-alive metadata servers never block waiting for TCP EOF.
        let mut resp = Vec::new();
        let mut buf = [0u8; 4096];
        let mut sep_pos: Option<usize> = None;
        let mut content_length: Option<usize> = None;
        let mut is_chunked = false;
        loop {
            let n = s.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if resp.len() + n > 1024 * 1024 {
                return Err(GcloudError::AuthError(
                    "Metadata response exceeded 1 MiB limit".into(),
                ));
            }
            resp.extend_from_slice(&buf[..n]);
            if sep_pos.is_none()
                && let Some(pos) = resp.windows(4).position(|w| w == b"\r\n\r\n")
            {
                sep_pos = Some(pos);
                let head_tmp = String::from_utf8_lossy(&resp[..pos]);
                for l in head_tmp.lines() {
                    if let Some((k, v)) = l.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse::<usize>().ok();
                        } else if k.trim().eq_ignore_ascii_case("transfer-encoding")
                            && v.to_ascii_lowercase().contains("chunked")
                        {
                            is_chunked = true;
                        }
                    }
                }
            }
            if let Some(pos) = sep_pos {
                let body_so_far = &resp[pos + 4..];
                if let Some(cl) = content_length
                    && body_so_far.len() >= cl
                {
                    resp.truncate(pos + 4 + cl);
                    break;
                }
                if is_chunked && decode_chunked_bytes(body_so_far).is_ok() {
                    break;
                }
            }
        }
        let Some(sep_pos) = sep_pos else {
            return Err(GcloudError::AuthError("Malformed metadata response".into()));
        };
        let head = String::from_utf8_lossy(&resp[..sep_pos]);
        let body_bytes = &resp[sep_pos + 4..];
        let status_code = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1));
        if status_code != Some("200") {
            return Err(GcloudError::AuthError(format!(
                "Metadata server returned HTTP {}",
                status_code.unwrap_or("unknown")
            )));
        }
        let has_google_flavor = head.lines().any(|l| {
            l.split_once(':')
                .map(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("metadata-flavor")
                        && v.trim().eq_ignore_ascii_case("google")
                })
                .unwrap_or(false)
        });
        if !has_google_flavor {
            return Err(GcloudError::AuthError(
                "Metadata response missing required 'Metadata-Flavor: Google' header".into(),
            ));
        }
        let is_chunked = head.lines().any(|l| {
            l.split_once(':')
                .map(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("transfer-encoding")
                        && v.to_ascii_lowercase().contains("chunked")
                })
                .unwrap_or(false)
        });
        let decoded = if is_chunked {
            decode_chunked_bytes(body_bytes)?
        } else {
            body_bytes.to_vec()
        };
        Ok(String::from_utf8_lossy(&decoded).into_owned())
    }

    fn fetch_metadata_access_token_for_scopes(
        account: &str,
        scopes: Option<&[String]>,
    ) -> Result<(String, DateTime<Utc>)> {
        gcloud_http::validate_path_segment(account, "metadata account")
            .map_err(|_| GcloudError::AuthError("Invalid metadata account".into()))?;
        let encoded = gcloud_http::encode_path_segment(account);
        let path = if let Some(sc) = scopes.filter(|s| !s.is_empty()) {
            let joined = sc.join(",");
            let qs = gcloud_http::build_query_string(&[("scopes", joined.as_str())]);
            format!("/computeMetadata/v1/instance/service-accounts/{encoded}/token?{qs}")
        } else {
            format!("/computeMetadata/v1/instance/service-accounts/{encoded}/token")
        };
        let body = Self::fetch_metadata_raw(&path)?;
        let val: Value = serde_json::from_str(body.trim())
            .map_err(|e| GcloudError::AuthError(format!("Metadata JSON error: {e}")))?;
        let tok = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| GcloudError::AuthError("Metadata response missing access_token".into()))?
            .to_string();
        let exp_secs = val
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .unwrap_or(3600);
        Ok((tok, safe_expiry_from_secs(exp_secs)?))
    }

    fn fetch_metadata_access_token_for(account: &str) -> Result<(String, DateTime<Utc>)> {
        Self::fetch_metadata_access_token_for_scopes(account, None)
    }

    fn fetch_metadata_access_token() -> Result<(String, DateTime<Utc>)> {
        Self::fetch_metadata_access_token_for("default")
    }

    fn fetch_metadata_identity_token_for(
        account: &str,
        audience: &str,
        format: Option<&str>,
        include_license: bool,
    ) -> Result<String> {
        gcloud_http::validate_path_segment(account, "metadata account")
            .map_err(|_| GcloudError::AuthError("Invalid metadata account".into()))?;
        let encoded = gcloud_http::encode_path_segment(account);
        let fmt_val = format.filter(|s| !s.is_empty()).unwrap_or("standard");
        let lic_val = if include_license { "TRUE" } else { "FALSE" };
        let q: Vec<(&str, &str)> = vec![
            ("audience", audience),
            ("format", fmt_val),
            ("licenses", lic_val),
        ];
        let qs = gcloud_http::build_query_string(&q);
        let body = Self::fetch_metadata_raw(&format!(
            "/computeMetadata/v1/instance/service-accounts/{encoded}/identity?{qs}"
        ))?;
        Ok(body.trim().to_string())
    }

    fn fetch_metadata_identity_token(
        audience: &str,
        format: Option<&str>,
        include_license: bool,
    ) -> Result<String> {
        Self::fetch_metadata_identity_token_for("default", audience, format, include_license)
    }

    fn precreate_private_file(path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let file = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(path)
                .map_err(|e| {
                    if e.raw_os_error() == Some(libc::ELOOP) {
                        GcloudError::AuthError(format!(
                            "Refusing to write credentials to symlink [{}]",
                            path.display()
                        ))
                    } else {
                        GcloudError::Io(e)
                    }
                })?;
            // fchmod via opened fd — no symlink TOCTOU
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(not(unix))]
        {
            if let Ok(meta) = fs::symlink_metadata(path)
                && meta.file_type().is_symlink()
            {
                return Err(GcloudError::AuthError(format!(
                    "Refusing to write credentials to symlink [{}]",
                    path.display()
                )));
            }
            let _ = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(path)?;
        }
        Ok(())
    }

    fn open_readonly_db(path: &Path) -> Result<Connection> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| {
            GcloudError::AuthError(format!("Failed to open {} read-only: {e}", path.display()))
        })?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        Ok(conn)
    }

    fn init_credentials_db(path: &Path) -> Result<Connection> {
        Self::precreate_private_file(path)?;
        let conn = Connection::open(path)
            .map_err(|e| GcloudError::AuthError(format!("Failed to open credentials.db: {e}")))?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        let _ = conn.pragma_update(None, "journal_mode", "MEMORY");
        conn.execute(
            "CREATE TABLE IF NOT EXISTS credentials (account_id TEXT PRIMARY KEY, value BLOB)",
            [],
        )
        .map_err(|e| GcloudError::AuthError(format!("Failed to init credentials table: {e}")))?;
        Ok(conn)
    }

    fn init_access_tokens_db(path: &Path) -> Result<Connection> {
        Self::precreate_private_file(path)?;
        let conn = Connection::open(path)
            .map_err(|e| GcloudError::AuthError(format!("Failed to open access_tokens.db: {e}")))?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        let _ = conn.pragma_update(None, "journal_mode", "MEMORY");
        conn.execute(
            "CREATE TABLE IF NOT EXISTS access_tokens (account_id TEXT PRIMARY KEY, access_token TEXT, token_expiry TIMESTAMP, rapt_token TEXT, id_token TEXT, regional_access_boundary TEXT, regional_access_boundary_expiry TIMESTAMP)",
            [],
        )
        .map_err(|e| GcloudError::AuthError(format!("Failed to init access_tokens table: {e}")))?;
        // Migrate legacy access_tokens.db schemas (matching upstream `creds.py:612-649`).
        let mut existing_cols = std::collections::HashSet::new();
        if let Ok(mut stmt) = conn.prepare("PRAGMA table_info(\"access_tokens\")")
            && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1))
        {
            for col in rows.flatten() {
                existing_cols.insert(col);
            }
        }
        for (col, ty) in [
            ("rapt_token", "TEXT"),
            ("id_token", "TEXT"),
            ("regional_access_boundary", "TEXT"),
            ("regional_access_boundary_expiry", "TIMESTAMP"),
        ] {
            if !existing_cols.is_empty() && !existing_cols.contains(col) {
                let _ = conn.execute(
                    &format!("ALTER TABLE access_tokens ADD COLUMN {col} {ty}"),
                    [],
                );
            }
        }
        Ok(conn)
    }

    /// Format a SQLite `account_id` matching upstream `_AccountIdFormatter` (`creds.py:264-324`):
    /// `<account>` for default `googleapis.com`, `<account>#<universe_domain>` for non-default universes.
    fn format_db_account_id_for_universe(account: &str, universe: &str) -> String {
        if account.contains('#') {
            return account.to_string();
        }
        if universe == "googleapis.com" {
            account.to_string()
        } else {
            format!("{account}#{universe}")
        }
    }

    fn format_db_account_id(ctx: &RuntimeContext, account: &str) -> String {
        let universe = ctx.universe_domain();
        Self::format_db_account_id_for_universe(account, &universe)
    }

    pub fn read_stored_credential(ctx: &RuntimeContext, account: &str) -> Result<Option<String>> {
        let db_path = Self::credentials_db_path(ctx);
        if !db_path.exists() {
            return Ok(None);
        }
        let db_key = Self::format_db_account_id(ctx, account);
        let conn = Self::open_readonly_db(&db_path)?;
        let mut stmt = match conn.prepare("SELECT value FROM credentials WHERE account_id = ?1") {
            Ok(s) => s,
            Err(e) if e.to_string().contains("no such table") => return Ok(None),
            Err(e) => return Err(GcloudError::AuthError(e.to_string())),
        };
        let mut rows = stmt
            .query(params![db_key])
            .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        if let Some(row) = rows
            .next()
            .map_err(|e| GcloudError::AuthError(e.to_string()))?
            && let Some(s) = read_sqlite_text_or_blob(row, 0)
        {
            return Ok(Some(s));
        }
        // Upstream `creds.py:Load`: if the account exists under other universe domains in
        // credentials.db, fail closed with the universe-domain mismatch error instead of
        // silently falling through to GCE metadata or "does not have valid credentials".
        let base_acct = account.split('#').next().unwrap_or(account);
        if let Ok(mut all_stmt) = conn.prepare("SELECT account_id FROM credentials")
            && let Ok(mut all_rows) = all_stmt.query([])
        {
            let mut found_universes: Vec<String> = Vec::new();
            while let Ok(Some(r)) = all_rows.next() {
                if let Ok(aid) = r.get::<_, String>(0) {
                    let (a_base, a_univ) = match aid.split_once('#') {
                        Some((b, u)) => (b, u.to_string()),
                        None => (aid.as_str(), "googleapis.com".to_string()),
                    };
                    if a_base == base_acct && !found_universes.contains(&a_univ) {
                        found_universes.push(a_univ);
                    }
                }
            }
            if !found_universes.is_empty() {
                let cur_univ = ctx.universe_domain();
                let list_str = found_universes.join(", ");
                return Err(GcloudError::AuthError(format!(
                    "The account [{base_acct}] is available in the following universe domain(s): [{list_str}], but it is not available in [{cur_univ}] which is specified by the [core/universe_domain] property. Update your active account to an account from {cur_univ} or update the [core/universe_domain] property to one of [{list_str}]."
                )));
            }
        }
        Ok(None)
    }

    pub fn read_cached_token_with_expiry(
        ctx: &RuntimeContext,
        account: &str,
    ) -> Result<Option<(String, Option<DateTime<Utc>>)>> {
        let db_path = Self::access_tokens_db_path(ctx);
        if !db_path.exists() {
            return Ok(None);
        }
        let db_key = Self::format_db_account_id(ctx, account);
        let conn = Self::open_readonly_db(&db_path)?;
        let mut stmt = match conn
            .prepare("SELECT access_token, token_expiry FROM access_tokens WHERE account_id = ?1")
        {
            Ok(s) => s,
            Err(e) if e.to_string().contains("no such table") => return Ok(None),
            Err(e) => return Err(GcloudError::AuthError(e.to_string())),
        };
        let mut rows = stmt
            .query(params![db_key])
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
                return Ok(Some((tok, parse_expiry(&exp))));
            }
        }
        Ok(None)
    }

    pub fn read_cached_token(ctx: &RuntimeContext, account: &str) -> Result<Option<String>> {
        Ok(Self::read_cached_token_with_expiry(ctx, account)?.map(|(t, _)| t))
    }

    #[allow(dead_code)]
    fn read_cached_id_token(ctx: &RuntimeContext, account: &str) -> Result<Option<String>> {
        let db_path = Self::access_tokens_db_path(ctx);
        if !db_path.exists() {
            return Ok(None);
        }
        let db_key = Self::format_db_account_id(ctx, account);
        let conn = Self::open_readonly_db(&db_path)?;
        let mut stmt = match conn
            .prepare("SELECT id_token, token_expiry FROM access_tokens WHERE account_id = ?1")
        {
            Ok(s) => s,
            Err(e) if e.to_string().contains("no such table") => return Ok(None),
            Err(e) => return Err(GcloudError::AuthError(e.to_string())),
        };
        let mut rows = stmt
            .query(params![db_key])
            .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        if let Some(row) = rows
            .next()
            .map_err(|e| GcloudError::AuthError(e.to_string()))?
        {
            let tok: Option<String> = row.get(0).ok();
            let exp: Option<String> = row.get(1).ok();
            if let (Some(t), Some(e)) = (tok, exp)
                && !t.is_empty()
                && !is_expired(&e)
            {
                return Ok(Some(t));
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
        Self::write_cached_token_with_id_token(ctx, account, token, expiry, None)
    }

    pub fn write_cached_token_with_id_token(
        ctx: &RuntimeContext,
        account: &str,
        token: &str,
        expiry: DateTime<Utc>,
        id_token: Option<&str>,
    ) -> Result<()> {
        let db_key = Self::format_db_account_id(ctx, account);
        Self::write_cached_token_for_db_key(ctx, &db_key, token, expiry, id_token)
    }

    fn write_cached_token_for_db_key(
        ctx: &RuntimeContext,
        db_key: &str,
        token: &str,
        expiry: DateTime<Utc>,
        id_token: Option<&str>,
    ) -> Result<()> {
        let db_path = Self::access_tokens_db_path(ctx);
        let conn = Self::init_access_tokens_db(&db_path)?;
        let exp_str = expiry.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
        conn.execute(
            "INSERT INTO access_tokens (account_id, access_token, token_expiry, id_token) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(account_id) DO UPDATE SET access_token = excluded.access_token, token_expiry = excluded.token_expiry, id_token = excluded.id_token",
            params![db_key, token, exp_str, id_token],
        )
        .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        Ok(())
    }

    pub fn store_service_account_key(
        ctx: &RuntimeContext,
        key_file: &Path,
        account_override: Option<&str>,
    ) -> Result<ServiceAccountKey> {
        let raw = if key_file == Path::new("-") {
            use std::io::Read;
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| GcloudError::CommandError {
                    command: "gcloud.auth.activate-service-account".into(),
                    message: format!("Could not read json key from stdin: {e}"),
                })?;
            buf
        } else {
            fs::read_to_string(key_file).map_err(|e| {
                let detail = if e.kind() == std::io::ErrorKind::NotFound {
                    format!(
                        "[Errno 2] No such file or directory: '{}'",
                        key_file.display()
                    )
                } else {
                    e.to_string()
                };
                GcloudError::CommandError {
                    command: "gcloud.auth.activate-service-account".into(),
                    message: format!("Unable to read file [{}]: {detail}", key_file.display()),
                }
            })?
        };
        let key: ServiceAccountKey =
            serde_json::from_str(&raw).map_err(|e| GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: format!("Could not read json file {}: {e}", key_file.display()),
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
        if parse_rsa_private_key_pem(&key.private_key).is_err() {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message:
                    "The private key in the service account key file is not a valid PEM RSA key."
                        .into(),
            });
        }
        if let Some(acc) = account_override
            && acc != key.client_email
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: "Invalid value for [ACCOUNT_NAME]: The given account name does not match the account name in the key file.  This argument can be omitted when using .json keys.".into(),
            });
        }
        let account = account_override.unwrap_or(&key.client_email);
        if account.is_empty()
            || account.bytes().any(|b| b <= 0x20 || b == 0x7f)
            || account.contains(['\r', '\n'])
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: format!("Invalid service account email [{account}]."),
            });
        }
        // Validate active configuration writability BEFORE mutating credentials.db / access_tokens.db
        if ctx.config.active_config_name == "NONE" {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: "Properties in configuration [NONE] cannot be set.".into(),
            });
        }
        ctx.config.validate_active_config()?;
        if ctx.config.active_config_name != "default" && !ctx.config.active_config_file().exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.auth.activate-service-account".into(),
                message: format!(
                    "Cannot set property in configuration [{}], it does not exist.",
                    ctx.config.active_config_name
                ),
            });
        }
        let cred_universe = key
            .universe_domain
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        // Upstream `HandleUniverseDomainConflict`: a key file omitting `universe_domain` belongs to
        // `googleapis.com`, NEVER silently re-tagged to the active non-default `core/universe_domain`.
        let effective_universe = cred_universe
            .clone()
            .unwrap_or_else(|| "googleapis.com".to_string());
        let configured_universe = ctx.universe_domain();
        // Upstream `surface/auth/activate_service_account.py:131-135` + `store.py:1385-1395`:
        // `HandleUniverseDomainConflict` resolves the active universe to `effective_universe`
        // BEFORE validating the service account via token refresh, and NEVER persists
        // `credentials.db` or `core/account` if validation fails.
        let use_ssj =
            Self::should_use_self_signed_jwt_for_universe(ctx, &key, &effective_universe)?;
        let validated_token: Option<(String, DateTime<Utc>)> =
            if effective_universe == "googleapis.com" && !use_ssj {
                let http = HttpClient::from_context(ctx)?;
                let (tok, exp) = Self::exchange_service_account_with_scope_for_universe(
                    ctx,
                    &http,
                    &key,
                    &CLOUDSDK_SCOPES.join(" "),
                    &effective_universe,
                    false,
                )?;
                Some((tok, exp))
            } else {
                None
            };
        let db_path = Self::credentials_db_path(ctx);
        let db_key = Self::format_db_account_id_for_universe(account, &effective_universe);
        let conn = Self::init_credentials_db(&db_path)?;
        conn.execute(
            "INSERT OR REPLACE INTO credentials (account_id, value) VALUES (?1, ?2)",
            params![db_key, raw],
        )
        .map_err(|e| GcloudError::AuthError(e.to_string()))?;
        let tok_db = Self::access_tokens_db_path(ctx);
        if tok_db.exists()
            && let Ok(tconn) = Self::init_access_tokens_db(&tok_db)
        {
            let _ = tconn.execute(
                "DELETE FROM access_tokens WHERE account_id = ?1",
                params![db_key],
            );
        }
        if let Some((tok, exp)) = validated_token {
            let _ = Self::write_cached_token_for_db_key(ctx, &db_key, &tok, exp, None);
        }

        // Set active account (and update core/universe_domain only on conflict,
        // matching upstream `HandleUniverseDomainConflict`: if current == new: return).
        if configured_universe != effective_universe {
            ctx.config
                .set_property("core", "universe_domain", &effective_universe)?;
            if ctx.user_output_enabled() {
                eprintln!("Updated property [core/universe_domain].");
            }
        }
        ctx.config.set_property("core", "account", account)?;
        Ok(key)
    }

    pub fn list_accounts(ctx: &RuntimeContext) -> Result<Vec<AccountEntry>> {
        let db_path = Self::credentials_db_path(ctx);
        let active = ctx.account();
        let active_universe = ctx.universe_domain();
        let mut raw_entries: Vec<(String, Option<String>)> = Vec::new();
        if db_path.exists() {
            let conn = Self::open_readonly_db(&db_path)?;
            let mut stmt = match conn
                .prepare("SELECT account_id, value FROM credentials ORDER BY account_id ASC")
            {
                Ok(s) => s,
                Err(e) if e.to_string().contains("no such table") => {
                    return Self::list_accounts_finish(ctx, raw_entries, active, &active_universe);
                }
                Err(e) => return Err(GcloudError::AuthError(e.to_string())),
            };
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, read_sqlite_text_or_blob(row, 1)))
                })
                .map_err(|e| GcloudError::AuthError(e.to_string()))?;
            for (raw_id, val_opt) in rows.flatten() {
                let (acct_name, univ_opt) = match raw_id.split_once('#') {
                    Some((a, u)) if !u.is_empty() => (a.to_string(), Some(u.to_string())),
                    _ => {
                        let json_univ = val_opt.as_deref().and_then(|s| {
                            serde_json::from_str::<Value>(s).ok().and_then(|v| {
                                v.get("universe_domain")
                                    .and_then(|u| u.as_str())
                                    .filter(|u| !u.is_empty())
                                    .map(|u| u.to_string())
                            })
                        });
                        (raw_id, json_univ)
                    }
                };
                raw_entries.push((acct_name, univ_opt));
            }
        }
        Self::list_accounts_finish(ctx, raw_entries, active, &active_universe)
    }

    fn list_accounts_finish(
        ctx: &RuntimeContext,
        mut raw_entries: Vec<(String, Option<String>)>,
        active: Option<String>,
        active_universe: &str,
    ) -> Result<Vec<AccountEntry>> {
        // Also include GCE metadata service accounts when running on GCE (or mock GCE metadata)
        // and `core/check_gce_metadata` is enabled (strictly validated like upstream `GetBool`).
        if ctx
            .config
            .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?
            && let Some(sa_list) = gcloud_core::config::query_gce_metadata(
                &ctx.config.config_dir,
                "/computeMetadata/v1/instance/service-accounts/",
            )
        {
            let gce_univ = gcloud_core::config::query_gce_metadata(
                &ctx.config.config_dir,
                "/computeMetadata/v1/universe/universe-domain",
            )
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "googleapis.com".to_string());
            let mut gce_accts: Vec<String> = Vec::new();
            for line in sa_list.lines() {
                let name = line.trim().trim_end_matches('/');
                if name.is_empty()
                    || name == "default"
                    || name == gcloud_core::config::CLOUDTOP_COMMON_SERVICE_ACCOUNT
                {
                    continue;
                }
                if !gce_accts.iter().any(|a| a == name) {
                    gce_accts.push(name.to_string());
                }
            }
            if let Some(def_email) = gcloud_core::config::query_gce_metadata(
                &ctx.config.config_dir,
                "/computeMetadata/v1/instance/service-accounts/default/email",
            )
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != gcloud_core::config::CLOUDTOP_COMMON_SERVICE_ACCOUNT)
                && !gce_accts.iter().any(|a| a == &def_email)
            {
                gce_accts.push(def_email);
            }
            let gce_univ_opt = if gce_univ == "googleapis.com" {
                None
            } else {
                Some(gce_univ.clone())
            };
            for ga in gce_accts {
                if !raw_entries
                    .iter()
                    .any(|(a, u)| a == &ga && u.as_deref().unwrap_or("googleapis.com") == gce_univ)
                {
                    raw_entries.push((ga, gce_univ_opt.clone()));
                }
            }
        }
        // Upstream `core/credentials/store.py:374-386` (`AvailableAccounts`): return sorted list.
        raw_entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let has_non_default_universe = raw_entries.iter().any(|(_, u)| {
            u.as_deref()
                .is_some_and(|ud| !ud.is_empty() && ud != "googleapis.com")
        });
        let mut accounts = Vec::with_capacity(raw_entries.len());
        for (acct_name, univ_opt) in raw_entries {
            let normalized_univ = if has_non_default_universe {
                Some(univ_opt.unwrap_or_else(|| "googleapis.com".to_string()))
            } else {
                None
            };
            let entry_univ = normalized_univ.as_deref().unwrap_or("googleapis.com");
            let status =
                if active.as_deref() == Some(acct_name.as_str()) && entry_univ == active_universe {
                    "ACTIVE".to_string()
                } else {
                    String::new()
                };
            accounts.push(AccountEntry {
                account: acct_name,
                status,
                universe_domain: normalized_univ,
            });
        }
        Ok(accounts)
    }

    pub fn describe_account_credentials(
        ctx: &RuntimeContext,
        account: &str,
    ) -> Result<serde_json::Value> {
        let missing_acct_msg = || {
            format!(
                "Your current active account [{account}] does not have any valid credentials\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n\nFor service account, please activate it first:\n\n  $ gcloud auth activate-service-account ACCOUNT"
            )
        };
        let db_path = Self::credentials_db_path(ctx);
        let try_gce_describe = || -> Result<Option<serde_json::Value>> {
            if ctx
                .config
                .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?
                && Self::is_gce_metadata_account(ctx, account)
            {
                Self::check_gce_universe_domain(ctx)?;
                let mut map = serde_json::Map::new();
                map.insert("_id_token".into(), Value::Null);
                map.insert("_service_account_email".into(), serde_json::json!(account));
                map.insert("service_account_email".into(), serde_json::json!(account));
                map.insert("token".into(), Value::Null);
                map.insert("expiry".into(), Value::Null);
                if let Ok((tok, exp)) = Self::fetch_metadata_access_token_for(account) {
                    map.insert("token".into(), serde_json::json!(tok));
                    map.insert(
                        "expiry".into(),
                        serde_json::json!(exp.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
                    );
                }
                return Ok(Some(Value::Object(map)));
            }
            Ok(None)
        };
        if !db_path.exists() {
            if let Some(gce_val) = try_gce_describe()? {
                return Ok(gce_val);
            }
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: missing_acct_msg(),
            });
        }
        let conn = Self::open_readonly_db(&db_path)?;
        let universe = ctx.universe_domain();
        // Upstream `SqliteCredentialStore.Load`: NEVER fall back to bare `googleapis.com` row when
        // active `core/universe_domain` is non-default — fail closed with universe mismatch error!
        let db_key = Self::format_db_account_id_for_universe(account, &universe);
        let res: std::result::Result<Option<String>, _> = conn.query_row(
            "SELECT value FROM credentials WHERE account_id = ?1",
            rusqlite::params![db_key],
            |row| Ok(read_sqlite_text_or_blob(row, 0)),
        );
        if let Ok(Some(raw)) = res {
            let parsed: serde_json::Value =
                serde_json::from_str(&raw).map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Failed to parse stored credentials for [{account}]: {e}"),
                })?;
            return Ok(parsed);
        }
        if let Some(gce_val) = try_gce_describe()? {
            return Ok(gce_val);
        }
        // Check if account exists under other universe domain(s) for accurate upstream diagnostics
        let mut other_universes = Vec::new();
        if let Ok(mut stmt) = conn.prepare("SELECT account_id FROM credentials")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for id in rows.flatten() {
                match id.split_once('#') {
                    Some((a, u)) if a == account && !u.is_empty() && u != universe => {
                        other_universes.push(u.to_string());
                    }
                    None if id == account && universe != "googleapis.com" => {
                        other_universes.push("googleapis.com".to_string());
                    }
                    _ => {}
                }
            }
        }
        if !other_universes.is_empty() {
            other_universes.sort();
            let list_str = other_universes.join(", ");
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "The account [{account}] is available in the following universe domain(s): [{list_str}], but it is not available in [{universe}] which is specified by the [core/universe_domain] property. Update your active account to an account from {universe} or update the [core/universe_domain] property to one of [{list_str}]."
                ),
            });
        }
        Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: missing_acct_msg(),
        })
    }

    pub fn revoke_accounts(
        ctx: &RuntimeContext,
        target_accounts: &[String],
        revoke_all: bool,
    ) -> Result<Vec<String>> {
        let active = ctx.account();
        // Upstream `surface/auth/revoke.py:92-123` + `core/credentials/store.py:1462-1463`:
        // GCE metadata accounts CANNOT be revoked (neither explicitly nor via `--all`), even
        // when `credentials.db` does not exist.
        let gce_accounts = if ctx
            .config
            .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?
        {
            Self::gce_metadata_accounts(ctx)
        } else {
            Vec::new()
        };
        if !gce_accounts.is_empty() {
            let hits_gce = if revoke_all {
                true
            } else if target_accounts.is_empty() {
                active
                    .as_deref()
                    .is_some_and(|a| gce_accounts.iter().any(|g| g == a))
            } else {
                target_accounts
                    .iter()
                    .any(|t| gce_accounts.iter().any(|g| g == t))
            };
            if hits_gce {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Cannot revoke GCE-provided credentials.".into(),
                });
            }
        }
        let db_path = Self::credentials_db_path(ctx);
        if !db_path.exists() {
            return Ok(Vec::new());
        }
        let conn = Self::init_credentials_db(&db_path)?;
        let persisted_account = if ctx.config.active_config_name != "NONE"
            && ctx.config.validate_active_config().is_ok()
        {
            gcloud_core::ConfigStore::read_ini(&ctx.config.active_config_file())
                .get("core")
                .and_then(|sec| sec.get("account"))
                .cloned()
        } else {
            None
        };
        let active_universe = ctx.universe_domain();
        let to_remove: Vec<String> = if revoke_all {
            let all_entries = Self::list_accounts(ctx)?;
            for entry in &all_entries {
                let entry_univ = entry.universe_domain.as_deref().unwrap_or("googleapis.com");
                if entry_univ != active_universe {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "Cannot revoke credentials for [{}] because they belong to universe domain [{}], not the active universe domain [{}].",
                            entry.account, entry_univ, active_universe
                        ),
                    });
                }
            }
            all_entries.into_iter().map(|a| a.account).collect()
        } else if target_accounts.is_empty() {
            active.iter().cloned().collect()
        } else {
            target_accounts.to_vec()
        };

        let mut removed = Vec::new();
        let mut removed_db_keys = Vec::new();
        let mut tokens_to_revoke: Vec<String> = Vec::new();
        for acc in &to_remove {
            let db_key = Self::format_db_account_id(ctx, acc);
            if let Ok(Some(cred_json)) = Self::read_stored_credential(ctx, acc)
                && let Ok(val) = serde_json::from_str::<Value>(&cred_json)
                && let Some(rt) = val.get("refresh_token").and_then(|v| v.as_str())
                && !rt.is_empty()
            {
                tokens_to_revoke.push(rt.to_string());
            }
            let n = conn
                .execute(
                    "DELETE FROM credentials WHERE account_id = ?1",
                    params![db_key],
                )
                .unwrap_or(0);
            if n > 0 {
                removed.push(acc.clone());
                removed_db_keys.push(db_key);
                if persisted_account.as_deref() == Some(acc.as_str()) {
                    let _ = ctx.config.unset_property("core", "account");
                }
            }
        }
        // Purge cached access/id tokens locally immediately before any best-effort network revocation
        // so interrupting or timing out during network I/O never leaves live tokens behind.
        let tok_db = Self::access_tokens_db_path(ctx);
        if tok_db.exists()
            && let Ok(tconn) = Self::init_access_tokens_db(&tok_db)
        {
            for db_key in &removed_db_keys {
                let _ = tconn.execute(
                    "DELETE FROM access_tokens WHERE account_id = ?1",
                    params![db_key],
                );
            }
        }
        // Best-effort server-side OAuth2 revocation for revoked user refresh tokens (bounded 5s timeout)
        if !tokens_to_revoke.is_empty()
            && let Ok(universe) = ctx.validated_universe_domain()
            && let Ok(http) = HttpClient::from_context(ctx)
        {
            let http = http.with_timeout(std::time::Duration::from_secs(5));
            let revoke_url = format!("https://oauth2.{universe}/revoke");
            if validate_token_endpoint_url(&revoke_url).is_ok() {
                for rt in tokens_to_revoke {
                    let form = gcloud_http::build_query_string(&[("token", &rt)]);
                    let mut hdrs = IndexMap::new();
                    hdrs.insert("user-agent".into(), ctx.build_user_agent());
                    hdrs.insert(
                        "content-type".into(),
                        "application/x-www-form-urlencoded".into(),
                    );
                    hdrs.insert("content-length".into(), form.len().to_string());
                    let _ = http.execute_no_redirects(&HttpRequest {
                        method: "POST".into(),
                        url: revoke_url.clone(),
                        headers: hdrs,
                        body: form.into_bytes(),
                    });
                }
            }
        }
        Ok(removed)
    }

    pub fn exchange_credential_json(
        ctx: &RuntimeContext,
        http: &HttpClient,
        raw_json: &str,
    ) -> Result<(String, DateTime<Utc>)> {
        let (tok, exp, _) = Self::exchange_credential_json_full(ctx, http, raw_json)?;
        Ok((tok, exp))
    }

    fn exchange_credential_json_full(
        ctx: &RuntimeContext,
        http: &HttpClient,
        raw_json: &str,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        Self::exchange_credential_json_with_options(
            ctx, http, raw_json, None, None, false, false, false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn exchange_credential_json_with_options(
        ctx: &RuntimeContext,
        http: &HttpClient,
        raw_json: &str,
        scopes: Option<&[String]>,
        lifetime_secs: Option<u64>,
        is_adc: bool,
        is_credential_file_override: bool,
        append_adc_openid_scopes: bool,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        let val: Value = serde_json::from_str(raw_json)
            .map_err(|e| GcloudError::AuthError(format!("Malformed credentials JSON: {e}")))?;
        let cred_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match cred_type {
            "service_account" => {
                if lifetime_secs.is_some() {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message:
                            "Invalid value for [--lifetime]: Lifetime flag is for service account impersonation only. It must be used together with either --impersonate-service-account flag or auth/impersonate_service_account property, or the application default credential json file must have `impersonated_service_account` type."
                                .into(),
                    });
                }
                let sa: ServiceAccountKey = serde_json::from_value(val).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid service account JSON: {e}"))
                })?;
                let scope_str = match scopes.filter(|s| !s.is_empty()) {
                    Some(s) => {
                        let mut list: Vec<String> = s.to_vec();
                        // Upstream `surface/auth/application_default/print_access_token.py:169,187-192`
                        // appends `openid` and `userinfo.email` when `--scopes` is specified for ADC SA.
                        if append_adc_openid_scopes {
                            for extra in
                                ["openid", "https://www.googleapis.com/auth/userinfo.email"]
                            {
                                if !list.iter().any(|x| x == extra) {
                                    list.push(extra.to_string());
                                }
                            }
                        }
                        list.join(" ")
                    }
                    None if is_adc => "https://www.googleapis.com/auth/cloud-platform".into(),
                    None => CLOUDSDK_SCOPES.join(" "),
                };
                let active_univ = ctx.universe_domain();
                let (tok, exp) = Self::exchange_service_account_with_scope_for_universe(
                    ctx,
                    http,
                    &sa,
                    &scope_str,
                    &active_univ,
                    is_credential_file_override || is_adc,
                )?;
                Ok((tok, exp, None))
            }
            "impersonated_service_account" => {
                let src = val.get("source_credentials").ok_or_else(|| {
                    GcloudError::AuthError(
                        "impersonated_service_account missing source_credentials".into(),
                    )
                })?;
                let imp_url = val
                    .get("service_account_impersonation_url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        GcloudError::AuthError(
                            "impersonated_service_account missing service_account_impersonation_url"
                                .into(),
                        )
                    })?;
                validate_token_endpoint_url(imp_url)?;
                let src_raw = serde_json::to_string(src).unwrap_or_default();
                let src_is_au = matches!(
                    src.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                    "authorized_user" | ""
                );
                let iam_scope = vec!["https://www.googleapis.com/auth/iam".to_string()];
                let (src_tok, _, _) = Self::exchange_credential_json_with_options(
                    ctx,
                    http,
                    &src_raw,
                    if src_is_au { None } else { Some(&iam_scope) },
                    None,
                    true,
                    false,
                    false,
                )?;
                let mut body_obj = serde_json::Map::new();
                let adc_file_scopes: Option<Vec<String>> = val
                    .get("scopes")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| !v.is_empty());
                let effective_scopes: Vec<String> = scopes
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_vec())
                    .or(adc_file_scopes)
                    .unwrap_or_else(|| {
                        if is_adc {
                            vec!["https://www.googleapis.com/auth/cloud-platform".into()]
                        } else {
                            CLOUDSDK_SCOPES.iter().map(|s| (*s).to_string()).collect()
                        }
                    });
                body_obj.insert("scope".into(), serde_json::json!(effective_scopes));
                let eff_lifetime = lifetime_secs.unwrap_or(3600);
                body_obj.insert(
                    "lifetime".into(),
                    serde_json::json!(format!("{eff_lifetime}s")),
                );
                if let Some(dels) = val.get("delegates") {
                    body_obj.insert("delegates".into(), dels.clone());
                } else {
                    body_obj.insert("delegates".into(), Value::Null);
                }
                let body = Value::Object(body_obj);
                let resp = http.api_request_no_redirects_no_quota(
                    ctx,
                    "POST",
                    imp_url,
                    Some(&src_tok),
                    Some(&body),
                    None,
                )?;
                if !resp.is_success() {
                    return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
                }
                let j = resp.json()?;
                let tok = j
                    .get("accessToken")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        GcloudError::AuthError("Impersonation response missing accessToken".into())
                    })?
                    .to_string();
                let exp = j
                    .get("expireTime")
                    .and_then(|v| v.as_str())
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|| Utc::now() + Duration::seconds(3600));
                Ok((tok, exp, None))
            }
            "external_account" => Self::exchange_external_account(
                ctx,
                http,
                &val,
                scopes,
                lifetime_secs,
                is_adc,
                is_credential_file_override,
                append_adc_openid_scopes,
            ),
            "external_account_authorized_user" => {
                if lifetime_secs.is_some() {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message:
                            "Invalid value for [--lifetime]: Lifetime flag is for service account impersonation only. It must be used together with either --impersonate-service-account flag or auth/impersonate_service_account property, or the application default credential json file must have `impersonated_service_account` type."
                                .into(),
                    });
                }
                Self::exchange_external_account_authorized_user(
                    ctx,
                    http,
                    &val,
                    is_adc,
                    is_credential_file_override,
                )
            }
            "authorized_user" | "" => {
                if lifetime_secs.is_some() {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message:
                            "Invalid value for [--lifetime]: Lifetime flag is for service account impersonation only. It must be used together with either --impersonate-service-account flag or auth/impersonate_service_account property, or the application default credential json file must have `impersonated_service_account` type."
                                .into(),
                    });
                }
                let au: AuthorizedUserCreds = serde_json::from_value(val).map_err(|e| {
                    GcloudError::AuthError(format!("Invalid authorized_user JSON: {e}"))
                })?;
                Self::exchange_refresh_token_with_scopes_opts(
                    ctx,
                    http,
                    &au,
                    scopes,
                    is_credential_file_override || is_adc,
                )
            }
            other => Err(GcloudError::AuthError(format!(
                "Unsupported credential type: {other}"
            ))),
        }
    }

    fn extract_subject_token_from_raw(raw: &str, format_obj: Option<&Value>) -> Result<String> {
        // Upstream `google/auth/identity_pool.py:472-479`: `format.type` is case-sensitive
        // (`"text"` or `"json"`), and empty string `""` falls back to `"text"` (`or "text"`).
        let fmt_type = format_obj
            .and_then(|f| f.get("type"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("text");
        if fmt_type == "json" {
            let field = format_obj
                .and_then(|f| f.get("subject_token_field_name"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    GcloudError::AuthError(
                        "external_account json format missing subject_token_field_name".into(),
                    )
                })?;
            let parsed: Value = serde_json::from_str(raw).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to parse external_account subject token JSON: {e}"
                ))
            })?;
            let tok = parsed
                .get(field)
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    GcloudError::AuthError(format!(
                        "external_account subject token JSON missing field [{field}]"
                    ))
                })?
                .to_string();
            if tok.is_empty() {
                return Err(GcloudError::AuthError(format!(
                    "external_account subject token field [{field}] is empty"
                )));
            }
            Ok(tok)
        } else if fmt_type == "text" {
            // Upstream `identity_pool.py:_parse_token_data` returns text subject token content
            // verbatim without stripping trailing newlines.
            if raw.is_empty() {
                return Err(GcloudError::AuthError(
                    "external_account subject token is empty".into(),
                ));
            }
            Ok(raw.to_string())
        } else {
            Err(GcloudError::AuthError(format!(
                "Invalid credential_source format type [{fmt_type}]; expected 'text' or 'json'."
            )))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn exchange_external_account(
        ctx: &RuntimeContext,
        http: &HttpClient,
        val: &Value,
        scopes: Option<&[String]>,
        lifetime_secs: Option<u64>,
        is_adc: bool,
        is_credential_file_override: bool,
        append_adc_openid_scopes: bool,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        let audience = val
            .get("audience")
            .and_then(|v| v.as_str())
            .ok_or_else(|| GcloudError::AuthError("external_account missing audience".into()))?;
        let subject_token_type = val
            .get("subject_token_type")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                GcloudError::AuthError("external_account missing subject_token_type".into())
            })?;
        // Upstream `external_account.py:128, 729-747`: `token_url` is required (never fabricated
        // from `core/universe_domain`, which would leak default-universe subject tokens to a
        // non-default universe STS endpoint).
        let token_url = val
            .get("token_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| GcloudError::AuthError("external_account missing token_url".into()))?;
        validate_token_endpoint_url(token_url)?;

        let cred_src = val.get("credential_source").ok_or_else(|| {
            GcloudError::AuthError("external_account missing credential_source".into())
        })?;
        let format_obj = cred_src.get("format");

        // Upstream `identity_pool.py` / `aws.py` / `pluggable.py`:
        // `file`, `url`, and `certificate` are mutually exclusive in `identity_pool`, and
        // `executable` is mutually exclusive with everything; however AWS (`environment_id: "aws1"`)
        // legitimately specifies BOTH `environment_id` and `url` (IMDS metadata URL).
        let has_file = cred_src.get("file").is_some_and(|v| !v.is_null());
        let has_url = cred_src.get("url").is_some_and(|v| !v.is_null());
        let has_env = cred_src.get("environment_id").is_some_and(|v| !v.is_null());
        let has_exec = cred_src.get("executable").is_some_and(|v| !v.is_null());
        let has_cert = cred_src.get("certificate").is_some_and(|v| !v.is_null());
        let ambiguous = (has_file && (has_url || has_env || has_exec || has_cert))
            || (has_exec && (has_file || has_url || has_env || has_cert))
            || (has_cert && (has_file || has_url || has_env || has_exec));
        if ambiguous {
            return Err(GcloudError::AuthError(
                "Ambiguous credential_source: mutually exclusive credential_source fields were specified.".into(),
            ));
        }

        let subject_token = if let Some(file_path) = cred_src.get("file").and_then(|v| v.as_str()) {
            let raw = fs::read_to_string(file_path).map_err(|e| {
                GcloudError::AuthError(format!(
                    "Failed to read external_account credential_source file [{file_path}]: {e}"
                ))
            })?;
            Self::extract_subject_token_from_raw(&raw, format_obj)?
        } else if let Some(env_id) = cred_src.get("environment_id").and_then(|v| v.as_str()) {
            let Some(ver) = env_id.strip_prefix("aws") else {
                return Err(GcloudError::AuthError(format!(
                    "Failed to load external account credentials: unsupported environment_id '{env_id}'."
                )));
            };
            if ver != "1" {
                return Err(GcloudError::AuthError(format!(
                    "aws version '{ver}' is not supported in the current build."
                )));
            }
            Self::retrieve_aws_subject_token(ctx, http, cred_src, audience)?
        } else if let Some(url) = cred_src.get("url").and_then(|v| v.as_str()) {
            let mut hdrs = IndexMap::new();
            hdrs.insert("user-agent".into(), ctx.build_user_agent());
            if let Some(hmap) = cred_src.get("headers").and_then(|v| v.as_object()) {
                for (k, v) in hmap {
                    if let Some(vs) = v.as_str() {
                        hdrs.insert(k.to_ascii_lowercase(), vs.to_string());
                    }
                }
            }
            let resp = http.execute(&HttpRequest {
                method: "GET".into(),
                url: url.to_string(),
                headers: hdrs,
                body: Vec::new(),
            })?;
            if !resp.is_success() {
                return Err(GcloudError::AuthError(format!(
                    "Failed to retrieve external_account subject token from [{url}]: HTTP {}",
                    resp.status
                )));
            }
            Self::extract_subject_token_from_raw(&resp.text(), format_obj)?
        } else if let Some(exec_obj) = cred_src.get("executable").and_then(|v| v.as_object()) {
            // Upstream `google/auth/pluggable.py:_validate_running_mode`: NEVER execute untrusted
            // external_account executables unless explicitly opted in.
            if std::env::var("GOOGLE_EXTERNAL_ACCOUNT_ALLOW_EXECUTABLES").as_deref() != Ok("1") {
                return Err(GcloudError::AuthError(
                    "Executables need to be explicitly allowed (set GOOGLE_EXTERNAL_ACCOUNT_ALLOW_EXECUTABLES to '1') to run.".into(),
                ));
            }
            let cmd_str = exec_obj
                .get("command")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    GcloudError::AuthError(
                        "external_account credential_source.executable missing command".into(),
                    )
                })?;
            let timeout_ms = match exec_obj.get("timeout_millis") {
                None | Some(Value::Null) => 30_000,
                Some(v) => {
                    let ms = v.as_i64().ok_or_else(|| {
                        GcloudError::AuthError(
                            "executable timeout_millis must be an integer".into(),
                        )
                    })?;
                    if ms == 0 {
                        30_000
                    } else if !(5_000..=120_000).contains(&ms) {
                        return Err(GcloudError::AuthError(
                            "executable timeout_millis must be between 5000 and 120000 ms.".into(),
                        ));
                    } else {
                        ms as u64
                    }
                }
            };
            if let Some(v) = exec_obj.get("interactive_timeout_millis")
                && !v.is_null()
            {
                let ms = v.as_i64().ok_or_else(|| {
                    GcloudError::AuthError(
                        "Interactive timeout must be between 30 seconds and 30 minutes.".into(),
                    )
                })?;
                if ms != 0 && !(30_000..=1_800_000).contains(&ms) {
                    return Err(GcloudError::AuthError(
                        "Interactive timeout must be between 30 seconds and 30 minutes.".into(),
                    ));
                }
            }
            let output_file = exec_obj
                .get("output_file")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());

            enum ExecParseErr {
                RefreshMiss(String),
                Fatal(String),
            }
            let parse_exec_response = |out_json: &Value,
                                       require_exp: bool|
             -> std::result::Result<String, ExecParseErr> {
                let ver = out_json
                    .get("version")
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| {
                        ExecParseErr::Fatal(
                            "The executable response is missing the version field.".into(),
                        )
                    })?;
                if ver > 1 {
                    return Err(ExecParseErr::RefreshMiss(format!(
                        "Executable returned unsupported version {ver}."
                    )));
                }
                let success = out_json
                    .get("success")
                    .and_then(|v| v.as_bool())
                    .ok_or_else(|| {
                        ExecParseErr::Fatal(
                            "The executable response is missing the success field.".into(),
                        )
                    })?;
                if !success {
                    let Some(code) = out_json.get("code") else {
                        return Err(ExecParseErr::Fatal(
                            "Error code and message fields are required in the response.".into(),
                        ));
                    };
                    let Some(msg) = out_json.get("message").and_then(|v| v.as_str()) else {
                        return Err(ExecParseErr::Fatal(
                            "Error code and message fields are required in the response.".into(),
                        ));
                    };
                    return Err(ExecParseErr::RefreshMiss(format!(
                        "Executable returned unsuccessful response: code: {code}, message: {msg}."
                    )));
                }
                let exp_opt: Option<f64> = match out_json.get("expiration_time") {
                    Some(exp_val) if !exp_val.is_null() => {
                        let Some(exp) = exp_val.as_f64() else {
                            return Err(ExecParseErr::Fatal(
                                "The expiration_time field in the executable response must be a numeric timestamp.".into(),
                            ));
                        };
                        Some(exp)
                    }
                    _ => None,
                };
                if let Some(exp) = exp_opt
                    && exp <= (Utc::now().timestamp_millis() as f64 / 1000.0)
                {
                    return Err(ExecParseErr::RefreshMiss(
                        "The token returned by the executable is expired.".into(),
                    ));
                }
                let resp_tt = out_json
                    .get("token_type")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ExecParseErr::Fatal(
                            "The executable response is missing the token_type field.".into(),
                        )
                    })?;
                let tok = match resp_tt {
                    "urn:ietf:params:oauth:token-type:jwt"
                    | "urn:ietf:params:oauth:token-type:id_token" => out_json
                        .get("id_token")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| {
                            ExecParseErr::Fatal(
                                "external_account executable output missing id_token".into(),
                            )
                        })?
                        .to_string(),
                    "urn:ietf:params:oauth:token-type:saml2" => out_json
                        .get("saml_response")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| {
                            ExecParseErr::Fatal(
                                "external_account executable output missing saml_response".into(),
                            )
                        })?
                        .to_string(),
                    _ => {
                        return Err(ExecParseErr::RefreshMiss(
                            "Executable returned unsupported token type.".into(),
                        ));
                    }
                };
                if require_exp && exp_opt.is_none() {
                    return Err(ExecParseErr::RefreshMiss(
                        "external_account executable output_file response missing expiration_time"
                            .into(),
                    ));
                }
                Ok(tok)
            };

            // Upstream `pluggable.py:179-201`: if `output_file` exists and is non-empty,
            // fall through to re-run the executable on corrupt JSON (`JSONDecodeError`) or
            // `RefreshError` (expired, missing `expiration_time`, `success: false` with code+message,
            // unsupported version/token_type), while failing closed on `MalformedError` (missing
            // `version`/`success`/`token_type`, or `success: false` missing `code`/`message`).
            let cached_from_output_file = if let Some(of) = output_file
                && let Ok(raw_of) = fs::read_to_string(of)
                && !raw_of.trim().is_empty()
            {
                match serde_json::from_str::<Value>(&raw_of) {
                    Err(_) => None,
                    Ok(v) => match parse_exec_response(&v, true) {
                        Ok(tok) => Some(tok),
                        Err(ExecParseErr::RefreshMiss(_)) => None,
                        Err(ExecParseErr::Fatal(msg)) => return Err(GcloudError::AuthError(msg)),
                    },
                }
            } else {
                None
            };

            if let Some(cached) = cached_from_output_file {
                cached
            } else {
                let argv = shlex_split(cmd_str).ok_or_else(|| {
                    GcloudError::AuthError(format!(
                        "Failed to parse external_account executable command [{cmd_str}]"
                    ))
                })?;
                if argv.is_empty() {
                    return Err(GcloudError::AuthError(
                        "external_account executable command is empty".into(),
                    ));
                }
                let imp_email = val
                    .get("service_account_impersonation_url")
                    .and_then(|v| v.as_str())
                    .and_then(|imp| imp.split("/serviceAccounts/").nth(1))
                    .and_then(|sa_part| sa_part.split(':').next())
                    .filter(|email| !email.is_empty())
                    .map(ToString::to_string);
                let mut cmd = std::process::Command::new(&argv[0]);
                cmd.args(&argv[1..])
                    .env("GOOGLE_EXTERNAL_ACCOUNT_AUDIENCE", audience)
                    .env("GOOGLE_EXTERNAL_ACCOUNT_TOKEN_TYPE", subject_token_type)
                    .env("GOOGLE_EXTERNAL_ACCOUNT_INTERACTIVE", "0")
                    .env("GOOGLE_EXTERNAL_ACCOUNT_REVOKE", "0")
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                if let Some(ref email) = imp_email {
                    cmd.env("GOOGLE_EXTERNAL_ACCOUNT_IMPERSONATED_EMAIL", email);
                    cmd.env("GOOGLE_EXTERNAL_ACCOUNT_ID", email);
                } else {
                    // Upstream `pluggable.py:296, 336`: never leak ambient `core/account` to third-party helpers.
                    cmd.env("GOOGLE_EXTERNAL_ACCOUNT_ID", "");
                }
                if let Some(of) = output_file {
                    cmd.env("GOOGLE_EXTERNAL_ACCOUNT_OUTPUT_FILE", of);
                }
                let mut child = cmd.spawn().map_err(|e| {
                    GcloudError::AuthError(format!(
                        "Failed to run external_account executable [{cmd_str}]: {e}"
                    ))
                })?;
                // Drain stdout and stderr concurrently on reader threads so >64 KiB output
                // can never deadlock the child pipe while polling with `timeout_ms`.
                let stdout_handle = child.stdout.take().map(|mut out| {
                    std::thread::spawn(move || {
                        use std::io::Read;
                        let mut buf = Vec::new();
                        let _ = out.read_to_end(&mut buf);
                        buf
                    })
                });
                let stderr_handle = child.stderr.take().map(|mut err| {
                    std::thread::spawn(move || {
                        use std::io::Read;
                        let mut buf = Vec::new();
                        let _ = err.read_to_end(&mut buf);
                        buf
                    })
                });
                let deadline =
                    std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
                let status = loop {
                    match child.try_wait() {
                        Ok(Some(st)) => break st,
                        Ok(None) => {
                            if std::time::Instant::now() >= deadline {
                                let _ = child.kill();
                                let _ = child.wait();
                                if let Some(h) = stdout_handle {
                                    let _ = h.join();
                                }
                                if let Some(h) = stderr_handle {
                                    let _ = h.join();
                                }
                                return Err(GcloudError::AuthError(format!(
                                    "external_account executable timed out after {timeout_ms}ms"
                                )));
                            }
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(e) => {
                            return Err(GcloudError::AuthError(format!(
                                "Failed waiting for external_account executable: {e}"
                            )));
                        }
                    }
                };
                let stdout_bytes = stdout_handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                let stderr_bytes = stderr_handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                // Match `pluggable.py:214-215`: in non-interactive mode, stderr is merged into
                // stdout (`stderr=subprocess.STDOUT`), so any diagnostic stderr text is part of
                // the captured output stream.
                let mut combined_out = stdout_bytes;
                if !stderr_bytes.is_empty() {
                    combined_out.extend_from_slice(&stderr_bytes);
                }
                if !status.success() {
                    let err_msg = String::from_utf8_lossy(&combined_out);
                    return Err(GcloudError::AuthError(format!(
                        "external_account executable failed with status {status}: {err_msg}"
                    )));
                }
                // Match `pluggable.py:233-239`: parse stdout+stderr if non-empty; otherwise fall
                // back to reading `output_file` written by the executable. Fresh runs do NOT
                // require `expiration_time`.
                let out_json: Value = if !combined_out.iter().all(|b| b.is_ascii_whitespace()) {
                    serde_json::from_slice(&combined_out).map_err(|e| {
                        GcloudError::AuthError(format!(
                            "Failed to parse external_account executable JSON output: {e}"
                        ))
                    })?
                } else if let Some(of) = output_file {
                    let file_raw = fs::read_to_string(of).map_err(|e| {
                        GcloudError::AuthError(format!(
                            "Failed to read external_account executable output_file [{of}]: {e}"
                        ))
                    })?;
                    serde_json::from_str(&file_raw).map_err(|e| {
                        GcloudError::AuthError(format!(
                            "Failed to parse external_account executable output_file JSON: {e}"
                        ))
                    })?
                } else {
                    return Err(GcloudError::AuthError(
                        "Failed to parse external_account executable JSON output: empty output"
                            .into(),
                    ));
                };
                parse_exec_response(&out_json, false).map_err(|e| match e {
                    ExecParseErr::RefreshMiss(m) | ExecParseErr::Fatal(m) => {
                        GcloudError::AuthError(m)
                    }
                })?
            }
        } else {
            return Err(GcloudError::AuthError(
                "external_account credential_source must specify file, url, executable, or aws1"
                    .into(),
            ));
        };

        let imp_url = val
            .get("service_account_impersonation_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        if imp_url.is_none() && lifetime_secs.is_some() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "The --lifetime flag is only supported for impersonated credentials."
                    .into(),
            });
        }

        // Upstream `external_account.py:632-660` + `impersonated_credentials.py:254-257`:
        // when impersonating a service account, the STS exchange requests `iam` scope.
        let sts_scope = if imp_url.is_some() {
            "https://www.googleapis.com/auth/iam".to_string()
        } else if let Some(sc) = scopes.filter(|s| !s.is_empty()) {
            let mut list: Vec<String> = sc.to_vec();
            if append_adc_openid_scopes {
                for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                    if !list.iter().any(|x| x == extra) {
                        list.push(extra.to_string());
                    }
                }
            }
            list.join(" ")
        } else if is_adc {
            "https://www.googleapis.com/auth/cloud-platform".to_string()
        } else {
            CLOUDSDK_SCOPES.join(" ")
        };

        // RFC 8693 STS token exchange (`google/oauth2/sts.py:144-164`):
        // application/x-www-form-urlencoded with snake_case parameters.
        let mut form_pairs: Vec<(&str, String)> = vec![
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange".to_string(),
            ),
            ("audience", audience.to_string()),
            ("scope", sts_scope),
            (
                "requested_token_type",
                "urn:ietf:params:oauth:token-type:access_token".to_string(),
            ),
            ("subject_token", subject_token),
            ("subject_token_type", subject_token_type.to_string()),
        ];
        let wf_user_project = val
            .get("workforce_pool_user_project")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        if wf_user_project.is_some() && !audience.contains("/workforcePools/") {
            return Err(GcloudError::AuthError(
                "InvalidValue: workforce_pool_user_project should not be set for non-workforce pool credentials."
                    .into(),
            ));
        }
        let has_impersonation_url = val
            .get("service_account_impersonation_url")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty());
        let file_client_id = val
            .get("client_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let file_client_secret = val
            .get("client_secret")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        // Upstream `store.py:864-880`: `auth/credential_file_override` unconditionally overrides
        // `client_id`/`client_secret` with gcloud's OAuth client on non-impersonated external accounts.
        let (client_id, client_secret) = if is_credential_file_override && !has_impersonation_url {
            (Some(CLOUDSDK_CLIENT_ID), CLOUDSDK_CLIENT_NOTSOSECRET)
        } else {
            match file_client_id {
                Some(cid) => (Some(cid), file_client_secret),
                None => (None, ""),
            }
        };
        // Match `external_account.py:505` + `sts.py:158`: any `client_id` (even public client
        // without `client_secret`) sends `Authorization: Basic base64(cid:csec)` and omits `options`.
        let has_client_auth = client_id.is_some();
        if !has_client_auth && let Some(wf) = wf_user_project {
            const QUOTE_SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
                .remove(b'-')
                .remove(b'.')
                .remove(b'_')
                .remove(b'~')
                .remove(b'/');
            let py_json = format!(
                "{{\"userProject\": {}}}",
                serde_json::to_string(wf).unwrap_or_else(|_| format!("\"{wf}\""))
            );
            let pre_quoted = percent_encoding::utf8_percent_encode(&py_json, QUOTE_SET).to_string();
            form_pairs.push(("options", pre_quoted));
        }
        let form_refs: Vec<(&str, &str)> =
            form_pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let form_body = gcloud_http::build_query_string(&form_refs);
        let mut sts_hdrs = IndexMap::new();
        sts_hdrs.insert("user-agent".into(), ctx.build_user_agent());
        sts_hdrs.insert("accept".into(), "application/json".into());
        if let Some(cid) = client_id {
            let b64 =
                base64::engine::general_purpose::STANDARD.encode(format!("{cid}:{client_secret}"));
            sts_hdrs.insert("authorization".into(), format!("Basic {b64}"));
        }
        sts_hdrs.insert(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        );
        sts_hdrs.insert("content-length".into(), form_body.len().to_string());
        let sts_resp = http.execute_no_redirects(&HttpRequest {
            method: "POST".into(),
            url: token_url.to_string(),
            headers: sts_hdrs,
            body: form_body.into_bytes(),
        })?;
        if !sts_resp.is_success() {
            return Err(GcloudError::AuthError(format!(
                "STS token exchange failed (HTTP {}): {}",
                sts_resp.status,
                sts_resp.text()
            )));
        }
        let sts_json = sts_resp.json()?;
        let sts_token = sts_json
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| GcloudError::AuthError("STS response missing access_token".into()))?
            .to_string();
        let sts_exp = match sts_json.get("expires_in").and_then(|v| v.as_i64()) {
            Some(s) => safe_expiry_from_secs(s)?,
            None => safe_expiry_from_secs(3600)?,
        };

        if let Some(imp) = imp_url {
            validate_token_endpoint_url(imp)?;
            let eff_scopes: Vec<String> = scopes
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let mut list = s.to_vec();
                    if append_adc_openid_scopes {
                        for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                            if !list.iter().any(|x| x == extra) {
                                list.push(extra.to_string());
                            }
                        }
                    }
                    list
                })
                .unwrap_or_else(|| {
                    if is_adc {
                        vec!["https://www.googleapis.com/auth/cloud-platform".into()]
                    } else {
                        CLOUDSDK_SCOPES.iter().map(|s| (*s).to_string()).collect()
                    }
                });
            let mut body_obj = serde_json::Map::new();
            body_obj.insert("scope".into(), serde_json::json!(eff_scopes));
            let eff_lifetime = lifetime_secs.or_else(|| {
                val.get("service_account_impersonation")
                    .and_then(|v| v.get("token_lifetime_seconds"))
                    .and_then(|v| v.as_u64())
            });
            let secs = eff_lifetime.unwrap_or(3600);
            body_obj.insert("lifetime".into(), serde_json::json!(format!("{secs}s")));
            body_obj.insert("delegates".into(), Value::Null);
            let body = Value::Object(body_obj);
            let resp = http.api_request_no_redirects_no_quota(
                ctx,
                "POST",
                imp,
                Some(&sts_token),
                Some(&body),
                None,
            )?;
            if !resp.is_success() {
                return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
            }
            let j = resp.json()?;
            let tok = j
                .get("accessToken")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    GcloudError::AuthError(
                        "external_account impersonation response missing accessToken".into(),
                    )
                })?
                .to_string();
            let exp = j
                .get("expireTime")
                .and_then(|v| v.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|| Utc::now() + Duration::seconds(3600));
            return Ok((tok, exp, None));
        }

        Ok((sts_token, sts_exp, None))
    }

    fn exchange_external_account_authorized_user(
        ctx: &RuntimeContext,
        http: &HttpClient,
        val: &Value,
        is_adc: bool,
        is_credential_file_override: bool,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        // Upstream `external_account_authorized_user.py:147-159, 249-257`:
        // return pre-fetched non-expired `token` + `expiry` even when `refresh_token` is absent,
        // EXCEPT for ADC (`gcloud auth application-default print-access-token`) which unconditionally
        // calls `creds.refresh(req)`.
        if !is_adc
            && let Some(tok) = val
                .get("token")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            && let Some(exp_str) = val
                .get("expiry")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            && let Ok(exp_dt) = DateTime::parse_from_rfc3339(exp_str)
                .map(|d| d.with_timezone(&Utc))
                .or_else(|_| {
                    chrono::NaiveDateTime::parse_from_str(exp_str, "%Y-%m-%dT%H:%M:%S%.f")
                        .map(|n| n.and_utc())
                })
            && exp_dt > Utc::now() + Duration::seconds(60)
        {
            return Ok((tok.to_string(), exp_dt, None));
        }
        let token_url = val
            .get("token_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                GcloudError::AuthError("external_account_authorized_user missing token_url".into())
            })?;
        validate_token_endpoint_url(token_url)?;
        let refresh_token = val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                GcloudError::AuthError(
                    "external_account_authorized_user missing refresh_token".into(),
                )
            })?;
        let file_cid = val
            .get("client_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let file_csec = val
            .get("client_secret")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        // Upstream `store.py:846-876` + `external_account_authorized_user.py:153-159`:
        // validate `client_id` and `client_secret` exist in the file BEFORE substituting gcloud's
        // OAuth client credentials on `auth/credential_file_override`.
        let (cid, csec) = match (file_cid, file_csec) {
            (Some(c), Some(s)) => {
                if is_credential_file_override {
                    (CLOUDSDK_CLIENT_ID, CLOUDSDK_CLIENT_NOTSOSECRET)
                } else {
                    (c, s)
                }
            }
            _ => {
                return Err(GcloudError::AuthError(
                    "external_account_authorized_user cannot refresh without client_id and client_secret".into(),
                ));
            }
        };
        let params_vec: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        let mut hdrs = IndexMap::new();
        hdrs.insert("user-agent".into(), ctx.build_user_agent());
        hdrs.insert(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        );
        let b64 =
            base64::engine::general_purpose::STANDARD.encode(format!("{cid}:{csec}").as_bytes());
        hdrs.insert("authorization".into(), format!("Basic {b64}"));
        let form = gcloud_http::build_query_string(&params_vec);
        hdrs.insert("content-length".into(), form.len().to_string());
        let resp = http.execute_no_redirects(&HttpRequest {
            method: "POST".into(),
            url: token_url.to_string(),
            headers: hdrs,
            body: form.into_bytes(),
        })?;
        if !resp.is_success() {
            return Err(GcloudError::AuthError(format!(
                "external_account_authorized_user token refresh failed (HTTP {}): {}",
                resp.status,
                resp.text()
            )));
        }
        let j = resp.json()?;
        let tok = j
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                GcloudError::AuthError(
                    "external_account_authorized_user response missing access_token".into(),
                )
            })?
            .to_string();
        let exp = match j.get("expires_in").and_then(|v| v.as_i64()) {
            Some(s) => safe_expiry_from_secs(s)?,
            None => safe_expiry_from_secs(3600)?,
        };
        Ok((tok, exp, None))
    }

    /// Upstream `creds.py:GetEffectiveTokenUriFromCreds` 3-step precedence:
    /// 1. `auth/token_host` property/env override
    /// 2. Custom non-default `token_uri` from the credential JSON (skipped for `auth/credential_file_override` and ADC)
    /// 3. `https://oauth2.<universe_domain>/token`
    fn resolve_token_uri_for_universe(
        ctx: &RuntimeContext,
        cred_token_uri: Option<&str>,
        universe_override: Option<&str>,
        ignore_cred_token_uri: bool,
    ) -> Result<String> {
        let uri = if let Some(host) = ctx
            .config
            .get_explicit_property("auth", "token_host", &ctx.flags)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            host
        } else if !ignore_cred_token_uri
            && let Some(raw) = cred_token_uri.map(str::trim).filter(|s| {
                !s.is_empty()
                    && *s != "https://oauth2.googleapis.com/token"
                    && *s != "https://oauth2.mtls.googleapis.com/token"
            })
        {
            raw.to_string()
        } else {
            let univ = match universe_override {
                Some(u) => u.to_string(),
                None => ctx.validated_universe_domain()?,
            };
            format!("https://oauth2.{univ}/token")
        };
        validate_token_endpoint_url(&uri)?;
        Ok(uri)
    }

    fn exchange_service_account_id_token(
        ctx: &RuntimeContext,
        http: &HttpClient,
        sa: &ServiceAccountKey,
        audience: &str,
    ) -> Result<String> {
        Self::exchange_service_account_id_token_opts(ctx, http, sa, audience, false)
    }

    fn exchange_service_account_id_token_opts(
        ctx: &RuntimeContext,
        http: &HttpClient,
        sa: &ServiceAccountKey,
        audience: &str,
        ignore_cred_token_uri: bool,
    ) -> Result<String> {
        // Upstream `store.py:1292-1293`: honor `auth/service_account_disable_id_token_refresh`.
        if ctx.config.get_validated_bool(
            "auth",
            "service_account_disable_id_token_refresh",
            &ctx.flags,
            false,
        )? {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "No identity token can be obtained from the current credentials.".into(),
            });
        }
        // Upstream `google/oauth2/service_account.py:652-658, 825-871`:
        // in non-default universe domains, mint a self-signed JWT with IAM scope and call
        // `iamcredentials.<universe>/v1/projects/-/serviceAccounts/<email>:generateIdToken`.
        let eff_univ = sa
            .universe_domain
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("googleapis.com");
        let ctx_univ = ctx.validated_universe_domain()?;
        if eff_univ != "googleapis.com" || ctx_univ != "googleapis.com" {
            let (ss_jwt, _) = Self::exchange_service_account_with_scope(
                ctx,
                http,
                sa,
                "https://www.googleapis.com/auth/iam",
            )?;
            let base = ctx.try_resolve_api_base_url(
                "iamcredentials",
                "https://iamcredentials.googleapis.com/",
            )?;
            let encoded_sa = gcloud_http::encode_path_segment(&sa.client_email);
            let url = format!(
                "{}v1/projects/-/serviceAccounts/{}:generateIdToken",
                base, encoded_sa
            );
            validate_token_endpoint_url(&url)?;
            let body = serde_json::json!({
                "audience": audience,
                "includeEmail": true,
                "useEmailAzp": true
            });
            let resp = http.api_request_no_redirects_no_quota(
                ctx,
                "POST",
                &url,
                Some(&ss_jwt),
                Some(&body),
                None,
            )?;
            if !resp.is_success() {
                return Err(gcloud_http::format_api_error(&ctx.command_dot_path, &resp));
            }
            let val = resp.json()?;
            return val
                .get("token")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .ok_or_else(|| {
                    GcloudError::AuthError(
                        "IAM Credentials generateIdToken response missing token".into(),
                    )
                });
        }
        let token_uri = Self::resolve_token_uri_for_universe(
            ctx,
            sa.token_uri.as_deref(),
            None,
            ignore_cred_token_uri,
        )?;
        let now = Utc::now().timestamp();
        let exp = now + 3600;
        let mut header_map = serde_json::Map::new();
        header_map.insert("alg".into(), serde_json::json!("RS256"));
        header_map.insert("typ".into(), serde_json::json!("JWT"));
        if let Some(kid) = sa.private_key_id.as_deref().filter(|s| !s.is_empty()) {
            header_map.insert("kid".into(), serde_json::json!(kid));
        }
        let header = Value::Object(header_map);
        let claims = serde_json::json!({
            "iss": sa.client_email,
            "target_audience": audience,
            "aud": token_uri,
            "exp": exp,
            "iat": now
        });
        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
        let claims_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{header_b64}.{claims_b64}");
        let priv_key = parse_rsa_private_key_pem(&sa.private_key).map_err(|e| {
            GcloudError::AuthError(format!("Failed to parse service account RSA key: {e}"))
        })?;
        let signing_key = SigningKey::<Sha256>::new(priv_key);
        let sig = signing_key
            .try_sign(signing_input.as_bytes())
            .map_err(|e| GcloudError::AuthError(format!("RSA JWT signing failed: {e}")))?;
        let assertion = format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()));
        let form_body = format!(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={assertion}"
        );
        let mut headers = IndexMap::new();
        headers.insert("user-agent".into(), ctx.build_user_agent());
        headers.insert("accept".into(), "application/json".into());
        headers.insert(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        );
        headers.insert("content-length".into(), form_body.len().to_string());
        let resp = http.execute_no_redirects(&HttpRequest {
            method: "POST".into(),
            url: token_uri,
            headers,
            body: form_body.as_bytes().to_vec(),
        })?;
        if !resp.is_success() {
            return Err(GcloudError::AuthError(format!(
                "OIDC ID token exchange failed (HTTP {}): {}",
                resp.status,
                resp.text()
            )));
        }
        let val = resp.json()?;
        val.get("id_token")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| GcloudError::AuthError("Token response missing id_token".into()))
    }

    /// Upstream `core/credentials/creds.py:210-235` (`UseSelfSignedJwt`).
    fn should_use_self_signed_jwt(ctx: &RuntimeContext, sa: &ServiceAccountKey) -> Result<bool> {
        let active_univ = ctx.universe_domain();
        Self::should_use_self_signed_jwt_for_universe(ctx, sa, &active_univ)
    }

    fn should_use_self_signed_jwt_for_universe(
        ctx: &RuntimeContext,
        sa: &ServiceAccountKey,
        active_universe: &str,
    ) -> Result<bool> {
        let sa_univ = sa
            .universe_domain
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("googleapis.com");
        if sa_univ != "googleapis.com" {
            return Ok(true);
        }
        if ctx.config.get_validated_bool(
            "auth",
            "service_account_use_self_signed_jwt",
            &ctx.flags,
            false,
        )? {
            return Ok(true);
        }
        if active_universe != "googleapis.com" {
            return Ok(true);
        }
        Ok(false)
    }

    fn exchange_service_account_with_scope(
        ctx: &RuntimeContext,
        http: &HttpClient,
        sa: &ServiceAccountKey,
        scope: &str,
    ) -> Result<(String, DateTime<Utc>)> {
        let active_univ = ctx.universe_domain();
        Self::exchange_service_account_with_scope_for_universe(
            ctx,
            http,
            sa,
            scope,
            &active_univ,
            false,
        )
    }

    fn exchange_service_account_with_scope_for_universe(
        ctx: &RuntimeContext,
        http: &HttpClient,
        sa: &ServiceAccountKey,
        scope: &str,
        active_universe: &str,
        ignore_cred_token_uri: bool,
    ) -> Result<(String, DateTime<Utc>)> {
        let now = Utc::now().timestamp();
        let exp = now + 3600;
        let use_ssj = Self::should_use_self_signed_jwt_for_universe(ctx, sa, active_universe)?;

        let mut header_map = serde_json::Map::new();
        header_map.insert("alg".into(), serde_json::json!("RS256"));
        header_map.insert("typ".into(), serde_json::json!("JWT"));
        if let Some(kid) = sa.private_key_id.as_deref().filter(|s| !s.is_empty()) {
            header_map.insert("kid".into(), serde_json::json!(kid));
        }
        let header = Value::Object(header_map);
        let token_uri = if use_ssj {
            String::new()
        } else {
            Self::resolve_token_uri_for_universe(
                ctx,
                sa.token_uri.as_deref(),
                Some(active_universe),
                ignore_cred_token_uri,
            )?
        };
        let claims = if use_ssj {
            // AIP-4111 self-signed JWT: minted locally with zero HTTP calls.
            serde_json::json!({
                "iss": sa.client_email,
                "sub": sa.client_email,
                "scope": scope,
                "exp": exp,
                "iat": now
            })
        } else {
            serde_json::json!({
                "iss": sa.client_email,
                "scope": scope,
                "aud": token_uri,
                "exp": exp,
                "iat": now
            })
        };
        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
        let claims_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{header_b64}.{claims_b64}");

        let priv_key = parse_rsa_private_key_pem(&sa.private_key).map_err(|e| {
            GcloudError::AuthError(format!(
                "Failed to parse service account RSA private key: {e}"
            ))
        })?;
        let signing_key = SigningKey::<Sha256>::new(priv_key);
        let sig = signing_key
            .try_sign(signing_input.as_bytes())
            .map_err(|e| GcloudError::AuthError(format!("RSA JWT signing failed: {e}")))?;
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
        let assertion = format!("{signing_input}.{sig_b64}");

        if use_ssj {
            return Ok((assertion, safe_expiry_from_secs(3600)?));
        }

        let form_body = format!(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={assertion}"
        );
        Self::post_token_form(ctx, http, &token_uri, &form_body)
    }

    fn exchange_refresh_token_with_scopes(
        ctx: &RuntimeContext,
        http: &HttpClient,
        au: &AuthorizedUserCreds,
        scopes: Option<&[String]>,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        Self::exchange_refresh_token_with_scopes_opts(ctx, http, au, scopes, false)
    }

    fn exchange_refresh_token_with_scopes_opts(
        ctx: &RuntimeContext,
        http: &HttpClient,
        au: &AuthorizedUserCreds,
        scopes: Option<&[String]>,
        ignore_cred_token_uri: bool,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        let token_uri = Self::resolve_token_uri_for_universe(
            ctx,
            au.token_uri.as_deref(),
            None,
            ignore_cred_token_uri,
        )?;
        let mut pairs: Vec<(&str, String)> = vec![
            ("client_id", au.client_id.clone()),
            ("client_secret", au.client_secret.clone()),
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", au.refresh_token.clone()),
        ];
        if let Some(sc) = scopes
            && !sc.is_empty()
        {
            let mut full_scopes: Vec<String> = sc.to_vec();
            for extra in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
                if !full_scopes.iter().any(|s| s == extra) {
                    full_scopes.push(extra.to_string());
                }
            }
            pairs.push(("scope", full_scopes.join(" ")));
        }
        let pair_refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let form_body = gcloud_http::build_query_string(&pair_refs);
        Self::post_token_form_full(ctx, http, &token_uri, &form_body)
    }

    fn exchange_refresh_token_full(
        ctx: &RuntimeContext,
        http: &HttpClient,
        au: &AuthorizedUserCreds,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        Self::exchange_refresh_token_with_scopes(ctx, http, au, None)
    }

    fn post_token_form(
        ctx: &RuntimeContext,
        http: &HttpClient,
        token_uri: &str,
        form_body: &str,
    ) -> Result<(String, DateTime<Utc>)> {
        let (tok, exp, _) = Self::post_token_form_full(ctx, http, token_uri, form_body)?;
        Ok((tok, exp))
    }

    fn post_token_form_full(
        ctx: &RuntimeContext,
        http: &HttpClient,
        token_uri: &str,
        form_body: &str,
    ) -> Result<(String, DateTime<Utc>, Option<String>)> {
        validate_token_endpoint_url(token_uri)?;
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

        let resp = http.execute_no_redirects(&HttpRequest {
            method: "POST".into(),
            url: token_uri.to_string(),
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
        let expiry = safe_expiry_from_secs(expires_in)?;
        let id_token = json
            .get("id_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        Ok((access_token, expiry, id_token))
    }
}

fn safe_expiry_from_secs(secs: i64) -> Result<DateTime<Utc>> {
    if !(0..=365 * 24 * 3600 * 100).contains(&secs) {
        return Err(GcloudError::AuthError(format!(
            "Invalid OAuth2 expires_in value: {secs}"
        )));
    }
    let delta = chrono::TimeDelta::try_seconds(secs).ok_or_else(|| {
        GcloudError::AuthError(format!("Invalid OAuth2 expires_in value: {secs}"))
    })?;
    Utc::now()
        .checked_add_signed(delta)
        .ok_or_else(|| GcloudError::AuthError(format!("OAuth2 expires_in overflow: {secs}")))
}

fn validate_token_endpoint_url(url: &str) -> Result<()> {
    let safe_url = gcloud_http::redact_url_secrets(url);
    let parsed = url::Url::parse(url).map_err(|e| {
        GcloudError::AuthError(format!("Invalid token endpoint URL '{safe_url}': {e}"))
    })?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" => {
            let host = parsed.host_str().unwrap_or("");
            if matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1") {
                Ok(())
            } else {
                Err(GcloudError::AuthError(format!(
                    "Refusing cleartext HTTP token endpoint '{safe_url}': HTTPS is required"
                )))
            }
        }
        other => Err(GcloudError::AuthError(format!(
            "Unsupported token endpoint scheme '{other}' in '{safe_url}'"
        ))),
    }
}

fn decode_chunked_bytes(raw: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = raw;
    let mut saw_terminator = false;
    while let Some(pos) = rest.windows(2).position(|w| w == b"\r\n") {
        let len_line = String::from_utf8_lossy(&rest[..pos]);
        let after_len = &rest[pos + 2..];
        let hex = len_line.split(';').next().unwrap_or("0").trim();
        let len = usize::from_str_radix(hex, 16)
            .map_err(|e| GcloudError::AuthError(format!("Invalid metadata chunk size: {e}")))?;
        if len == 0 {
            saw_terminator = true;
            break;
        }
        if after_len.len() < len || out.len().saturating_add(len) > 1024 * 1024 {
            return Err(GcloudError::AuthError(
                "Truncated or oversized metadata chunk".into(),
            ));
        }
        out.extend_from_slice(&after_len[..len]);
        let after_chunk = &after_len[len..];
        if let Some(stripped) = after_chunk.strip_prefix(b"\r\n") {
            rest = stripped;
        } else {
            return Err(GcloudError::AuthError(
                "Malformed metadata chunk terminator".into(),
            ));
        }
    }
    if !saw_terminator {
        return Err(GcloudError::AuthError(
            "Truncated chunked metadata response (missing terminating 0 chunk)".into(),
        ));
    }
    Ok(out)
}

fn jwt_id_token_valid_for_audience(token: &str, audience: &str) -> bool {
    let mut parts = token.split('.');
    let (_h, Some(payload_b64), Some(_sig)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload_b64.trim_end_matches('=')) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    if let Some(exp) = val.get("exp").and_then(|v| v.as_i64())
        && exp <= Utc::now().timestamp() + 60
    {
        return false;
    }
    if !audience.is_empty() {
        let aud_matches = match val.get("aud") {
            Some(Value::String(s)) => s == audience,
            Some(Value::Array(arr)) => arr.iter().any(|x| x.as_str() == Some(audience)),
            _ => false,
        };
        if !aud_matches {
            return false;
        }
    }
    true
}

fn parse_expiry(expiry_str: &str) -> Option<DateTime<Utc>> {
    let s = expiry_str.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%#z",
        "%Y-%m-%dT%H:%M:%S%.f%#z",
        "%Y-%m-%dT%H:%M:%S%#z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(s, fmt) {
            return Some(dt.with_timezone(&Utc));
        }
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return Some(ndt.and_utc());
        }
    }
    None
}

fn is_expired(expiry_str: &str) -> bool {
    let now = Utc::now() + Duration::seconds(300);
    parse_expiry(expiry_str).map(|dt| dt <= now).unwrap_or(true)
}

fn parse_rsa_private_key_pem(pem: &str) -> std::result::Result<RsaPrivateKey, String> {
    RsaPrivateKey::from_pkcs8_pem(pem)
        .map_err(|e| e.to_string())
        .or_else(|_| RsaPrivateKey::from_pkcs1_pem(pem).map_err(|e| e.to_string()))
}

/// POSIX shell word splitting (`shlex.split` equivalent) — never invokes `/bin/sh`.
fn shlex_split(input: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                cur.push(c);
            }
        } else if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\' {
                if let Some(&next) = chars.peek() {
                    if matches!(next, '"' | '\\' | '$' | '`' | '\n') {
                        chars.next();
                        cur.push(next);
                    } else {
                        cur.push('\\');
                    }
                } else {
                    return None;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '\'' => {
                    in_single = true;
                    in_token = true;
                }
                '"' => {
                    in_double = true;
                    in_token = true;
                }
                '\\' => {
                    let next = chars.next()?;
                    cur.push(next);
                    in_token = true;
                }
                c if c.is_whitespace() => {
                    if in_token {
                        args.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                }
                _ => {
                    cur.push(c);
                    in_token = true;
                }
            }
        }
    }
    if in_single || in_double {
        return None;
    }
    if in_token {
        args.push(cur);
    }
    Some(args)
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let h = Sha256::digest(key);
        k[..32].copy_from_slice(&h);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut res = [0u8; 32];
    res.copy_from_slice(&out);
    res
}

impl AuthManager {
    /// Retrieve an AWS SigV4 signed `GetCallerIdentity` subject token for AWS WIF (`environment_id: "aws1"`),
    /// matching upstream `google/auth/aws.py`.
    fn retrieve_aws_subject_token(
        ctx: &RuntimeContext,
        http: &HttpClient,
        cred_src: &Value,
        audience: &str,
    ) -> Result<String> {
        // Upstream `google/auth/aws.py:452-485`: fetch IMDSv2 session token LAZILY only if EC2
        // IMDS is actually contacted (never when AWS_REGION + AWS_ACCESS_KEY_ID/SECRET are in env).
        let imds_url_opt = cred_src
            .get("imdsv2_session_token_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let imds_token_cache: std::cell::RefCell<Option<Option<String>>> =
            std::cell::RefCell::new(None);

        let aws_get = |url: &str| -> Result<String> {
            let imds_tok = {
                let mut cache = imds_token_cache.borrow_mut();
                if cache.is_none() {
                    let fetched = if let Some(imds_url) = imds_url_opt {
                        let mut hdrs = IndexMap::new();
                        hdrs.insert("x-aws-ec2-metadata-token-ttl-seconds".into(), "300".into());
                        hdrs.insert("user-agent".into(), ctx.build_user_agent());
                        let resp = http.execute_no_redirects(&HttpRequest {
                            method: "PUT".into(),
                            url: imds_url.to_string(),
                            headers: hdrs,
                            body: Vec::new(),
                        })?;
                        if !resp.is_success() {
                            return Err(GcloudError::AuthError(format!(
                                "Unable to retrieve AWS Session Token from [{imds_url}] (HTTP {}).",
                                resp.status
                            )));
                        }
                        Some(resp.text().trim().to_string())
                    } else {
                        None
                    };
                    *cache = Some(fetched);
                }
                cache.clone().flatten()
            };
            let mut hdrs = IndexMap::new();
            hdrs.insert("user-agent".into(), ctx.build_user_agent());
            if let Some(ref tok) = imds_tok {
                hdrs.insert("x-aws-ec2-metadata-token".into(), tok.clone());
            }
            let resp = http.execute(&HttpRequest {
                method: "GET".into(),
                url: url.to_string(),
                headers: hdrs,
                body: Vec::new(),
            })?;
            if !resp.is_success() {
                return Err(GcloudError::AuthError(format!(
                    "AWS metadata request to [{url}] failed (HTTP {})",
                    resp.status
                )));
            }
            Ok(resp.text())
        };

        let region = if let Ok(r) = std::env::var("AWS_REGION")
            && !r.is_empty()
        {
            r
        } else if let Ok(r) = std::env::var("AWS_DEFAULT_REGION")
            && !r.is_empty()
        {
            r
        } else if let Some(rurl) = cred_src.get("region_url").and_then(|v| v.as_str()) {
            let az = aws_get(rurl)?;
            let t = az.trim();
            // Strip one Unicode code point safely (matching Python `response_body[:-1]`).
            let mut chars = t.chars();
            if chars.next_back().is_some() && !chars.as_str().is_empty() {
                chars.as_str().to_string()
            } else {
                return Err(GcloudError::AuthError(
                    "Unable to determine AWS region from region_url.".into(),
                ));
            }
        } else {
            return Err(GcloudError::AuthError(
                "Unable to determine AWS region (set AWS_REGION or region_url).".into(),
            ));
        };

        let (access_key_id, secret_access_key, session_token) = if let (Ok(ak), Ok(sk)) = (
            std::env::var("AWS_ACCESS_KEY_ID"),
            std::env::var("AWS_SECRET_ACCESS_KEY"),
        ) && !ak.is_empty()
            && !sk.is_empty()
        {
            let st = std::env::var("AWS_SESSION_TOKEN")
                .ok()
                .filter(|s| !s.is_empty());
            (ak, sk, st)
        } else if let Some(sec_url) = cred_src.get("url").and_then(|v| v.as_str()) {
            let role_name = aws_get(sec_url)?.trim().to_string();
            let base = sec_url.trim_end_matches('/');
            let role_json_str = aws_get(&format!("{base}/{role_name}"))?;
            let role_json: Value = serde_json::from_str(&role_json_str).map_err(|e| {
                GcloudError::AuthError(format!("Malformed AWS IMDS role credentials: {e}"))
            })?;
            let ak = role_json
                .get("AccessKeyId")
                .and_then(|v| v.as_str())
                .ok_or_else(|| GcloudError::AuthError("AWS IMDS missing AccessKeyId".into()))?
                .to_string();
            let sk = role_json
                .get("SecretAccessKey")
                .and_then(|v| v.as_str())
                .ok_or_else(|| GcloudError::AuthError("AWS IMDS missing SecretAccessKey".into()))?
                .to_string();
            let st = role_json
                .get("Token")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            (ak, sk, st)
        } else {
            return Err(GcloudError::AuthError(
                "Unable to determine AWS security credentials.".into(),
            ));
        };

        let verif_tmpl = cred_src
            .get("regional_cred_verification_url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                GcloudError::AuthError(
                    "AWS external_account missing regional_cred_verification_url".into(),
                )
            })?;
        let verif_url = verif_tmpl.replace("{region}", &region);
        let parsed = url::Url::parse(&verif_url).map_err(|e| {
            GcloudError::AuthError(format!(
                "Invalid AWS regional_cred_verification_url [{verif_url}]: {e}"
            ))
        })?;
        if parsed.scheme() != "https" {
            return Err(GcloudError::AuthError(format!(
                "Invalid AWS regional_cred_verification_url [{verif_url}]: must use https scheme."
            )));
        }
        let host = parsed.host_str().unwrap_or("sts.amazonaws.com");
        let canonical_uri = if parsed.path().is_empty() {
            "/"
        } else {
            parsed.path()
        };
        const SIGV4_QUERY_SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'.')
            .remove(b'_')
            .remove(b'~');
        let mut canon_pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| {
                (
                    percent_encoding::utf8_percent_encode(&k, SIGV4_QUERY_SET).to_string(),
                    percent_encoding::utf8_percent_encode(&v, SIGV4_QUERY_SET).to_string(),
                )
            })
            .collect();
        canon_pairs.sort();
        let canonical_query = canon_pairs
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();

        // Upstream `google/auth/aws.py:696-711`: sign ONLY `host`, `x-amz-date`, and optional
        // `x-amz-security-token`; attach `x-goog-cloud-target-resource` (raw audience without
        // `https:` prefix) and `Authorization` AFTER signing.
        let mut sig_hdrs: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        sig_hdrs.insert("host".into(), host.to_string());
        sig_hdrs.insert("x-amz-date".into(), amz_date.clone());
        if let Some(ref st) = session_token {
            sig_hdrs.insert("x-amz-security-token".into(), st.clone());
        }
        let canonical_headers: String =
            sig_hdrs.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let signed_headers: String = sig_hdrs.keys().cloned().collect::<Vec<_>>().join(";");
        let payload_hash = sha256_hex(b"");
        let canonical_request = format!(
            "POST\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let service_name = host.split('.').next().unwrap_or("sts");
        let credential_scope = format!("{date_stamp}/{region}/{service_name}/aws4_request");
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );
        let k_date = hmac_sha256(
            format!("AWS4{secret_access_key}").as_bytes(),
            date_stamp.as_bytes(),
        );
        let k_region = hmac_sha256(&k_date, region.as_bytes());
        let k_service = hmac_sha256(&k_region, service_name.as_bytes());
        let k_signing = hmac_sha256(&k_service, b"aws4_request");
        let sig_bytes = hmac_sha256(&k_signing, string_to_sign.as_bytes());
        let sig_hex: String = sig_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let auth_header = format!(
            "AWS4-HMAC-SHA256 Credential={access_key_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={sig_hex}"
        );
        sig_hdrs.insert("x-goog-cloud-target-resource".into(), audience.to_string());
        sig_hdrs.insert("Authorization".into(), auth_header);

        let headers_arr: Vec<Value> = sig_hdrs
            .into_iter()
            .map(|(k, v)| serde_json::json!({"key": k, "value": v}))
            .collect();
        let token_obj = serde_json::json!({
            "url": verif_url,
            "method": "POST",
            "headers": headers_arr,
        });
        let raw_json = serde_json::to_string(&token_obj).unwrap_or_default();
        // Match Python `urllib.parse.quote(raw_json)` default `safe='/'` (preserves literal `/`).
        const AWS_SUBJECT_TOKEN_SET: &percent_encoding::AsciiSet =
            &percent_encoding::NON_ALPHANUMERIC
                .remove(b'-')
                .remove(b'.')
                .remove(b'_')
                .remove(b'~')
                .remove(b'/');
        Ok(percent_encoding::utf8_percent_encode(&raw_json, AWS_SUBJECT_TOKEN_SET).to_string())
    }
}
