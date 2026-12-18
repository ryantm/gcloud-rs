use crate::{
    CommandOutput, api_get, api_list_paginated, api_mutate, format_list_output,
    make_display_options,
};
use gcloud_auth::AuthManager;
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use gcloud_http::{HttpClient, build_query_string, format_api_error};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;

const STORAGE_V1: &str = "https://storage.googleapis.com/";

// RFC 3986 unreserved characters (ALPHA / DIGIT / '-' / '.' / '_' / '~') stay unencoded in GCS object paths
const GCS_OBJECT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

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
    if let Some((b, o)) = trimmed.split_once('/') {
        if o.is_empty() {
            (b, None)
        } else {
            (b, Some(o))
        }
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
        let mut page_token: Option<String> = None;
        loop {
            let mut q = vec![("alt", "json"), ("delimiter", "/"), ("projection", "noAcl")];
            if let Some(p) = prefix {
                q.push(("prefix", p));
            }
            if let Some(ref pt) = page_token {
                q.push(("pageToken", pt.as_str()));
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
            if let Some(next) = val
                .get("nextPageToken")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                page_token = Some(next.to_string());
            } else {
                break;
            }
        }
    }
    if stdout.is_empty() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "One or more URLs matched no objects.".into(),
        });
    }
    Ok(CommandOutput::ok(stdout))
}

fn format_gcs_timestamp(rfc3339: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(rfc3339) {
        dt.with_timezone(&chrono::Local)
            .format("%Y-%m-%dT%H:%M:%S%z")
            .to_string()
    } else {
        rfc3339.to_string()
    }
}

fn parse_i64_field(val: &serde_json::Value) -> Option<i64> {
    val.as_i64()
        .or_else(|| val.as_str().and_then(|s| s.parse::<i64>().ok()))
}

fn transform_bucket_display(raw: &serde_json::Value) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    let name = raw.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(v) = raw.get("autoclass").and_then(|a| a.get("enabled")) {
        out.insert("autoclass_enabled".into(), v.clone());
    }
    if let Some(v) = raw.get("cors") {
        out.insert("cors_config".into(), v.clone());
    }
    if let Some(tc) = raw.get("timeCreated").and_then(|v| v.as_str()) {
        out.insert("creation_time".into(), json!(format_gcs_timestamp(tc)));
    }
    if let Some(sc) = raw.get("storageClass") {
        out.insert("default_storage_class".into(), sc.clone());
    }
    if let Some(v) = raw.get("labels") {
        out.insert("labels".into(), v.clone());
    }
    if let Some(v) = raw.get("lifecycle") {
        out.insert("lifecycle_config".into(), v.clone());
    }
    if let Some(loc) = raw.get("location") {
        out.insert("location".into(), loc.clone());
    }
    if let Some(lt) = raw.get("locationType") {
        out.insert("location_type".into(), lt.clone());
    }
    if let Some(mg) = raw.get("metageneration").and_then(parse_i64_field) {
        out.insert("metageneration".into(), json!(mg));
    }
    if !name.is_empty() {
        out.insert("name".into(), json!(name));
    }
    if let Some(pap) = raw
        .get("iamConfiguration")
        .and_then(|i| i.get("publicAccessPrevention"))
    {
        out.insert("public_access_prevention".into(), pap.clone());
    }
    if let Some(v) = raw.get("retentionPolicy") {
        out.insert("retention_policy".into(), v.clone());
    }
    if let Some(v) = raw.get("rpo") {
        out.insert("rpo".into(), v.clone());
    }
    if let Some(v) = raw.get("softDeletePolicy") {
        out.insert("soft_delete_policy".into(), v.clone());
    }
    if !name.is_empty() {
        out.insert("storage_url".into(), json!(format!("gs://{name}/")));
    }
    if let Some(ubla) = raw
        .get("iamConfiguration")
        .and_then(|i| i.get("uniformBucketLevelAccess"))
        .and_then(|u| u.get("enabled"))
    {
        out.insert("uniform_bucket_level_access".into(), ubla.clone());
    }
    if let Some(upd) = raw.get("updated").and_then(|v| v.as_str()) {
        out.insert("update_time".into(), json!(format_gcs_timestamp(upd)));
    }
    if let Some(v) = raw.get("versioning").and_then(|v| v.get("enabled")) {
        out.insert("versioning_enabled".into(), v.clone());
    }
    serde_json::Value::Object(out)
}

fn transform_object_display(raw: &serde_json::Value) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    let bucket = raw.get("bucket").and_then(|v| v.as_str()).unwrap_or("");
    let name = raw.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(arr) = raw.get("acl").and_then(|v| v.as_array()) {
        let cleaned: Vec<serde_json::Value> = arr
            .iter()
            .map(|entry| {
                if let Some(m) = entry.as_object() {
                    let mut c = serde_json::Map::new();
                    for (k, v) in m {
                        if !matches!(k.as_str(), "bucket" | "etag" | "kind" | "object") {
                            c.insert(k.clone(), v.clone());
                        }
                    }
                    serde_json::Value::Object(c)
                } else {
                    entry.clone()
                }
            })
            .collect();
        out.insert("acl".into(), serde_json::Value::Array(cleaned));
    }
    if !bucket.is_empty() {
        out.insert("bucket".into(), json!(bucket));
    }
    if let Some(v) = raw.get("cacheControl") {
        out.insert("cache_control".into(), v.clone());
    }
    if let Some(v) = raw.get("contentDisposition") {
        out.insert("content_disposition".into(), v.clone());
    }
    if let Some(v) = raw.get("contentEncoding") {
        out.insert("content_encoding".into(), v.clone());
    }
    if let Some(v) = raw.get("contentLanguage") {
        out.insert("content_language".into(), v.clone());
    }
    if let Some(v) = raw.get("contentType") {
        out.insert("content_type".into(), v.clone());
    }
    if let Some(v) = raw.get("crc32c") {
        out.insert("crc32c_hash".into(), v.clone());
    }
    if let Some(tc) = raw.get("timeCreated").and_then(|v| v.as_str()) {
        out.insert("creation_time".into(), json!(format_gcs_timestamp(tc)));
    }
    if let Some(v) = raw.get("metadata") {
        out.insert("custom_metadata".into(), v.clone());
    }
    if let Some(v) = raw.get("customTime").and_then(|v| v.as_str()) {
        out.insert("custom_time".into(), json!(format_gcs_timestamp(v)));
    }
    if let Some(v) = raw.get("etag") {
        out.insert("etag".into(), v.clone());
    }
    if let Some(v) = raw.get("eventBasedHold") {
        out.insert("event_based_hold".into(), v.clone());
    }
    let gen_str = raw.get("generation").and_then(|v| {
        v.as_str()
            .map(|s| s.to_string())
            .or_else(|| v.as_i64().map(|n| n.to_string()))
    });
    if let Some(ref g) = gen_str {
        out.insert("generation".into(), json!(g));
    }
    if let Some(v) = raw.get("kmsKeyName") {
        out.insert("kms_key".into(), v.clone());
    }
    if let Some(v) = raw.get("md5Hash") {
        out.insert("md5_hash".into(), v.clone());
    }
    if let Some(mg) = raw.get("metageneration").and_then(parse_i64_field) {
        out.insert("metageneration".into(), json!(mg));
    }
    if !name.is_empty() {
        out.insert("name".into(), json!(name));
    }
    if let Some(v) = raw.get("retentionExpirationTime").and_then(|v| v.as_str()) {
        out.insert(
            "retention_expiration_time".into(),
            json!(format_gcs_timestamp(v)),
        );
    }
    if let Some(sz) = raw.get("size").and_then(parse_i64_field) {
        out.insert("size".into(), json!(sz));
    }
    if let Some(v) = raw.get("storageClass") {
        out.insert("storage_class".into(), v.clone());
    }
    if let Some(ts) = raw.get("timeStorageClassUpdated").and_then(|v| v.as_str()) {
        out.insert(
            "storage_class_update_time".into(),
            json!(format_gcs_timestamp(ts)),
        );
    }
    if !bucket.is_empty() && !name.is_empty() {
        let surl = if let Some(ref g) = gen_str {
            format!("gs://{bucket}/{name}#{g}")
        } else {
            format!("gs://{bucket}/{name}")
        };
        out.insert("storage_url".into(), json!(surl));
    }
    if let Some(v) = raw.get("temporaryHold") {
        out.insert("temporary_hold".into(), v.clone());
    }
    if let Some(upd) = raw.get("updated").and_then(|v| v.as_str()) {
        out.insert("update_time".into(), json!(format_gcs_timestamp(upd)));
    }
    serde_json::Value::Object(out)
}

fn buckets_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let items: Vec<serde_json::Value> = api_list_paginated(
        ctx,
        "storage",
        STORAGE_V1,
        "storage/v1/b",
        &[
            ("alt", "json"),
            ("maxResults", "1000"),
            ("project", project.as_str()),
            ("projection", "full"),
        ],
        "items",
        "pageToken",
    )?
    .into_iter()
    .map(|b| transform_bucket_display(&b))
    .collect();
    Ok(format_list_output(ctx, items, "yaml"))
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
    let display = transform_bucket_display(&val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&display, &opts)))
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
    let mut iam_cfg = serde_json::Map::new();
    if args.has_flag("uniform-bucket-level-access")
        || args.has_flag("no-uniform-bucket-level-access")
    {
        iam_cfg.insert(
            "uniformBucketLevelAccess".into(),
            json!({"enabled": args.bool_flag("uniform-bucket-level-access")}),
        );
    }
    if let Some(pap) = args.flag("public-access-prevention") {
        iam_cfg.insert("publicAccessPrevention".into(), json!(pap));
    }
    if !iam_cfg.is_empty() {
        body.insert(
            "iamConfiguration".into(),
            serde_json::Value::Object(iam_cfg),
        );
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
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: "Must be specified.".into(),
        });
    }
    let mut stderr = String::new();
    for raw in &args.positionals {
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
        if ctx.user_output_enabled() {
            stderr.push_str(&format!("Removing gs://{bucket}/...\n"));
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn objects_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: "Must be specified.".into(),
        });
    }
    let mut all_items = Vec::new();
    for raw in &args.positionals {
        let (bucket, prefix_opt) = strip_gs_bucket(raw);
        // Match Python `gcloud storage objects list`:
        // - `gs://bucket` or `gs://bucket/` lists top-level objects (delimiter=/)
        // - `gs://bucket/**` lists all objects recursively (no delimiter)
        // - `gs://bucket/prefix*.json` filters results by the full glob pattern
        let (effective_prefix, recursive, exact_match, glob_pat) = match prefix_opt {
            None => (None, false, None, None),
            Some(p) => {
                if p.contains("**") {
                    let pre = p.split("**").next().unwrap_or("");
                    (
                        if pre.is_empty() { None } else { Some(pre) },
                        true,
                        None,
                        Some(p),
                    )
                } else if let Some(star_pos) = p.find('*') {
                    let pre = &p[..star_pos];
                    (
                        if pre.is_empty() { None } else { Some(pre) },
                        false,
                        None,
                        Some(p),
                    )
                } else if p.ends_with('/') {
                    (Some(p), false, None, None)
                } else {
                    (Some(p), false, Some(p), None)
                }
            }
        };
        let mut q = vec![("alt", "json"), ("projection", "full")];
        if !recursive {
            q.push(("delimiter", "/"));
        }
        if let Some(p) = effective_prefix {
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
        for obj in items {
            let obj_name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(target_name) = exact_match
                && obj_name != target_name
            {
                continue;
            }
            if let Some(pat) = glob_pat
                && !gcs_glob_match(pat, obj_name)
            {
                continue;
            }
            all_items.push(transform_object_display(&obj));
        }
    }
    Ok(format_list_output(ctx, all_items, "yaml"))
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
    let enc_obj = utf8_percent_encode(obj, GCS_OBJECT_ENCODE_SET).to_string();
    let val = api_get(
        ctx,
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{bucket}/o/{enc_obj}"),
        &[("alt", "json"), ("projection", "full")],
    )?;
    let display = transform_object_display(&val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&display, &opts)))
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
        let enc_obj = utf8_percent_encode(obj, GCS_OBJECT_ENCODE_SET).to_string();
        let qs = build_query_string(&[("alt", "media")]);
        let joined = crate::join_api_url(&base, &format!("storage/v1/b/{bucket}/o/{enc_obj}"));
        let url = format!("{joined}?{qs}");
        let resp = http.api_request(ctx, "GET", &url, Some(&token), None, None)?;
        if !resp.is_success() {
            return Err(format_api_error(&ctx.command_dot_path, &resp));
        }
        stdout.push_str(&resp.text());
    }
    Ok(CommandOutput::ok(stdout))
}

fn gcs_glob_match(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            // Collapse `**` or `*`
            while pi < p.len() && p[pi] == '*' {
                pi += 1;
            }
            star_p = Some(pi);
            star_t = ti;
        } else if let Some(sp) = star_p {
            star_t += 1;
            ti = star_t;
            pi = sp;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn storage_rm(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let recursive = args.bool_flag("recursive");
    let continue_on_error = args.bool_flag("continue-on-error");
    let mut stderr = String::new();
    for raw in &args.positionals {
        let (bucket, obj) = strip_gs_bucket(raw);
        if recursive || obj.is_some_and(|o| o.contains('*') || o.ends_with('/')) {
            let prefix_clean = obj.map(|o| o.split('*').next().unwrap_or(""));
            let mut q = vec![("alt", "json"), ("projection", "noAcl")];
            if let Some(p) = prefix_clean.filter(|s| !s.is_empty()) {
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
            for item in items {
                let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                if let Some(pat) = obj.filter(|o| o.contains('*'))
                    && !gcs_glob_match(pat, name)
                {
                    continue;
                }
                let enc_obj = utf8_percent_encode(name, GCS_OBJECT_ENCODE_SET).to_string();
                match api_mutate(
                    ctx,
                    "DELETE",
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{bucket}/o/{enc_obj}"),
                    &[("alt", "json")],
                    None,
                ) {
                    Ok(_) => {
                        if ctx.user_output_enabled() {
                            stderr.push_str(&format!("Removing gs://{bucket}/{name}...\n"));
                        }
                    }
                    Err(e) if continue_on_error => {
                        stderr.push_str(&format!("{e}\n"));
                    }
                    Err(e) => return Err(e),
                }
            }
            if obj.is_none() && recursive {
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
        } else if let Some(o) = obj {
            let enc_obj = utf8_percent_encode(o, GCS_OBJECT_ENCODE_SET).to_string();
            match api_mutate(
                ctx,
                "DELETE",
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{bucket}/o/{enc_obj}"),
                &[("alt", "json")],
                None,
            ) {
                Ok(_) => {
                    if ctx.user_output_enabled() {
                        stderr.push_str(&format!("Removing gs://{bucket}/{o}...\n"));
                    }
                }
                Err(e) if continue_on_error => {
                    stderr.push_str(&format!("{e}\n"));
                }
                Err(e) => return Err(e),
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
