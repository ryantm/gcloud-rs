pub mod auth;
pub mod cloud_services;
pub mod components_emulators;
pub mod compute;
pub mod config;
pub mod gcp_data;
pub mod gcp_platform;
pub mod meta;
pub mod projects;
pub mod services_iam;
pub mod storage;

use gcloud_auth::AuthManager;
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::DisplayOptions;
use gcloud_http::{HttpClient, build_query_string, format_api_error};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub stdout: String,
    /// Optional raw binary stdout (used by `storage cat` and `secrets versions access` so
    /// non-UTF-8 payloads are never corrupted by `String::from_utf8_lossy`).
    pub stdout_bytes: Option<Vec<u8>>,
    pub stderr: String,
    pub exit_code: i32,
}

impl CommandOutput {
    pub fn ok(stdout: String) -> Self {
        Self {
            stdout,
            stdout_bytes: None,
            stderr: String::new(),
            exit_code: 0,
        }
    }

    pub fn ok_bytes(bytes: Vec<u8>) -> Self {
        Self {
            stdout: String::new(),
            stdout_bytes: Some(bytes),
            stderr: String::new(),
            exit_code: 0,
        }
    }

    pub fn with_stderr(stdout: String, stderr: String) -> Self {
        Self {
            stdout,
            stdout_bytes: None,
            stderr,
            exit_code: 0,
        }
    }
}

/// Upstream `console_io.PromptContinue(default=default_yes, cancel_on_no=True,
/// throw_if_unattended=throw_if_unattended)`: skips prompting when `--quiet` or
/// `core/disable_prompts` is set, reads stdin before TTY checks so piped responses work,
/// loops on invalid input printing `Please enter 'y' or 'n':  `, and accepts `default_yes`
/// on empty line (or EOF when `!throw_if_unattended`).
pub(crate) fn prompt_continue_bool(
    ctx: &RuntimeContext,
    message: Option<&str>,
    prompt_str: &str,
    default_yes: bool,
    throw_if_unattended: bool,
) -> Result<bool> {
    if ctx.flags.quiet || ctx.config.get_bool("core", "disable_prompts", &ctx.flags) {
        return Ok(true);
    }
    use std::io::{IsTerminal, Write};
    if let Some(msg) = message {
        let _ = writeln!(std::io::stderr(), "{msg}");
    }
    let suffix = if default_yes { "(Y/n)" } else { "(y/N)" };
    let _ = write!(std::io::stderr(), "{prompt_str} {suffix}?  ");
    let _ = std::io::stderr().flush();
    loop {
        let mut answer = String::new();
        let n = std::io::stdin().read_line(&mut answer).unwrap_or(0);
        if n == 0 {
            if throw_if_unattended && !std::io::stdin().is_terminal() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "This prompt could not be answered because you are not in an interactive session. You can re-run the command with the --quiet flag to accept default answers for all prompts.".into(),
                });
            }
            return Ok(default_yes);
        }
        let low = answer.trim().to_ascii_lowercase();
        if low.is_empty() {
            return Ok(default_yes);
        }
        match low.as_str() {
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => {
                let _ = write!(std::io::stderr(), "Please enter 'y' or 'n':  ");
                let _ = std::io::stderr().flush();
            }
        }
    }
}

pub(crate) fn prompt_continue(
    ctx: &RuntimeContext,
    prompt_str: &str,
    default_yes: bool,
    throw_if_unattended: bool,
) -> Result<()> {
    if prompt_continue_bool(ctx, None, prompt_str, default_yes, throw_if_unattended)? {
        Ok(())
    } else {
        Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Aborted by user.".into(),
        })
    }
}

/// Dispatch native Rust commands in O(1) without decompressing the full SDK registry.
/// Returns `Ok(Some(output))` if handled natively, or `Ok(None)` to fall back to the
/// declarative YAML engine (`gcloud-declarative`).
pub fn dispatch_native(
    ctx: &RuntimeContext,
    cmd_path: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match cmd_path {
        ["version"] => Ok(Some(meta::cmd_version(ctx)?)),
        ["info"] => Ok(Some(meta::cmd_info(ctx, args)?)),
        ["topic", rest @ ..] => Ok(Some(meta::cmd_topic(ctx, rest)?)),
        ["config", rest @ ..] => config::dispatch(ctx, rest, args),
        ["auth", rest @ ..] => auth::dispatch(ctx, rest, args),
        ["projects", rest @ ..] => projects::dispatch_projects(ctx, rest, args),
        ["organizations", rest @ ..] => projects::dispatch_organizations(ctx, rest, args),
        ["resource-manager", rest @ ..] => projects::dispatch_resource_manager(ctx, rest, args),
        ["compute", rest @ ..] => compute::dispatch(ctx, rest, args),
        ["storage", rest @ ..] => storage::dispatch(ctx, rest, args),
        ["iam", rest @ ..] => services_iam::dispatch_iam(ctx, rest, args),
        ["services", rest @ ..] => services_iam::dispatch_services(ctx, rest, args),
        ["billing", rest @ ..] => services_iam::dispatch_billing(ctx, rest, args),
        ["run", rest @ ..] => cloud_services::dispatch_run(ctx, rest, args),
        ["container", rest @ ..] => cloud_services::dispatch_container(ctx, rest, args),
        ["pubsub", rest @ ..] => cloud_services::dispatch_pubsub(ctx, rest, args),
        ["secrets", rest @ ..] => cloud_services::dispatch_secrets(ctx, rest, args),
        ["logging", rest @ ..] => cloud_services::dispatch_logging(ctx, rest, args),
        ["dns", rest @ ..] => cloud_services::dispatch_dns(ctx, rest, args),
        ["kms", rest @ ..] => cloud_services::dispatch_kms(ctx, rest, args),
        ["sql", rest @ ..] => cloud_services::dispatch_sql(ctx, rest, args),
        ["artifacts", rest @ ..] => cloud_services::dispatch_artifacts(ctx, rest, args),
        ["builds", rest @ ..] => cloud_services::dispatch_builds(ctx, rest, args),
        ["functions", rest @ ..] => cloud_services::dispatch_functions(ctx, rest, args),
        ["components", rest @ ..] => components_emulators::dispatch_components(ctx, rest, args),
        ["emulators", rest @ ..] => components_emulators::dispatch_emulators(ctx, rest, args),
        ["spanner", rest @ ..] => gcp_data::dispatch_spanner(ctx, rest, args),
        ["bigtable", rest @ ..] => gcp_data::dispatch_bigtable(ctx, rest, args),
        ["firestore", rest @ ..] => gcp_data::dispatch_firestore(ctx, rest, args),
        ["datastore", rest @ ..] => gcp_data::dispatch_datastore(ctx, rest, args),
        ["alloydb", rest @ ..] => gcp_data::dispatch_alloydb(ctx, rest, args),
        ["dataproc", rest @ ..] => gcp_data::dispatch_dataproc(ctx, rest, args),
        ["dataflow", rest @ ..] => gcp_data::dispatch_dataflow(ctx, rest, args),
        ["composer", rest @ ..] => gcp_data::dispatch_composer(ctx, rest, args),
        ["scheduler", rest @ ..] => gcp_data::dispatch_scheduler(ctx, rest, args),
        ["tasks", rest @ ..] => gcp_platform::dispatch_tasks(ctx, rest, args),
        ["monitoring", rest @ ..] => gcp_platform::dispatch_monitoring(ctx, rest, args),
        ["deploy", rest @ ..] => gcp_platform::dispatch_deploy(ctx, rest, args),
        ["eventarc", rest @ ..] => gcp_platform::dispatch_eventarc(ctx, rest, args),
        ["redis", rest @ ..] => gcp_platform::dispatch_redis(ctx, rest, args),
        ["memcache", rest @ ..] => gcp_platform::dispatch_memcache(ctx, rest, args),
        ["filestore", rest @ ..] => gcp_platform::dispatch_filestore(ctx, rest, args),
        ["app", rest @ ..] => gcp_platform::dispatch_app(ctx, rest, args),
        ["ai", rest @ ..] => gcp_platform::dispatch_ai(ctx, rest, args),
        [
            grp @ ("asset" | "org-policies" | "privateca" | "endpoints" | "api-gateway"),
            rest @ ..,
        ] => gcp_platform::dispatch_security_and_apis(ctx, grp, rest, args),
        _ => Ok(None),
    }
}

static DEFAULT_API_ENDPOINT_LOOKUP: std::sync::OnceLock<fn(&str) -> Option<String>> =
    std::sync::OnceLock::new();

pub fn register_default_api_endpoint_lookup(f: fn(&str) -> Option<String>) {
    let _ = DEFAULT_API_ENDPOINT_LOOKUP.set(f);
}

pub(crate) fn lookup_default_api_endpoint(api_name: &str) -> Option<String> {
    DEFAULT_API_ENDPOINT_LOOKUP.get().and_then(|f| f(api_name))
}

pub fn make_display_options(ctx: &RuntimeContext, default_format: &str) -> DisplayOptions {
    DisplayOptions {
        format: ctx.flags.format.clone(),
        default_format: default_format.to_string(),
        filter: ctx.flags.filter.clone(),
        flatten: ctx.flags.flatten.clone(),
        sort_by: ctx.flags.sort_by.clone(),
        limit: ctx.flags.limit,
        page_size: ctx.flags.page_size,
        uri: ctx.flags.uri,
    }
}

/// Returns true when the effective display format inherits the command's default table
/// projection (no `--format`, `default[...]`, or modifier-only merge like `[no-heading]` / `:(...)`).
pub fn uses_default_table_format(ctx: &RuntimeContext) -> bool {
    match ctx.flags.format.as_deref().map(str::trim) {
        None | Some("") | Some("default") => true,
        Some(f) => {
            f.starts_with('[')
                || f.starts_with(':')
                || f.starts_with("default[")
                || f.starts_with("default:")
        }
    }
}

/// Format a list command result using pre-built `DisplayOptions` and emit
/// `Listed 0 items.\n` on stderr when the default table output is empty and
/// user output is enabled (matches Python `base.ListCommand`).
pub fn format_list_with_opts(
    ctx: &RuntimeContext,
    items: Vec<Value>,
    opts: &DisplayOptions,
) -> CommandOutput {
    let stdout = gcloud_format::format_list(items, opts);
    let stderr = if stdout.is_empty() && ctx.flags.format.is_none() && ctx.user_output_enabled() {
        "Listed 0 items.\n".to_string()
    } else {
        String::new()
    };
    CommandOutput::with_stderr(stdout, stderr)
}

/// Format a list command result and emit `Listed 0 items.\n` on stderr when the default
/// table output is empty and user output is enabled (matches Python `base.ListCommand`).
pub fn format_list_output(
    ctx: &RuntimeContext,
    items: Vec<Value>,
    default_format: &str,
) -> CommandOutput {
    let opts = make_display_options(ctx, default_format);
    format_list_with_opts(ctx, items, &opts)
}

/// Validate a GCP region/location label before interpolating into a regional API hostname
/// (`https://<region>-<service>.googleapis.com/`) to prevent SSRF / host injection.
pub fn validate_region_label(command: &str, flag: &str, val: &str) -> Result<()> {
    if val.is_empty()
        || val.len() > 63
        || !val
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || val.starts_with('-')
        || val.ends_with('-')
    {
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: command.to_string(),
            flag: flag.to_string(),
            message: format!("Invalid region/location value: '{val}'."),
        });
    }
    Ok(())
}

/// Reject `?`, `#`, `\`, control chars, and WHATWG dot-segments (`.`, `..`, `%2e`, `%2e%2e`, etc.)
/// in relative API paths so user-supplied resource names can never truncate/mutate a REST endpoint
/// (e.g. child delete -> parent delete).
pub fn validate_api_path(command: &str, path: &str) -> Result<()> {
    if path.contains(['?', '#', '\\']) || path.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: command.to_string(),
            flag: "RESOURCE".into(),
            message: format!(
                "Invalid resource path '{path}': contains disallowed URL character ('?', '#', '\\\\', or control byte)."
            ),
        });
    }
    let segs: Vec<&str> = path.split('/').collect();
    let is_gcs_object_path = segs.len() == 6
        && segs[0] == "storage"
        && segs[1] == "v1"
        && segs[2] == "b"
        && segs[4] == "o";
    for (idx, seg) in segs.iter().enumerate() {
        if seg.is_empty() {
            return Err(gcloud_core::GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: "RESOURCE".into(),
                message: format!(
                    "Invalid resource path '{path}': empty path segment is not allowed."
                ),
            });
        }
        let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
        let is_gcs_obj_key = is_gcs_object_path && idx == 5;
        let bad_seg = if is_gcs_obj_key {
            // GCS JSON API v1 permits `#`, `?`, `\`, and interior `..` inside a percent-encoded
            // object key segment, while still forbidding exact `.` or `..` object names.
            gcloud_http::is_dot_segment(seg) || gcloud_http::is_dot_segment(&decoded)
        } else {
            gcloud_http::is_dot_segment(seg)
                || gcloud_http::is_dot_segment(&decoded)
                || decoded.contains(['\\', '?', '#'])
                || decoded.split('/').any(gcloud_http::is_dot_segment)
        };
        if bad_seg {
            return Err(gcloud_core::GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: "RESOURCE".into(),
                message: format!(
                    "Invalid resource path '{path}': path traversal segment '{seg}' is not allowed."
                ),
            });
        }
    }
    Ok(())
}

/// Join an API base URL (potentially overridden with a versioned path like
/// `http://127.0.0.1:4443/storage/v1/`) with a relative API path without duplicating
/// an overlapping path prefix (e.g. `storage/v1/` or `v1/`).
pub fn join_api_url(base: &str, path: &str) -> String {
    let base_slash = if base.ends_with('/') {
        base.to_string()
    } else {
        format!("{base}/")
    };
    let rel = path.trim_start_matches('/');
    if let Some(scheme_end) = base_slash.find("://") {
        let after_scheme = &base_slash[scheme_end + 3..];
        if let Some(slash_idx) = after_scheme.find('/') {
            let base_path = after_scheme[slash_idx + 1..].trim_start_matches('/');
            if !base_path.is_empty() && rel.starts_with(base_path) {
                return format!("{}{}", base_slash, &rel[base_path.len()..]);
            }
        }
    }
    format!("{base_slash}{rel}")
}

/// Validate a single non-project GCP resource ID (blocks `/`, `..`, `?`, `#`, control chars,
/// AND `:` / `%3A` so AIP-136 custom-method suffixes like `my-secret:getIamPolicy` cannot be smuggled).
pub fn validate_resource_id(seg: &str, label: &str) -> Result<()> {
    gcloud_http::validate_path_segment(seg, label)?;
    let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
    if seg.contains(':') || decoded.contains(':') {
        return Err(gcloud_core::GcloudError::Message(format!(
            "Invalid {label} '{seg}': ':' is not allowed in a resource identifier"
        )));
    }
    Ok(())
}

/// Enforce mutual exclusion across a group of CLI flags, returning exit code 2
/// (`InvalidArgument`) if more than one flag in `flags` was supplied.
pub fn reject_mutex_flags(ctx: &RuntimeContext, flags: &[(&str, bool)]) -> Result<()> {
    let active: Vec<&str> = flags
        .iter()
        .filter_map(|&(name, set)| set.then_some(name))
        .collect();
    if active.len() > 1 {
        let all_names: Vec<&str> = flags.iter().map(|&(name, _)| name).collect();
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: active.join(" / "),
            message: format!(
                "At most one of ({}) can be specified.",
                all_names.join(" | ")
            ),
        });
    }
    Ok(())
}

/// Poll a Google AIP-151 Operation (`done: true`) or Compute Operation (`status: "DONE"`)
/// until completion, returning an error if the operation fails server-side.
pub fn poll_lro(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    initial_op: Value,
    poll_path_fn: impl Fn(&Value) -> Option<String>,
) -> Result<Value> {
    let is_done = |v: &Value| -> bool {
        v.get("done").and_then(|d| d.as_bool()) == Some(true)
            || v.get("status").and_then(|s| s.as_str()) == Some("DONE")
    };
    let check_op_error = |v: &Value| -> Result<()> {
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| err.to_string());
            return Err(gcloud_core::GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Operation failed: {msg}"),
            });
        }
        Ok(())
    };
    let mut cur = initial_op;
    if is_done(&cur) {
        check_op_error(&cur)?;
        return Ok(cur);
    }
    let Some(poll_path) = poll_path_fn(&cur) else {
        check_op_error(&cur)?;
        return Ok(cur);
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    let mut delay = std::time::Duration::from_millis(100);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(delay);
        delay = (delay * 2).min(std::time::Duration::from_secs(2));
        cur = api_get(ctx, api_name, default_base, &poll_path, &[("alt", "json")])?;
        if is_done(&cur) {
            check_op_error(&cur)?;
            return Ok(cur);
        }
    }
    Err(gcloud_core::GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message: format!("Timed out waiting for operation [{poll_path}] to complete."),
    })
}

/// Poll a Compute Engine LRO via `POST .../operations/{op}/wait?alt=json` with optional headers
/// (e.g. `X-Goog-Api-Version: 2026-11-01`), matching upstream `compute` poller wire traffic.
pub fn poll_compute_lro<F>(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    initial_op: Value,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
    poll_path_fn: F,
) -> Result<Value>
where
    F: Fn(&Value) -> Option<String>,
{
    let is_done = |v: &Value| -> bool {
        v.get("done").and_then(|d| d.as_bool()) == Some(true)
            || v.get("status").and_then(|s| s.as_str()) == Some("DONE")
    };
    let check_op_error = |v: &Value| -> Result<()> {
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| err.to_string());
            return Err(gcloud_core::GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Operation failed: {msg}"),
            });
        }
        Ok(())
    };
    let mut cur = initial_op;
    if is_done(&cur) {
        check_op_error(&cur)?;
        return Ok(cur);
    }
    let Some(poll_path) = poll_path_fn(&cur) else {
        check_op_error(&cur)?;
        return Ok(cur);
    };
    let wait_path = if poll_path.ends_with("/wait") {
        poll_path
    } else {
        format!("{poll_path}/wait")
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    let mut delay = std::time::Duration::from_millis(100);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(delay);
        delay = (delay * 2).min(std::time::Duration::from_secs(2));
        cur = api_mutate_with_headers(
            ctx,
            "POST",
            api_name,
            default_base,
            &wait_path,
            &[("alt", "json")],
            None,
            extra_headers,
        )?;
        if is_done(&cur) {
            check_op_error(&cur)?;
            return Ok(cur);
        }
    }
    Err(gcloud_core::GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message: format!("Timed out waiting for operation [{wait_path}] to complete."),
    })
}

/// Shared authenticated GET helper with query parameters and optional extra headers.
pub fn api_get_with_headers(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    query: &[(&str, &str)],
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
) -> Result<Value> {
    validate_api_path(&ctx.command_dot_path, path)?;
    let http = HttpClient::from_context(ctx)?;
    let token = AuthManager::get_access_token(ctx, &http)?;
    let base = ctx.try_resolve_api_base_url(api_name, default_base)?;
    let qs = build_query_string(query);
    let joined = join_api_url(&base, path);
    let url = if qs.is_empty() {
        joined
    } else {
        format!("{joined}?{qs}")
    };
    let resp = http.api_request(ctx, "GET", &url, Some(&token), None, extra_headers)?;
    if !resp.is_success() {
        return Err(format_api_error(&ctx.command_dot_path, &resp));
    }
    resp.json()
}

/// Shared authenticated GET helper with query parameters.
pub fn api_get(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    query: &[(&str, &str)],
) -> Result<Value> {
    api_get_with_headers(ctx, api_name, default_base, path, query, None)
}

/// Shared authenticated paginated list helper following `nextPageToken`.
/// Flushes `[]\n` on API error when `--format=json` to match Python generator `base.ListCommand`.
#[allow(clippy::too_many_arguments)]
pub fn api_list_paginated_with_headers(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        extra_headers,
        true,
        false,
        false,
    )
}

/// Paginated list helper that ALWAYS fetches every page (ignoring `--limit`), for callers that
/// apply post-fetch filtering (e.g. `--network`, glob matching) or internal discovery/mutation loops.
#[allow(clippy::too_many_arguments)]
pub fn api_list_paginated_with_headers_all(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        extra_headers,
        true,
        false,
        true,
    )
}

/// Paginated list helper that ALWAYS fetches every page (ignoring `--limit`).
pub fn api_list_paginated_all(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        None,
        true,
        false,
        true,
    )
}

/// Eager paginated list helper that ALWAYS fetches every page (ignoring `--limit`) and does NOT
/// flush `[]\n` on API error (for internal discovery calls such as listing locations before fan-out).
pub fn api_list_paginated_eager_all(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        None,
        false,
        false,
        true,
    )
}

/// Paginated list helper for commands where Python makes eager API calls before opening
/// `JsonPrinter` (e.g., `artifacts`, `run`, `sql`), so API errors do NOT emit `[]\n` to stdout.
#[allow(clippy::too_many_arguments)]
pub fn api_list_paginated_eager_with_headers(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        extra_headers,
        false,
        false,
        false,
    )
}

pub fn api_list_paginated_eager(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        None,
        false,
        false,
        false,
    )
}

/// Select the API version string for a native command based on the active release track
/// (`gcloud.alpha.*` / `gcloud.beta.*` / GA).
pub fn api_version_for_track<'a>(
    ctx: &RuntimeContext,
    ga: &'a str,
    beta: &'a str,
    alpha: &'a str,
) -> &'a str {
    if ctx.command_dot_path.starts_with("gcloud.alpha.") {
        alpha
    } else if ctx.command_dot_path.starts_with("gcloud.beta.") {
        beta
    } else {
        ga
    }
}

/// Extract the leading API version prefix from a relative path (e.g. `"v1/projects/..."` -> `"v1"`,
/// `"dns/v1beta2/projects/..."` -> `"dns/v1beta2"`).
fn extract_api_version_prefix(path: &str) -> Option<&str> {
    let trimmed = path.trim_start_matches('/');
    let mut end = 0usize;
    for seg in trimmed.split('/') {
        let next_end = if end == 0 {
            seg.len()
        } else {
            end + 1 + seg.len()
        };
        if seg.starts_with('v') && seg.len() >= 2 && seg.as_bytes()[1].is_ascii_digit() {
            return Some(&trimmed[..next_end]);
        }
        end = next_end;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn api_list_paginated_inner(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
    flush_empty_json_on_error: bool,
    server_filtered: bool,
    ignore_limit: bool,
) -> Result<Vec<Value>> {
    validate_api_path(&ctx.command_dot_path, path)?;
    let http = HttpClient::from_context(ctx)?;
    let token = AuthManager::get_access_token(ctx, &http)?;
    let base = ctx.try_resolve_api_base_url(api_name, default_base)?;
    const MAX_LIST_PAGES: usize = 10_000;
    let mut all_items = Vec::new();
    let mut page_token: Option<String> = None;
    let mut seen_tokens: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Endpoints that do NOT forward `--page-size` onto wire `pageSize`/`maxResults`:
    // - `run` (Knative v1)
    // - `sql`/`sqladmin` `/databases`
    // - `cloudresourcemanager` `v1/projects` (handles its own `pageSize` in `base_query`;
    //   `v1/liens` and `v2/folders` DO accept `--page-size`)
    // - `cloudbilling` (upstream `billing_client.py` always sends `pageSize=100`)
    let skip_ps_inject = ignore_limit
        || matches!(api_name, "run" | "cloudbilling")
        || (api_name == "cloudresourcemanager" && path == "v1/projects")
        || (matches!(api_name, "sql" | "sqladmin") && path.contains("/databases"));
    let ps_override = (!skip_ps_inject)
        .then_some(ctx.flags.page_size)
        .flatten()
        .map(|n| {
            let capped = match api_name {
                "compute" => n.min(500),
                "sql" | "sqladmin" => n.min(1000),
                _ => n,
            };
            capped.to_string()
        });
    let ps_param_name = if matches!(api_name, "sql" | "sqladmin" | "storage" | "compute" | "dns") {
        "maxResults"
    } else {
        "pageSize"
    };

    for _page in 0..MAX_LIST_PAGES {
        let mut q: Vec<(&str, &str)> = base_query.to_vec();
        if let Some(ref ps) = ps_override {
            if let Some(existing) = q
                .iter_mut()
                .find(|(k, _)| *k == "pageSize" || *k == "maxResults")
            {
                existing.1 = ps.as_str();
            } else {
                q.push((ps_param_name, ps.as_str()));
            }
        }
        if let Some(ref pt) = page_token {
            q.push((page_token_param, pt.as_str()));
        }
        let qs = build_query_string(&q);
        let joined = join_api_url(&base, path);
        let url = if qs.is_empty() {
            joined.clone()
        } else {
            format!("{joined}?{qs}")
        };
        let resp = http.api_request(ctx, "GET", &url, Some(&token), None, extra_headers)?;
        if !resp.is_success() {
            if flush_empty_json_on_error
                && ctx.user_output_enabled()
                && ctx.flags.format.as_deref() == Some("json")
                && all_items.is_empty()
            {
                use std::io::Write;
                let _ = std::io::stdout().write_all(b"[]\n");
            }
            return Err(format_api_error(&ctx.command_dot_path, &resp));
        }
        let json = resp.json()?;
        if let Some(arr) = json.get(items_field).and_then(|v| v.as_array()) {
            let ver_pfx = ctx
                .flags
                .uri
                .then(|| extract_api_version_prefix(path))
                .flatten();
            let base_slash = if base.ends_with('/') {
                base.clone()
            } else {
                format!("{base}/")
            };
            for item in arr {
                let mut cloned = item.clone();
                if ctx.flags.uri
                    && let Some(obj) = cloned.as_object_mut()
                    && !obj.contains_key("uri")
                    && !obj.contains_key("selfLink")
                    && let Some(name_str) = obj.get("name").and_then(|v| v.as_str())
                    && !name_str.is_empty()
                    && name_str.contains('/')
                    && !name_str.starts_with("http://")
                    && !name_str.starts_with("https://")
                {
                    let synth_uri = if let Some(vp) = ver_pfx {
                        format!("{base_slash}{vp}/{}", name_str.trim_start_matches('/'))
                    } else {
                        format!("{base_slash}{}", name_str.trim_start_matches('/'))
                    };
                    obj.insert("uri".into(), Value::String(synth_uri));
                }
                all_items.push(cloned);
            }
        }
        // Match Python `list_pager.YieldFromList(..., limit=args.limit)`: stop paginating once
        // `limit` items are collected (even with `--sort-by`, since Python sorts the yielded page).
        if !ignore_limit
            && let Some(lim) = ctx.flags.limit
            && (ctx.flags.filter.is_none() || server_filtered)
            && ctx.flags.flatten.is_empty()
            && all_items.len() >= lim
        {
            break;
        }
        let next_tok = json
            .get("nextPageToken")
            .and_then(|v| v.as_str())
            .or_else(|| json.pointer("/metadata/continue").and_then(|v| v.as_str()));
        match next_tok {
            Some(tok) if !tok.is_empty() && seen_tokens.insert(tok.to_string()) => {
                page_token = Some(tok.to_string());
            }
            _ => break,
        }
    }
    Ok(all_items)
}

/// Shared authenticated paginated list helper following `nextPageToken`.
pub fn api_list_paginated(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
) -> Result<Vec<Value>> {
    api_list_paginated_with_headers(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        None,
    )
}

/// Shared paginated list helper when filtering has already been pushed server-side.
pub fn api_list_paginated_server_filtered(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    path: &str,
    base_query: &[(&str, &str)],
    items_field: &str,
    page_token_param: &str,
) -> Result<Vec<Value>> {
    api_list_paginated_inner(
        ctx,
        api_name,
        default_base,
        path,
        base_query,
        items_field,
        page_token_param,
        None,
        false,
        true,
        false,
    )
}

/// Shared authenticated POST/PUT/PATCH/DELETE helper.
pub fn api_mutate(
    ctx: &RuntimeContext,
    method: &str,
    api_name: &str,
    default_base: &str,
    path: &str,
    query: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Value> {
    api_mutate_with_headers(ctx, method, api_name, default_base, path, query, body, None)
}

#[allow(clippy::too_many_arguments)]
pub fn api_mutate_with_headers(
    ctx: &RuntimeContext,
    method: &str,
    api_name: &str,
    default_base: &str,
    path: &str,
    query: &[(&str, &str)],
    body: Option<&Value>,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
) -> Result<Value> {
    validate_api_path(&ctx.command_dot_path, path)?;
    let http = HttpClient::from_context(ctx)?;
    let token = AuthManager::get_access_token(ctx, &http)?;
    let base = ctx.try_resolve_api_base_url(api_name, default_base)?;
    let qs = build_query_string(query);
    let joined = join_api_url(&base, path);
    let url = if qs.is_empty() {
        joined
    } else {
        format!("{joined}?{qs}")
    };
    let resp = http.api_request(ctx, method, &url, Some(&token), body, extra_headers)?;
    if !resp.is_success() {
        return Err(format_api_error(&ctx.command_dot_path, &resp));
    }
    resp.json()
}

/// Shared strict `KEY=VALUE` dict flag parser supporting `^DELIM^` custom delimiters.
/// Rejects entries missing `=` or with an empty key pre-HTTP with exit code 2 (`InvalidArgument`).
pub fn parse_dict_flag(
    ctx: &RuntimeContext,
    flag_name: &str,
    raw: &str,
) -> Result<Vec<(String, String)>> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let (delim, body) = if let Some(rest) = raw.strip_prefix('^')
        && let Some(end) = rest.find('^')
        && end > 0
    {
        (&rest[..end], &rest[end + 1..])
    } else {
        (",", raw)
    };
    let mut pairs = Vec::new();
    for entry in body.split(delim) {
        if entry.is_empty() {
            continue;
        }
        let Some((k, v)) = entry.split_once('=') else {
            return Err(gcloud_core::GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: flag_name.to_string(),
                message: format!("Bad syntax for dict arg: [{entry}]. Expected key=value."),
            });
        };
        let key = k.trim();
        if key.is_empty() {
            return Err(gcloud_core::GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: flag_name.to_string(),
                message: format!("Bad syntax for dict arg: [{entry}]. Empty key."),
            });
        }
        // Upstream `arg_parsers.ArgDict(cleanup_input=False)` preserves leading/trailing whitespace in values.
        pairs.push((key.to_string(), v.to_string()));
    }
    Ok(pairs)
}

/// Shared gcloud datetime parser supporting RFC3339, colonless timezone offsets,
/// naive ISO-8601 local datetimes (`YYYY-MM-DD[T ]HH:MM[:SS[.fff]]`), `YYYY-MM-DD`,
/// and signed ISO-8601 relative durations (`-P1D`, `P1D`, `-PT2H`, etc.).
pub fn parse_gcloud_datetime(
    ctx: &RuntimeContext,
    flag_name: &str,
    raw: &str,
) -> Result<chrono::DateTime<chrono::Utc>> {
    use chrono::TimeZone;
    let s = raw.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&chrono::Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%z",
        "%Y-%m-%d %H:%M%z",
    ] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(s, fmt) {
            return Ok(dt.with_timezone(&chrono::Utc));
        }
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            let utc = chrono::Local
                .from_local_datetime(&ndt)
                .earliest()
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .unwrap_or_else(|| ndt.and_utc());
            return Ok(utc);
        }
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let ndt = d.and_hms_opt(0, 0, 0).unwrap();
        let utc = chrono::Local
            .from_local_datetime(&ndt)
            .earliest()
            .map(|dt| dt.with_timezone(&chrono::Utc))
            .unwrap_or_else(|| ndt.and_utc());
        return Ok(utc);
    }
    let upper = s.to_ascii_uppercase();
    if (upper.starts_with('P') || upper.starts_with("-P") || upper.starts_with("+P"))
        && let Ok(secs) = gcloud_core::parse_duration_seconds(s, "s")
    {
        let millis = (secs * 1000.0).round() as i64;
        return Ok(chrono::Utc::now() + chrono::Duration::milliseconds(millis));
    }
    Err(gcloud_core::GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: flag_name.to_string(),
        message: format!(
            "Invalid datetime '{raw}'. Expected ISO-8601 / RFC3339, YYYY-MM-DD, or relative ISO-8601 duration."
        ),
    })
}

/// Shared regional resource parser supporting both full resource paths
/// (`projects/{project}/{loc_seg}/{loc}/{collection}/{id}`) and short IDs with
/// `--location`/`--region` or config property fallback.
pub fn parse_regional_resource(
    ctx: &RuntimeContext,
    args: &gcloud_declarative::ParsedCmdArgs,
    raw_id: &str,
    collection: &str,
    loc_segment: &str,
    loc_flag: &str,
    loc_prop: Option<(&str, &str)>,
) -> Result<(String, String, String)> {
    let trimmed = raw_id.trim().trim_start_matches('/');
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() == 6
        && parts[0] == "projects"
        && (parts[2] == loc_segment || parts[2] == "locations" || parts[2] == "regions")
        && parts[4] == collection
    {
        let proj = parts[1];
        let loc = parts[3];
        let id = parts[5];
        gcloud_http::validate_path_segment(proj, "project")?;
        validate_resource_id(loc, loc_flag)?;
        validate_resource_id(id, "resource")?;
        return Ok((proj.to_string(), loc.to_string(), id.to_string()));
    }
    validate_resource_id(raw_id, "resource")?;
    let flag_key = loc_flag.trim_start_matches("--");
    let loc = args
        .flag(flag_key)
        .map(|s| s.to_string())
        .or_else(|| {
            if flag_key == "location" {
                args.flag("region").map(|s| s.to_string())
            } else {
                None
            }
        })
        .or_else(|| loc_prop.and_then(|(sec, prop)| ctx.config.get_property(sec, prop, &ctx.flags)))
        .ok_or_else(|| gcloud_core::GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: loc_flag.to_string(),
            message: "Must be specified.".into(),
        })?;
    validate_resource_id(&loc, loc_flag)?;
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    Ok((project, loc, raw_id.to_string()))
}
