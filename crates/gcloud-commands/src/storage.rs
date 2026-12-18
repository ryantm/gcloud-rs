use crate::{CommandOutput, api_get, api_list_paginated, api_mutate, make_display_options};
use gcloud_auth::AuthManager;
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::{format_list, format_single};
use gcloud_http::{HttpClient, build_query_string, format_api_error};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;

const STORAGE_V1: &str = "https://storage.googleapis.com/";

pub fn dispatch(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["ls"] => Ok(Some(storage_ls(ctx, args)?)),
        ["buckets", "list"] => Ok(Some(buckets_list(ctx)?)),
        ["buckets", "describe"] => Ok(Some(buckets_describe(ctx, args)?)),
        ["buckets", "create"] => Ok(Some(buckets_create(ctx, args)?)),
        ["buckets", "delete"] => Ok(Some(buckets_delete(ctx, args)?)),
        ["objects", "list"] => Ok(Some(objects_list(ctx, args)?)),
        ["objects", "describe"] => Ok(Some(objects_describe(ctx, args)?)),
        ["cat"] => Ok(Some(storage_cat(ctx, args)?)),
        ["rm"] => Ok(Some(storage_rm(ctx, args)?)),
        _ => Ok(None),
    }
}

fn strip_gs_bucket(raw: &str) -> (&str, Option<&str>) {
    let trimmed = raw.strip_prefix("gs://").unwrap_or(raw);
    let trimmed = trimmed.trim_end_matches('/');
    if let Some((b, o)) = trimmed.split_once('/') {
        (b, Some(o))
    } else {
        (trimmed, None)
    }
}

fn storage_ls(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        let project = ctx.require_project()?;
        let items = api_list_paginated(
            ctx,
            "storage",
            STORAGE_V1,
            "storage/v1/b",
            &[
                ("alt", "json"),
                ("fields", "items/name,nextPageToken"),
                ("maxResults", "1000"),
                ("project", project.as_str()),
                ("projection", "noAcl"),
            ],
            "items",
            "pageToken",
        )?;
        let mut stdout = String::new();
        for b in items {
            if let Some(name) = b.get("name").and_then(|v| v.as_str()) {
                stdout.push_str(&format!("gs://{name}/\n"));
            }
        }
        if stdout.is_empty() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "One or more URLs matched no objects.".into(),
            });
        }
        return Ok(CommandOutput::ok(stdout));
    }

    let mut stdout = String::new();
    for target in &args.positionals {
        let (bucket, prefix) = strip_gs_bucket(target);
        let mut q = vec![("alt", "json"), ("delimiter", "/"), ("projection", "noAcl")];
        if let Some(p) = prefix {
            q.push(("prefix", p));
        }
        let val = api_get(
            ctx,
            "storage",
            STORAGE_V1,
            &format!("storage/v1/b/{bucket}/o"),
            &q,
        )?;
        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
            for obj in items {
                if let Some(name) = obj.get("name").and_then(|v| v.as_str()) {
                    stdout.push_str(&format!("gs://{bucket}/{name}\n"));
                }
            }
        }
        if let Some(prefixes) = val.get("prefixes").and_then(|v| v.as_array()) {
            for p in prefixes {
                if let Some(ps) = p.as_str() {
                    stdout.push_str(&format!("gs://{bucket}/{ps}\n"));
                }
            }
        }
    }
    Ok(CommandOutput::ok(stdout))
}

fn buckets_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let items = api_list_paginated(
        ctx,
        "storage",
        STORAGE_V1,
        "storage/v1/b",
        &[
            ("alt", "json"),
            ("project", project.as_str()),
            ("projection", "full"),
        ],
        "items",
        "pageToken",
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn buckets_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Must be specified.".into(),
        })?;
    let (bucket, _) = strip_gs_bucket(raw);
    let val = api_get(
        ctx,
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{bucket}"),
        &[("alt", "json"), ("projection", "full")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn buckets_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Must be specified.".into(),
        })?;
    let (bucket, _) = strip_gs_bucket(raw);
    let mut body = serde_json::Map::new();
    body.insert("name".into(), json!(bucket));
    if let Some(loc) = args.flag("location") {
        body.insert("location".into(), json!(loc));
    }
    if let Some(sc) = args.flag("default-storage-class") {
        body.insert("storageClass".into(), json!(sc));
    }
    let _ = api_mutate(
        ctx,
        "POST",
        "storage",
        STORAGE_V1,
        "storage/v1/b",
        &[("alt", "json"), ("project", project.as_str())],
        Some(&serde_json::Value::Object(body)),
    )?;
    let stderr = if ctx.user_output_enabled() {
        format!("Creating gs://{bucket}/...\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn buckets_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: "Must be specified.".into(),
        })?;
    let (bucket, _) = strip_gs_bucket(raw);
    let _ = api_mutate(
        ctx,
        "DELETE",
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{bucket}"),
        &[("alt", "json")],
        None,
    )?;
    let stderr = if ctx.user_output_enabled() {
        format!("Removing gs://{bucket}/...\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn objects_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: "Must be specified.".into(),
        })?;
    let (bucket, prefix) = strip_gs_bucket(raw);
    let mut q = vec![("alt", "json"), ("projection", "full")];
    if let Some(p) = prefix {
        q.push(("prefix", p));
    }
    let items = api_list_paginated(
        ctx,
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{bucket}/o"),
        &q,
        "items",
        "pageToken",
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn objects_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Must be specified.".into(),
        })?;
    let (bucket, obj) = strip_gs_bucket(raw);
    let obj = obj.ok_or_else(|| GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: "URL".into(),
        message: "Object URL must include object name (gs://bucket/object).".into(),
    })?;
    let enc_obj = utf8_percent_encode(obj, NON_ALPHANUMERIC).to_string();
    let val = api_get(
        ctx,
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{bucket}/o/{enc_obj}"),
        &[("alt", "json"), ("projection", "full")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn storage_cat(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let http = HttpClient::from_context(ctx)?;
    let token = AuthManager::get_access_token(ctx, &http)?;
    let base = ctx.resolve_api_base_url("storage", STORAGE_V1);
    let mut stdout = String::new();
    for raw in &args.positionals {
        let (bucket, obj) = strip_gs_bucket(raw);
        let obj = obj.ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Object URL must include object name.".into(),
        })?;
        let enc_obj = utf8_percent_encode(obj, NON_ALPHANUMERIC).to_string();
        let qs = build_query_string(&[("alt", "media")]);
        let url = format!("{base}storage/v1/b/{bucket}/o/{enc_obj}?{qs}");
        let resp = http.api_request(ctx, "GET", &url, Some(&token), None, None)?;
        if !resp.is_success() {
            return Err(format_api_error(&ctx.command_dot_path, &resp));
        }
        stdout.push_str(&resp.text());
    }
    Ok(CommandOutput::ok(stdout))
}

fn storage_rm(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let mut stderr = String::new();
    for raw in &args.positionals {
        let (bucket, obj) = strip_gs_bucket(raw);
        if let Some(o) = obj {
            let enc_obj = utf8_percent_encode(o, NON_ALPHANUMERIC).to_string();
            let _ = api_mutate(
                ctx,
                "DELETE",
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{bucket}/o/{enc_obj}"),
                &[("alt", "json")],
                None,
            )?;
            if ctx.user_output_enabled() {
                stderr.push_str(&format!("Removing gs://{bucket}/{o}...\n"));
            }
        } else {
            let _ = api_mutate(
                ctx,
                "DELETE",
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{bucket}"),
                &[("alt", "json")],
                None,
            )?;
            if ctx.user_output_enabled() {
                stderr.push_str(&format!("Removing gs://{bucket}/...\n"));
            }
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}
