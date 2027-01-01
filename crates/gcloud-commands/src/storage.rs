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
        ["buckets", "list"] => Ok(Some(buckets_list(ctx, args)?)),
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

fn validate_and_encode_bucket(ctx: &RuntimeContext, bucket: &str) -> Result<String> {
    if bucket.is_empty()
        || bucket.contains(['/', '\\', '?', '#'])
        || bucket.bytes().any(|b| b < 0x20 || b == 0x7f)
        || gcloud_http::is_dot_segment(bucket)
    {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: format!("Invalid Cloud Storage bucket name: '{bucket}'."),
        });
    }
    let decoded = percent_encoding::percent_decode_str(bucket).decode_utf8_lossy();
    if gcloud_http::is_dot_segment(&decoded) || decoded.contains(['/', '\\']) {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: format!("Invalid Cloud Storage bucket name: '{bucket}'."),
        });
    }
    Ok(utf8_percent_encode(bucket, GCS_OBJECT_ENCODE_SET).to_string())
}

fn validate_and_encode_object(ctx: &RuntimeContext, obj_name: &str) -> Result<String> {
    if obj_name.is_empty()
        || obj_name.bytes().any(|b| b < 0x20 || b == 0x7f)
        || gcloud_http::is_dot_segment(obj_name)
    {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: format!("Invalid Cloud Storage object name: '{obj_name}'."),
        });
    }
    let decoded = percent_encoding::percent_decode_str(obj_name).decode_utf8_lossy();
    if gcloud_http::is_dot_segment(&decoded) {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: format!("Invalid Cloud Storage object name: '{obj_name}'."),
        });
    }
    Ok(utf8_percent_encode(obj_name, GCS_OBJECT_ENCODE_SET).to_string())
}

fn strip_gs_bucket<'a>(ctx: &RuntimeContext, raw: &'a str) -> Result<(&'a str, Option<&'a str>)> {
    let Some(trimmed) = raw.strip_prefix("gs://") else {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Expected a Cloud Storage URL starting with 'gs://', got: [{raw}]."),
        });
    };
    if let Some((b, o)) = trimmed.split_once('/') {
        if o.is_empty() {
            Ok((b, None))
        } else {
            Ok((b, Some(o)))
        }
    } else {
        Ok((trimmed, None))
    }
}

fn format_readable_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0B".to_string();
    }
    const UNITS: &[(&str, f64)] = &[
        ("TiB", 1099511627776.0),
        ("GiB", 1073741824.0),
        ("MiB", 1048576.0),
        ("kiB", 1024.0),
    ];
    for (unit, div) in UNITS {
        if (bytes as f64) >= *div {
            return format!("{:.2}{unit}", (bytes as f64) / *div);
        }
    }
    format!("{:.2}B", bytes as f64)
}

fn format_bucket_full_metadata(bname: &str, b: &serde_json::Value) -> String {
    let mut out = format!("gs://{bname}/:\n");
    let mut push_kv = |label: &str, val: String| {
        out.push_str(&format!("  {label:<29}{val}\n"));
    };
    let st_class = b
        .get("storageClass")
        .and_then(|v| v.as_str())
        .unwrap_or("None");
    push_kv("Storage Class:", st_class.to_string());
    let loc_type = b
        .get("locationType")
        .and_then(|v| v.as_str())
        .unwrap_or("None");
    push_kv("Location Type:", loc_type.to_string());
    let loc = b.get("location").and_then(|v| v.as_str()).unwrap_or("None");
    push_kv("Location Constraint:", loc.to_string());
    let ver = b
        .get("versioning")
        .and_then(|v| v.get("enabled"))
        .and_then(|v| v.as_bool())
        .map(|b| if b { "True" } else { "False" })
        .unwrap_or("None");
    push_kv("Versioning Enabled:", ver.to_string());
    let logging = if b.get("logging").is_some_and(|v| !v.is_null()) {
        "Present"
    } else {
        "None"
    };
    push_kv("Logging Configuration:", logging.to_string());
    let website = if b.get("website").is_some_and(|v| !v.is_null()) {
        "Present"
    } else {
        "None"
    };
    push_kv("Website Configuration:", website.to_string());
    let cors = b
        .get("cors")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()))
        .unwrap_or_else(|| "[]".to_string());
    push_kv("CORS Configuration:", cors);
    let lifecycle = if b.get("lifecycle").is_some_and(|v| !v.is_null()) {
        "Present"
    } else {
        "None"
    };
    push_kv("Lifecycle Configuration:", lifecycle.to_string());
    let req_pays = b
        .get("billing")
        .and_then(|v| v.get("requesterPays"))
        .and_then(|v| v.as_bool())
        .map(|b| if b { "True" } else { "False" })
        .unwrap_or("None");
    push_kv("Requester Pays Enabled:", req_pays.to_string());
    if let Some(lbls) = b
        .get("labels")
        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
    {
        let labels = serde_json::to_string(lbls).unwrap_or_else(|_| "{}".into());
        push_kv("Labels:", labels);
    }
    let kms = b
        .get("encryption")
        .and_then(|v| v.get("defaultKmsKeyName"))
        .and_then(|v| v.as_str())
        .unwrap_or("None");
    push_kv("Default KMS Key:", kms.to_string());
    if let Some(t) = b.get("timeCreated").and_then(|v| v.as_str()) {
        push_kv("Time Created:", format_storage_ls_utc(t));
    }
    if let Some(t) = b.get("updated").and_then(|v| v.as_str()) {
        push_kv("Time Updated:", format_storage_ls_utc(t));
    }
    if let Some(mg) = b.get("metageneration") {
        let ms = mg
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| mg.to_string());
        push_kv("Metageneration:", ms);
    }
    let ubla = b
        .get("iamConfiguration")
        .and_then(|v| v.get("uniformBucketLevelAccess"))
        .and_then(|v| v.get("enabled"))
        .and_then(|v| v.as_bool())
        .map(|b| if b { "True" } else { "False" })
        .unwrap_or("False");
    push_kv("Bucket Policy Only Enabled:", ubla.to_string());
    let pap = b
        .get("iamConfiguration")
        .and_then(|v| v.get("publicAccessPrevention"))
        .and_then(|v| v.as_str())
        .unwrap_or("inherited");
    push_kv("Public Access Prevention:", pap.to_string());
    let acl = b
        .get("acl")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()))
        .unwrap_or_else(|| "[]".to_string());
    push_kv("ACL:", acl);
    if let Some(dacl_v) = b.get("defaultObjectAcl").filter(|v| !v.is_null()) {
        let dacl = serde_json::to_string(dacl_v).unwrap_or_else(|_| "[]".into());
        push_kv("Default ACL:", dacl);
    }
    out
}

fn format_storage_ls_utc(rfc3339: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(rfc3339) {
        dt.with_timezone(&chrono::Utc)
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string()
    } else {
        rfc3339.to_string()
    }
}

fn has_glob_meta(s: &str) -> bool {
    s.contains('*') || s.contains('?') || (s.contains('[') && s.contains(']'))
}

fn storage_ls(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let want_json = args.bool_flag("json");
    let want_long = args.bool_flag("long");
    let want_full = args.bool_flag("full");
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--long", want_long),
            ("--full", want_full),
            ("--json", want_json),
        ],
    )?;
    let want_buckets = args.bool_flag("buckets");
    let want_etag = args.bool_flag("etag");
    let readable_sizes = args.bool_flag("readable-sizes");
    let projection = if want_json || want_full {
        "full"
    } else {
        "noAcl"
    };

    if args.positionals.is_empty() {
        let project = ctx.require_project()?;
        let mut q = vec![
            ("alt", "json"),
            ("maxResults", "1000"),
            ("project", project.as_str()),
            ("projection", projection),
        ];
        if !want_json && !want_full {
            q.push(("fields", "items/name,nextPageToken"));
        }
        let items = crate::api_list_paginated_all(
            ctx,
            "storage",
            STORAGE_V1,
            "storage/v1/b",
            &q,
            "items",
            "pageToken",
        )?;
        if items.is_empty() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "One or more URLs matched no objects.".into(),
            });
        }
        if want_json {
            let entries: Vec<serde_json::Value> = items
                .into_iter()
                .map(|b| {
                    let name = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    json!({
                        "type": "cloud_bucket",
                        "url": format!("gs://{name}/"),
                        "metadata": b,
                    })
                })
                .collect();
            return Ok(CommandOutput::ok(format!(
                "{}\n",
                serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".into())
            )));
        }
        let mut stdout = String::new();
        for b in items {
            if let Some(name) = b.get("name").and_then(|v| v.as_str()) {
                if want_full {
                    stdout.push_str(&format_bucket_full_metadata(name, &b));
                } else {
                    stdout.push_str(&format!("gs://{name}/\n"));
                }
            }
        }
        return Ok(CommandOutput::ok(stdout));
    }

    // Validate all URLs before making any HTTP calls
    let mut parsed_targets = Vec::with_capacity(args.positionals.len());
    let mut has_bucket_wildcard = false;
    for target in &args.positionals {
        let (bucket, prefix_opt) = strip_gs_bucket(ctx, target)?;
        let is_b_wild = has_glob_meta(bucket);
        if is_b_wild {
            has_bucket_wildcard = true;
            parsed_targets.push((
                bucket.to_string(),
                String::new(),
                prefix_opt.map(str::to_string),
                true,
            ));
        } else {
            let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
            parsed_targets.push((
                bucket.to_string(),
                enc_bucket,
                prefix_opt.map(str::to_string),
                false,
            ));
        }
    }

    if want_buckets {
        for (bucket, _, prefix_opt, _) in &parsed_targets {
            if prefix_opt.is_some() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "--buckets only accepts bucket URLs, got: [gs://{bucket}/...]."
                    ),
                });
            }
        }
        let all_project_buckets: Option<Vec<serde_json::Value>> = if has_bucket_wildcard {
            let project = ctx.require_project()?;
            Some(crate::api_list_paginated_all(
                ctx,
                "storage",
                STORAGE_V1,
                "storage/v1/b",
                &[
                    ("alt", "json"),
                    ("maxResults", "1000"),
                    ("project", project.as_str()),
                    ("projection", projection),
                ],
                "items",
                "pageToken",
            )?)
        } else {
            None
        };
        let mut stdout = String::new();
        let mut json_entries: Vec<serde_json::Value> = Vec::new();
        let mut unmatched_b = false;
        for (bucket, enc_bucket, _, is_b_wild) in parsed_targets {
            if is_b_wild {
                let mut matched_any = false;
                if let Some(ref all_b) = all_project_buckets {
                    for b in all_b {
                        if let Some(bname) = b.get("name").and_then(|v| v.as_str())
                            && gcs_glob_match(&bucket, bname)
                        {
                            matched_any = true;
                            if want_json {
                                json_entries.push(json!({
                                    "type": "cloud_bucket",
                                    "url": format!("gs://{bname}/"),
                                    "metadata": b,
                                }));
                            } else if want_full {
                                stdout.push_str(&format_bucket_full_metadata(bname, b));
                            } else {
                                stdout.push_str(&format!("gs://{bname}/\n"));
                            }
                        }
                    }
                }
                if !matched_any {
                    unmatched_b = true;
                }
            } else {
                let val = api_get(
                    ctx,
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{enc_bucket}"),
                    &[("alt", "json"), ("projection", projection)],
                )?;
                let bname = val.get("name").and_then(|v| v.as_str()).unwrap_or(&bucket);
                if want_json {
                    json_entries.push(json!({
                        "type": "cloud_bucket",
                        "url": format!("gs://{bname}/"),
                        "metadata": val,
                    }));
                } else if want_full {
                    stdout.push_str(&format_bucket_full_metadata(bname, &val));
                } else {
                    stdout.push_str(&format!("gs://{bname}/\n"));
                }
            }
        }
        if want_json {
            stdout = format!(
                "{}\n",
                serde_json::to_string_pretty(&json_entries).unwrap_or_else(|_| "[]".into())
            );
        }
        if unmatched_b {
            return Ok(CommandOutput {
                stdout,
                stdout_bytes: None,
                stderr: format!(
                    "ERROR: ({}) One or more URLs matched no objects.\n",
                    ctx.command_dot_path
                ),
                exit_code: 1,
            });
        }
        return Ok(CommandOutput::ok(stdout));
    }

    // Expand bucket wildcards for object listing as well
    let mut unmatched_bucket_wildcard = false;
    let expanded_targets: Vec<(String, String, Option<String>)> = if has_bucket_wildcard {
        let project = ctx.require_project()?;
        let all_b = crate::api_list_paginated_all(
            ctx,
            "storage",
            STORAGE_V1,
            "storage/v1/b",
            &[
                ("alt", "json"),
                ("maxResults", "1000"),
                ("project", project.as_str()),
                ("projection", "noAcl"),
            ],
            "items",
            "pageToken",
        )?;
        let mut exp = Vec::new();
        for (bucket, enc_bucket, prefix_opt, is_b_wild) in parsed_targets {
            if is_b_wild {
                let mut matched_any = false;
                for b in &all_b {
                    if let Some(bname) = b.get("name").and_then(|v| v.as_str())
                        && gcs_glob_match(&bucket, bname)
                    {
                        matched_any = true;
                        let eb = validate_and_encode_bucket(ctx, bname)?;
                        exp.push((bname.to_string(), eb, prefix_opt.clone()));
                    }
                }
                if !matched_any {
                    unmatched_bucket_wildcard = true;
                }
            } else {
                exp.push((bucket, enc_bucket, prefix_opt));
            }
        }
        exp
    } else {
        parsed_targets
            .into_iter()
            .map(|(b, eb, p, _)| (b, eb, p))
            .collect()
    };

    let recursive = args.bool_flag("recursive");
    // Upstream `gcloud storage ls -r` does NOT imply `--all-versions` (`versions=true`); only `--all-versions` does.
    let all_versions = args.bool_flag("all-versions");
    let mut stdout = String::new();
    let mut json_entries: Vec<serde_json::Value> = Vec::new();
    let mut total_objects: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut unmatched = unmatched_bucket_wildcard;
    let has_glob_meta =
        |p: &str| p.contains('*') || p.contains('?') || (p.contains('[') && p.contains(']'));
    for (bucket, enc_bucket, prefix_opt_owned) in expanded_targets {
        let bucket = bucket.as_str();
        let prefix_opt = prefix_opt_owned.as_deref();
        let is_wildcard = prefix_opt.is_some_and(has_glob_meta);
        let has_multi_seg_wild = prefix_opt.is_some_and(|p| {
            p.contains("**")
                || p.find(['*', '?', '['])
                    .is_some_and(|pos| p[pos..].contains('/'))
        });
        let api_prefix = prefix_opt.map(|p| {
            let cut = p.find(['*', '?', '[']).unwrap_or(p.len());
            &p[..cut]
        });
        let list_prefix = |eff_prefix: Option<&str>,
                           filter_pat: Option<&str>,
                           pat_is_wildcard: bool|
         -> Result<(Vec<serde_json::Value>, Vec<String>)> {
            const MAX_LIST_PAGES: usize = 10_000;
            let mut page_token: Option<String> = None;
            let mut seen_tokens: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut out_items: Vec<serde_json::Value> = Vec::new();
            let mut out_prefixes = Vec::new();
            for _page in 0..MAX_LIST_PAGES {
                let mut q = vec![("alt", "json")];
                if !want_long && !want_full && !want_json && !want_etag {
                    if all_versions {
                        q.push((
                            "fields",
                            "prefixes,items/name,items/size,items/generation,items/metageneration,nextPageToken",
                        ));
                    } else {
                        q.push((
                            "fields",
                            "prefixes,items/name,items/size,items/generation,nextPageToken",
                        ));
                    }
                }
                if !has_multi_seg_wild {
                    q.push(("delimiter", "/"));
                    q.push(("includeFoldersAsPrefixes", "True"));
                }
                q.push(("maxResults", "1000"));
                q.push(("projection", projection));
                if all_versions {
                    q.push(("versions", "true"));
                }
                if let Some(p) = eff_prefix.filter(|s| !s.is_empty()) {
                    q.push(("prefix", p));
                }
                if let Some(ref pt) = page_token {
                    q.push(("pageToken", pt.as_str()));
                }
                let val = api_get(
                    ctx,
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{enc_bucket}/o"),
                    &q,
                )?;
                if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                    for obj in items {
                        if let Some(name) = obj.get("name").and_then(|v| v.as_str()) {
                            if let Some(pat) = filter_pat {
                                if pat_is_wildcard {
                                    let matched = gcs_glob_match(pat, name)
                                        || (recursive
                                            && gcs_glob_match(
                                                &format!("{}/**", pat.trim_end_matches('/')),
                                                name,
                                            ));
                                    if !matched {
                                        continue;
                                    }
                                } else if !pat.ends_with('/') {
                                    let dir_prefix = format!("{pat}/");
                                    if name != pat && !name.starts_with(&dir_prefix) {
                                        continue;
                                    }
                                }
                            }
                            out_items.push(obj.clone());
                        }
                    }
                }
                if let Some(prefixes) = val.get("prefixes").and_then(|v| v.as_array()) {
                    for p in prefixes {
                        if let Some(ps) = p.as_str() {
                            if let Some(pat) = filter_pat {
                                if pat_is_wildcard {
                                    let trimmed_p = ps.trim_end_matches('/');
                                    if !gcs_glob_match(pat, ps) && !gcs_glob_match(pat, trimmed_p) {
                                        continue;
                                    }
                                } else if !pat.ends_with('/') {
                                    let dir_prefix = format!("{pat}/");
                                    if ps != dir_prefix && !ps.starts_with(&dir_prefix) {
                                        continue;
                                    }
                                }
                            }
                            out_prefixes.push(format!("gs://{bucket}/{ps}"));
                        }
                    }
                }
                if let Some(next) = val
                    .get("nextPageToken")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    && seen_tokens.insert(next.to_string())
                {
                    page_token = Some(next.to_string());
                } else {
                    break;
                }
            }
            Ok((out_items, out_prefixes))
        };
        let (mut items_out, mut prefixes_out) = list_prefix(api_prefix, prefix_opt, is_wildcard)?;
        let mut recursive_sections: Vec<(String, Vec<serde_json::Value>)> = Vec::new();
        if recursive {
            let root_hdr = match prefix_opt {
                None => format!("gs://{bucket}/:"),
                Some(p) if !is_wildcard && p.ends_with('/') => format!("gs://{bucket}/{p}:"),
                Some(_) => String::new(),
            };
            if !root_hdr.is_empty() || !items_out.is_empty() {
                recursive_sections.push((root_hdr, std::mem::take(&mut items_out)));
            }
            let mut pending: std::collections::VecDeque<String> = prefixes_out
                .drain(..)
                .filter_map(|p| {
                    p.strip_prefix(&format!("gs://{bucket}/"))
                        .map(|s| s.to_string())
                })
                .collect();
            let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
            while let Some(sub_pref) = pending.pop_front() {
                if !visited.insert(sub_pref.clone()) {
                    continue;
                }
                let (sub_items, sub_prefixes) =
                    list_prefix(Some(&sub_pref), Some(&sub_pref), false)?;
                recursive_sections.push((format!("gs://{bucket}/{sub_pref}:"), sub_items));
                for sp in sub_prefixes {
                    if let Some(rel) = sp.strip_prefix(&format!("gs://{bucket}/")) {
                        pending.push_back(rel.to_string());
                    }
                }
            }
            if want_json {
                for (_, sec_items) in recursive_sections.drain(..) {
                    items_out.extend(sec_items);
                }
            }
        } else if !is_wildcard
            && let Some(pat) = prefix_opt.filter(|p| !p.is_empty() && !p.ends_with('/'))
            && items_out.is_empty()
            && prefixes_out.len() == 1
            && prefixes_out[0] == format!("gs://{bucket}/{pat}/")
        {
            let dir_pref = format!("{pat}/");
            let (sub_items, sub_prefixes) = list_prefix(Some(&dir_pref), Some(&dir_pref), false)?;
            items_out = sub_items;
            prefixes_out = sub_prefixes;
        }
        let rec_has_any = recursive_sections.iter().any(|(_, v)| !v.is_empty());
        if items_out.is_empty() && prefixes_out.is_empty() && !rec_has_any && prefix_opt.is_some() {
            unmatched = true;
        }
        let sections_to_render: Vec<(Option<String>, Vec<serde_json::Value>)> =
            if recursive && !want_json {
                recursive_sections
                    .into_iter()
                    .map(|(h, v)| {
                        let opt_h = if h.is_empty() { None } else { Some(h) };
                        (opt_h, v)
                    })
                    .collect()
            } else {
                vec![(None, items_out)]
            };
        for (sec_idx, (sec_hdr, sec_items)) in sections_to_render.into_iter().enumerate() {
            if let Some(hdr) = sec_hdr {
                if sec_idx > 0 || !stdout.is_empty() {
                    stdout.push('\n');
                }
                stdout.push_str(&hdr);
                stdout.push('\n');
            }
            for obj in sec_items {
                let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let gen_s = obj.get("generation").and_then(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                });
                let url = if all_versions && let Some(ref g) = gen_s {
                    format!("gs://{bucket}/{name}#{g}")
                } else {
                    format!("gs://{bucket}/{name}")
                };
                let size = obj
                    .get("size")
                    .and_then(parse_i64_field)
                    .unwrap_or(0)
                    .max(0) as u64;
                total_objects += 1;
                total_bytes += size;
                if want_json {
                    json_entries.push(json!({
                        "type": "cloud_object",
                        "url": url,
                        "metadata": obj,
                    }));
                } else if want_full {
                    stdout.push_str(&format!("{url}:\n"));
                    if let Some(t) = obj.get("timeCreated").and_then(|v| v.as_str()) {
                        let ts = format_storage_ls_utc(t);
                        stdout.push_str(&format!("  {:<29}{ts}\n", "Creation Time:"));
                    }
                    if let Some(t) = obj.get("updated").and_then(|v| v.as_str()) {
                        let ts = format_storage_ls_utc(t);
                        stdout.push_str(&format!("  {:<29}{ts}\n", "Update Time:"));
                    }
                    if let Some(sc) = obj.get("storageClass").and_then(|v| v.as_str()) {
                        stdout.push_str(&format!("  {:<29}{sc}\n", "Storage Class:"));
                    }
                    stdout.push_str(&format!("  {:<29}{size}\n", "Content-Length:"));
                    if let Some(ct) = obj.get("contentType").and_then(|v| v.as_str()) {
                        stdout.push_str(&format!("  {:<29}{ct}\n", "Content-Type:"));
                    }
                    if let Some(c) = obj.get("crc32c").and_then(|v| v.as_str()) {
                        stdout.push_str(&format!("  {:<29}{c}\n", "Hash (CRC32C):"));
                    }
                    if let Some(m) = obj.get("md5Hash").and_then(|v| v.as_str()) {
                        stdout.push_str(&format!("  {:<29}{m}\n", "Hash (MD5):"));
                    }
                    if let Some(e) = obj.get("etag").and_then(|v| v.as_str()) {
                        stdout.push_str(&format!("  {:<29}{e}\n", "ETag:"));
                    }
                    if let Some(ref g) = gen_s {
                        stdout.push_str(&format!("  {:<29}{g}\n", "Generation:"));
                    }
                    if let Some(mg) = obj.get("metageneration") {
                        let ms = mg
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| mg.to_string());
                        stdout.push_str(&format!("  {:<29}{ms}\n", "Metageneration:"));
                    }
                    let acl_s = obj
                        .get("acl")
                        .filter(|v| !v.is_null())
                        .map(|acl| serde_json::to_string(acl).unwrap_or_else(|_| "[]".into()))
                        .unwrap_or_else(|| "[]".to_string());
                    stdout.push_str(&format!("  {:<29}{acl_s}\n", "ACL:"));
                } else if want_long {
                    let ts = obj
                        .get("timeCreated")
                        .or_else(|| obj.get("updated"))
                        .and_then(|v| v.as_str())
                        .map(format_storage_ls_utc)
                        .unwrap_or_default();
                    let size_str = if readable_sizes {
                        format_readable_size(size)
                    } else {
                        size.to_string()
                    };
                    let mut line = format!("{size_str:>10}  {ts}  {url}");
                    if all_versions && let Some(mg) = obj.get("metageneration") {
                        let ms = mg
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| mg.to_string());
                        line.push_str(&format!("  metageneration={ms}"));
                    }
                    if want_etag {
                        let etag = obj.get("etag").and_then(|v| v.as_str()).unwrap_or("");
                        line.push_str(&format!("  etag={etag}"));
                    }
                    line.push('\n');
                    stdout.push_str(&line);
                } else if want_etag {
                    let etag = obj.get("etag").and_then(|v| v.as_str()).unwrap_or("");
                    stdout.push_str(&format!("{url}  etag={etag}\n"));
                } else {
                    stdout.push_str(&format!("{url}\n"));
                }
            }
        }
        for pref_url in prefixes_out {
            if want_json {
                json_entries.push(json!({
                    "type": "prefix",
                    "url": pref_url,
                }));
            } else {
                stdout.push_str(&format!("{pref_url}\n"));
            }
        }
    }
    if want_json {
        stdout = format!(
            "{}\n",
            serde_json::to_string_pretty(&json_entries).unwrap_or_else(|_| "[]".into())
        );
    } else if (want_long || want_full) && !unmatched {
        let total_human = format_readable_size(total_bytes);
        stdout.push_str(&format!(
            "TOTAL: {total_objects} objects, {total_bytes} bytes ({total_human})\n"
        ));
    }
    if unmatched {
        return Ok(CommandOutput {
            stdout,
            stdout_bytes: None,
            stderr: format!(
                "ERROR: ({}) One or more URLs matched no objects.\n",
                ctx.command_dot_path
            ),
            exit_code: 1,
        });
    }
    Ok(CommandOutput::ok(stdout))
}

fn format_gcs_timestamp(rfc3339: &str) -> String {
    // Upstream `command_lib/storage/resources/resource_util.py:get_formatted_string_from_datetime_object`:
    // `datetime_object.strftime('%Y-%m-%dT%H:%M:%S%z')` preserves the parsed offset
    // (`+0000` for UTC `Z` from live GCS, `-0800` for local-offset timestamps from emulators).
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(rfc3339) {
        dt.format("%Y-%m-%dT%H:%M:%S%z").to_string()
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

fn buckets_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw_mode = args.bool_flag("raw");
    let maybe_xform = |b: serde_json::Value| {
        if raw_mode {
            b
        } else {
            transform_bucket_display(&b)
        }
    };
    let items: Vec<serde_json::Value> = if args.positionals.is_empty() {
        let project = ctx.require_project()?;
        api_list_paginated(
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
        .map(maybe_xform)
        .collect()
    } else {
        // Validate URLs first so invalid object URLs fail before making HTTP calls
        let mut parsed_targets = Vec::with_capacity(args.positionals.len());
        let mut has_wildcard = false;
        for raw in &args.positionals {
            let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
            if obj.is_some() {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "URLS".into(),
                    message: format!("Expected cloud bucket URL, got: [{raw}]"),
                });
            }
            let is_wild = has_glob_meta(bucket);
            if is_wild {
                has_wildcard = true;
            } else {
                let _ = validate_and_encode_bucket(ctx, bucket)?;
            }
            parsed_targets.push((bucket, is_wild));
        }
        let all_project_buckets: Option<Vec<serde_json::Value>> = if has_wildcard {
            let project = ctx.require_project()?;
            Some(crate::api_list_paginated_all(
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
            )?)
        } else {
            None
        };
        let mut out = Vec::new();
        for (bucket, is_wild) in parsed_targets {
            if is_wild {
                if let Some(ref all_b) = all_project_buckets {
                    for b in all_b {
                        if let Some(name) = b.get("name").and_then(|v| v.as_str())
                            && gcs_glob_match(bucket, name)
                        {
                            out.push(maybe_xform(b.clone()));
                        }
                    }
                }
            } else {
                let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
                let val = api_get(
                    ctx,
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{enc_bucket}"),
                    &[("alt", "json"), ("projection", "full")],
                )?;
                out.push(maybe_xform(val));
            }
        }
        out
    };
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
    let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
    if obj.is_some() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: format!("Expected cloud bucket URL, got: [{raw}]"),
        });
    }
    let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
    let val = api_get(
        ctx,
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{enc_bucket}"),
        &[("alt", "json"), ("projection", "full")],
    )?;
    let display = if args.bool_flag("raw") {
        val
    } else {
        transform_bucket_display(&val)
    };
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&display, &opts)))
}

fn buckets_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Must be specified.".into(),
        });
    }
    let mut bucket_names = Vec::with_capacity(args.positionals.len());
    for raw in &args.positionals {
        let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
        if obj.is_some() {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "URL".into(),
                message: format!("Expected cloud bucket URL, got: [{raw}]"),
            });
        }
        let _ = validate_and_encode_bucket(ctx, bucket)?;
        bucket_names.push(bucket);
    }
    let project = ctx.require_project()?;
    let mut iam_cfg = serde_json::Map::new();
    if args.has_flag("uniform-bucket-level-access")
        || args.has_flag("no-uniform-bucket-level-access")
    {
        iam_cfg.insert(
            "uniformBucketLevelAccess".into(),
            json!({"enabled": args.bool_flag("uniform-bucket-level-access")}),
        );
    }
    if args.has_flag("public-access-prevention")
        || args.has_flag("no-public-access-prevention")
        || args.has_flag("pap")
        || args.has_flag("no-pap")
    {
        let pap_val = match args
            .flag("public-access-prevention")
            .or_else(|| args.flag("pap"))
        {
            Some(v) if v.eq_ignore_ascii_case("enforced") => "enforced",
            Some(v) if v.eq_ignore_ascii_case("inherited") => "inherited",
            _ => {
                if args.bool_flag("public-access-prevention") || args.bool_flag("pap") {
                    "enforced"
                } else {
                    "inherited"
                }
            }
        };
        iam_cfg.insert("publicAccessPrevention".into(), json!(pap_val));
    }
    let mut stderr = String::new();
    for bucket in bucket_names {
        let mut body = serde_json::Map::new();
        body.insert("name".into(), json!(bucket));
        if let Some(loc) = args.flag("location") {
            body.insert("location".into(), json!(loc));
        }
        if let Some(sc) = args.flag("default-storage-class") {
            body.insert("storageClass".into(), json!(sc));
        }
        if let Some(kms) = args.flag("default-encryption-key") {
            body.insert("encryption".into(), json!({ "defaultKmsKeyName": kms }));
        }
        if let Some(rp_raw) = args.flag("retention-period") {
            let secs = gcloud_core::parse_duration_seconds(rp_raw, "s").map_err(|msg| {
                GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--retention-period".into(),
                    message: msg,
                }
            })?;
            body.insert(
                "retentionPolicy".into(),
                json!({ "retentionPeriod": (secs.round() as i64).to_string() }),
            );
        }
        if let Some(place_raw) = args.flag("placement") {
            let locs: Vec<&str> = place_raw
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            if !locs.is_empty() {
                body.insert(
                    "customPlacementConfig".into(),
                    json!({ "dataLocations": locs }),
                );
            }
        }
        if let Some(rpo) = args.flag("recovery-point-objective") {
            body.insert("rpo".into(), json!(rpo));
        }
        if args.has_flag("enable-autoclass") || args.has_flag("no-enable-autoclass") {
            body.insert(
                "autoclass".into(),
                json!({ "enabled": args.bool_flag("enable-autoclass") }),
            );
        }
        if let Some(sd_raw) = args.flag("soft-delete-duration") {
            let secs = gcloud_core::parse_duration_seconds(sd_raw, "s").map_err(|msg| {
                GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--soft-delete-duration".into(),
                    message: msg,
                }
            })?;
            if !secs.is_finite() || secs < 0.0 {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--soft-delete-duration".into(),
                    message: format!(
                        "value must be greater than or equal to 0; received: {sd_raw}"
                    ),
                });
            }
            body.insert(
                "softDeletePolicy".into(),
                json!({ "retentionDurationSeconds": (secs.round() as i64).to_string() }),
            );
        }
        let mut labels_map = serde_json::Map::new();
        for raw_lbl in args.flag_values("labels") {
            for (k, v) in crate::parse_dict_flag(ctx, "--labels", &raw_lbl)? {
                labels_map.insert(k, json!(v));
            }
        }
        if !labels_map.is_empty() {
            body.insert("labels".into(), serde_json::Value::Object(labels_map));
        }
        if args.bool_flag("enable-hierarchical-namespace") {
            body.insert("hierarchicalNamespace".into(), json!({ "enabled": true }));
        }
        if !iam_cfg.is_empty() {
            body.insert(
                "iamConfiguration".into(),
                serde_json::Value::Object(iam_cfg.clone()),
            );
        }
        let mut create_q: Vec<(&str, &str)> = vec![("alt", "json")];
        if args.bool_flag("enable-per-object-retention") {
            create_q.push(("enableObjectRetention", "True"));
        }
        create_q.push(("project", project.as_str()));
        if args.bool_flag("enable-per-object-retention") {
            create_q.push(("projection", "noAcl"));
        }
        let _ = api_mutate(
            ctx,
            "POST",
            "storage",
            STORAGE_V1,
            "storage/v1/b",
            &create_q,
            Some(&serde_json::Value::Object(body)),
        )?;
        if ctx.user_output_enabled() {
            stderr.push_str(&format!("Creating gs://{bucket}/...\n"));
        }
    }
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
        let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
        if obj.is_some() {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "URLS".into(),
                message: format!("Expected a bucket URL (gs://bucket), got object URL [{raw}]."),
            });
        }
        let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
        let _ = api_mutate(
            ctx,
            "DELETE",
            "storage",
            STORAGE_V1,
            &format!("storage/v1/b/{enc_bucket}"),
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
        let (bucket, prefix_opt) = strip_gs_bucket(ctx, raw)?;
        // Match Python `gcloud storage objects list`:
        // - `gs://bucket` or `gs://bucket/` lists top-level objects (delimiter=/)
        // - `gs://bucket/**` lists all objects recursively (no delimiter)
        // - `gs://bucket/prefix*.json` filters results by the full glob pattern
        let (effective_prefix, recursive, exact_match, glob_pat) = match prefix_opt {
            None => (None, false, None, None),
            Some(p) => {
                if p.contains("**") {
                    let pre = &p[..p.find(['*', '?', '[']).unwrap_or(p.len())];
                    (
                        if pre.is_empty() { None } else { Some(pre) },
                        true,
                        None,
                        Some(p),
                    )
                } else if has_glob_meta(p) {
                    let wild_pos = p.find(['*', '?', '[']).unwrap_or(p.len());
                    let pre = &p[..wild_pos];
                    let has_slash_after_wild = p[wild_pos..].contains('/');
                    (
                        if pre.is_empty() { None } else { Some(pre) },
                        has_slash_after_wild,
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
        let mut q = vec![
            ("alt", "json"),
            ("maxResults", "1000"),
            ("projection", "full"),
            ("versions", "True"),
        ];
        if !recursive {
            q.push(("delimiter", "/"));
        }
        if let Some(p) = effective_prefix {
            q.push(("prefix", p));
        }
        let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
        let items = if exact_match.is_some() || glob_pat.is_some() {
            crate::api_list_paginated_all(
                ctx,
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{enc_bucket}/o"),
                &q,
                "items",
                "pageToken",
            )?
        } else {
            api_list_paginated(
                ctx,
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{enc_bucket}/o"),
                &q,
                "items",
                "pageToken",
            )?
        };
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
            if args.bool_flag("raw") {
                all_items.push(obj);
            } else {
                all_items.push(transform_object_display(&obj));
            }
        }
    }
    Ok(format_list_output(ctx, all_items, "yaml"))
}

fn split_object_generation(obj: &str) -> (&str, Option<&str>) {
    if let Some((path, gen_str)) = obj.rsplit_once('#')
        && !gen_str.is_empty()
        && gen_str.chars().all(|c| c.is_ascii_digit())
    {
        return (path, Some(gen_str));
    }
    (obj, None)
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
    let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
    let obj = obj.ok_or_else(|| GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: "URL".into(),
        message: "Object URL must include object name (gs://bucket/object).".into(),
    })?;
    let (obj_name, generation) = split_object_generation(obj);
    let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
    let enc_obj = validate_and_encode_object(ctx, obj_name)?;
    let mut q = vec![("alt", "json"), ("projection", "full")];
    if let Some(g) = generation {
        q.push(("generation", g));
    }
    let val = api_get(
        ctx,
        "storage",
        STORAGE_V1,
        &format!("storage/v1/b/{enc_bucket}/o/{enc_obj}"),
        &q,
    )?;
    let display = if args.bool_flag("raw") {
        val
    } else {
        transform_object_display(&val)
    };
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&display, &opts)))
}

fn validate_byte_range(ctx: &RuntimeContext, raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    // Upstream `gcloud storage cat -r` rejects explicit `bytes=` prefix with exit 2.
    if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("bytes=") {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "-r/--range".into(),
            message: format!(
                "Expected a non-negative integer value or a range of such values, got: '{raw}'."
            ),
        });
    }
    if trimmed == "-" {
        return Ok("bytes=0-".to_string());
    }
    if let Some((left, right)) = trimmed.split_once('-') {
        let ok = match (left.is_empty(), right.is_empty()) {
            (true, true) => false,
            (true, false) => right.parse::<u64>().is_ok(),
            (false, true) => left.parse::<u64>().is_ok(),
            (false, false) => match (left.parse::<u64>(), right.parse::<u64>()) {
                (Ok(a), Ok(b)) => a <= b,
                _ => false,
            },
        };
        if !ok {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "-r/--range".into(),
                message: format!(
                    "Expected a non-negative integer value or a range of such values, got: '{raw}'."
                ),
            });
        }
        return Ok(format!("bytes={trimmed}"));
    }
    if let Ok(start) = trimmed.parse::<u64>() {
        return Ok(format!("bytes={start}-"));
    }
    Err(GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: "-r/--range".into(),
        message: format!(
            "Expected a non-negative integer value or a range of such values, got: '{raw}'."
        ),
    })
}

fn storage_cat(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Must be specified.".into(),
        });
    }
    let mut hdr_map = indexmap::IndexMap::new();
    for raw_ah in args.flag_values("additional-headers") {
        for (k, v) in crate::parse_dict_flag(ctx, "--additional-headers", &raw_ah)? {
            hdr_map.insert(k, v);
        }
    }
    if let Some(r) = args.flag("range") {
        let valid_range = validate_byte_range(ctx, r)?;
        hdr_map.insert("Range".to_string(), valid_range);
    }
    let extra_headers = if hdr_map.is_empty() {
        None
    } else {
        Some(hdr_map)
    };
    enum CatTarget {
        Direct {
            raw: String,
            rel_path: String,
            generation: Option<String>,
        },
        Wildcard {
            bucket: String,
            enc_bucket: String,
            pattern: String,
        },
    }
    let mut planned = Vec::with_capacity(args.positionals.len());
    for raw in &args.positionals {
        let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
        let obj = obj.ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URL".into(),
            message: "Object URL must include object name.".into(),
        })?;
        let (obj_name, generation) = split_object_generation(obj);
        let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
        if has_glob_meta(obj_name) {
            planned.push(CatTarget::Wildcard {
                bucket: bucket.to_string(),
                enc_bucket,
                pattern: obj_name.to_string(),
            });
        } else {
            let enc_obj = validate_and_encode_object(ctx, obj_name)?;
            let rel_path = format!("storage/v1/b/{enc_bucket}/o/{enc_obj}");
            crate::validate_api_path(&ctx.command_dot_path, &rel_path)?;
            planned.push(CatTarget::Direct {
                raw: raw.clone(),
                rel_path,
                generation: generation.map(str::to_string),
            });
        }
    }
    let mut targets: Vec<(String, String, Option<String>)> = Vec::new();
    for item in planned {
        match item {
            CatTarget::Direct {
                raw,
                rel_path,
                generation,
            } => targets.push((raw, rel_path, generation)),
            CatTarget::Wildcard {
                bucket,
                enc_bucket,
                pattern,
            } => {
                let wild_idx = pattern.find(['*', '?', '[']).unwrap_or(pattern.len());
                let pre = &pattern[..wild_idx];
                let recursive = pattern.contains("**") || pattern[wild_idx..].contains('/');
                let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                if !recursive {
                    q.push(("delimiter", "/"));
                }
                if !pre.is_empty() {
                    q.push(("prefix", pre));
                }
                let listed = crate::api_list_paginated_all(
                    ctx,
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{enc_bucket}/o"),
                    &q,
                    "items",
                    "pageToken",
                )?;
                let mut matched = 0usize;
                for o in listed {
                    if let Some(name) = o.get("name").and_then(|v| v.as_str())
                        && gcs_glob_match(&pattern, name)
                    {
                        let enc_obj = validate_and_encode_object(ctx, name)?;
                        let rel_path = format!("storage/v1/b/{enc_bucket}/o/{enc_obj}");
                        targets.push((format!("gs://{bucket}/{name}"), rel_path, None));
                        matched += 1;
                    }
                }
                if matched == 0 {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "The following URLs matched no objects or files:\ngs://{bucket}/{pattern}"
                        ),
                    });
                }
            }
        }
    }
    let display_url = args.bool_flag("display-url");
    let http = HttpClient::from_context(ctx)?;
    let token = AuthManager::get_access_token(ctx, &http)?;
    let base = ctx.try_resolve_api_base_url("storage", STORAGE_V1)?;
    let mut out_bytes: Vec<u8> = Vec::new();
    let mut stderr = String::new();
    for (raw, rel_path, generation) in targets {
        let mut q = vec![("alt", "media")];
        if let Some(ref g) = generation {
            q.push(("generation", g.as_str()));
        }
        let qs = build_query_string(&q);
        let joined = crate::join_api_url(&base, &rel_path);
        let url = format!("{joined}?{qs}");
        let resp =
            http.api_request(ctx, "GET", &url, Some(&token), None, extra_headers.as_ref())?;
        if !resp.is_success() {
            return Err(format_api_error(&ctx.command_dot_path, &resp));
        }
        if display_url {
            stderr.push_str(&format!("==> {raw} <==\n"));
        }
        out_bytes.extend_from_slice(&resp.body);
    }
    Ok(CommandOutput {
        stdout: String::new(),
        stdout_bytes: Some(out_bytes),
        stderr,
        exit_code: 0,
    })
}

fn gcs_glob_match(pat: &str, text: &str) -> bool {
    fn match_char_class(p: &[char], start: usize, ch: char) -> Option<(bool, usize)> {
        // `p[start]` is '['; find closing ']' (a leading ']' or '[!]' is literal).
        let mut idx = start + 1;
        if idx >= p.len() {
            return None;
        }
        let negate = if p[idx] == '!' || p[idx] == '^' {
            idx += 1;
            true
        } else {
            false
        };
        let mut matched = false;
        let first_idx = idx;
        while idx < p.len() {
            if p[idx] == ']' && idx > first_idx {
                let final_match = if negate { !matched } else { matched };
                return Some((final_match && ch != '/', idx + 1));
            }
            if idx + 2 < p.len() && p[idx + 1] == '-' && p[idx + 2] != ']' {
                if ch >= p[idx] && ch <= p[idx + 2] {
                    matched = true;
                }
                idx += 3;
            } else {
                if ch == p[idx] {
                    matched = true;
                }
                idx += 1;
            }
        }
        None
    }
    fn rec(
        p: &[char],
        t: &[char],
        memo: &mut Vec<Vec<Option<bool>>>,
        pi: usize,
        ti: usize,
    ) -> bool {
        if let Some(cached) = memo[pi][ti] {
            return cached;
        }
        let res = if pi == p.len() {
            ti == t.len()
        } else if p[pi] == '*' {
            // `**` matches any sequence including `/`; single `*` matches any sequence EXCEPT `/`
            let is_double = pi + 1 < p.len() && p[pi + 1] == '*';
            if is_double {
                let mut next_pi = pi + 2;
                while next_pi < p.len() && p[next_pi] == '*' {
                    next_pi += 1;
                }
                rec(p, t, memo, next_pi, ti) || (ti < t.len() && rec(p, t, memo, pi, ti + 1))
            } else {
                rec(p, t, memo, pi + 1, ti)
                    || (ti < t.len() && t[ti] != '/' && rec(p, t, memo, pi, ti + 1))
            }
        } else if p[pi] == '[' && ti < t.len() {
            if let Some((ok, next_pi)) = match_char_class(p, pi, t[ti]) {
                ok && rec(p, t, memo, next_pi, ti + 1)
            } else {
                t[ti] == '[' && rec(p, t, memo, pi + 1, ti + 1)
            }
        } else if ti < t.len() && ((p[pi] == '?' && t[ti] != '/') || p[pi] == t[ti]) {
            rec(p, t, memo, pi + 1, ti + 1)
        } else {
            false
        };
        memo[pi][ti] = Some(res);
        res
    }
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut memo = vec![vec![None; t.len() + 1]; p.len() + 1];
    rec(&p, &t, &mut memo, 0, 0)
}

fn storage_rm(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let read_from_stdin = args.bool_flag("read-paths-from-stdin");
    if read_from_stdin && !args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--read-paths-from-stdin".into(),
            message: "Cannot specify both positional URLS and --read-paths-from-stdin (-I).".into(),
        });
    }
    let mut urls: Vec<String> = args.positionals.clone();
    if read_from_stdin {
        use std::io::Read;
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Failed to read URLs from stdin: {e}"),
            })?;
        for line in buf.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                urls.push(trimmed.to_string());
            }
        }
    }
    if urls.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "URLS".into(),
            message: "Must be specified.".into(),
        });
    }
    let recursive = args.bool_flag("recursive");
    // Upstream `gcloud storage rm -r` implies `--all-versions` so versioned objects & buckets delete cleanly
    let all_versions = args.bool_flag("all-versions") || recursive;
    let continue_on_error = args.bool_flag("continue-on-error");
    let mut stderr = String::new();
    let mut had_error = false;
    for raw in &urls {
        let (bucket, obj) = strip_gs_bucket(ctx, raw)?;
        let enc_bucket = validate_and_encode_bucket(ctx, bucket)?;
        // Never delete a bare bucket or trailing-slash directory prefix without --recursive
        if obj.is_none() && !recursive {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Cannot delete bucket [gs://{bucket}/] without --recursive. Use --recursive or `gcloud storage buckets delete`."
                ),
            });
        }
        if let Some(o) = obj
            && o.ends_with('/')
            && !recursive
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Cannot delete directory prefix [gs://{bucket}/{o}] without --recursive."
                ),
            });
        }
        let is_wildcard = obj.is_some_and(|o| {
            o.contains('*') || o.contains('?') || (o.contains('[') && o.contains(']'))
        });
        let has_double_star = obj.is_some_and(|o| o.contains("**"));
        let has_multi_seg_wild = obj.is_some_and(|o| {
            o.find(['*', '?', '['])
                .is_some_and(|pos| o[pos..].contains('/'))
        });
        if recursive || all_versions || is_wildcard {
            let (obj_no_gen, explicit_gen) = match obj {
                Some(o) => {
                    let (n, g) = split_object_generation(o);
                    (Some(n), g)
                }
                None => (None, None),
            };
            let prefix_clean = obj_no_gen.map(|o| {
                let cut = o.find(['*', '?', '[']).unwrap_or(o.len());
                &o[..cut]
            });
            let mut q = vec![("alt", "json"), ("projection", "noAcl")];
            if all_versions || explicit_gen.is_some() {
                q.push(("versions", "true"));
            }
            if !recursive && !has_double_star && !has_multi_seg_wild {
                q.push(("delimiter", "/"));
            }
            if let Some(p) = prefix_clean.filter(|s| !s.is_empty()) {
                q.push(("prefix", p));
            }
            let items = match crate::api_list_paginated_all(
                ctx,
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{enc_bucket}/o"),
                &q,
                "items",
                "pageToken",
            ) {
                Ok(v) => v,
                Err(e) if continue_on_error => {
                    had_error = true;
                    stderr.push_str(&format!("{e}\n"));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let mut matched_count = 0usize;
            for item in items {
                let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let item_gen = item.get("generation").and_then(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                });
                if let Some(eg) = explicit_gen
                    && item_gen.as_deref() != Some(eg)
                {
                    continue;
                }
                if is_wildcard && let Some(pat) = obj_no_gen {
                    let matched = if recursive {
                        let rec_pat = format!("{}/**", pat.trim_end_matches('/'));
                        gcs_glob_match(pat, name) || gcs_glob_match(&rec_pat, name)
                    } else {
                        gcs_glob_match(pat, name)
                    };
                    if !matched {
                        continue;
                    }
                }
                if !is_wildcard && let Some(target) = obj_no_gen.filter(|o| !o.ends_with('/')) {
                    if recursive {
                        // Never delete sibling prefixes (e.g. `rm -r gs://b/dir` must NOT delete `dir2/keep.txt`)
                        let dir_prefix = format!("{target}/");
                        if name != target && !name.starts_with(&dir_prefix) {
                            continue;
                        }
                    } else if name != target {
                        continue;
                    }
                }
                matched_count += 1;
                let enc_obj = validate_and_encode_object(ctx, name)?;
                let gen_str = if all_versions || explicit_gen.is_some() {
                    item_gen
                } else {
                    None
                };
                let mut dq = vec![("alt", "json")];
                if let Some(ref g) = gen_str {
                    dq.push(("generation", g.as_str()));
                }
                match api_mutate(
                    ctx,
                    "DELETE",
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{enc_bucket}/o/{enc_obj}"),
                    &dq,
                    None,
                ) {
                    Ok(_) => {
                        if ctx.user_output_enabled() {
                            if let Some(ref g) = gen_str {
                                stderr.push_str(&format!("Removing gs://{bucket}/{name}#{g}...\n"));
                            } else {
                                stderr.push_str(&format!("Removing gs://{bucket}/{name}...\n"));
                            }
                        }
                    }
                    Err(e) if continue_on_error => {
                        had_error = true;
                        stderr.push_str(&format!("{e}\n"));
                    }
                    Err(e) => return Err(e),
                }
            }
            if obj.is_none() && recursive {
                matched_count += 1;
                match api_mutate(
                    ctx,
                    "DELETE",
                    "storage",
                    STORAGE_V1,
                    &format!("storage/v1/b/{enc_bucket}"),
                    &[("alt", "json")],
                    None,
                ) {
                    Ok(_) => {
                        if ctx.user_output_enabled() {
                            stderr.push_str(&format!("Removing gs://{bucket}/...\n"));
                        }
                    }
                    Err(e) if continue_on_error => {
                        had_error = true;
                        stderr.push_str(&format!("{e}\n"));
                    }
                    Err(e) => return Err(e),
                }
            }
            if matched_count == 0 {
                let err = GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("The following URLs matched no objects or files:\n-{raw}"),
                };
                if continue_on_error {
                    had_error = true;
                    stderr.push_str(&format!("{err}\n"));
                } else {
                    return Err(err);
                }
            }
        } else if let Some(o) = obj {
            let (obj_name, generation) = split_object_generation(o);
            let enc_obj = validate_and_encode_object(ctx, obj_name)?;
            let mut dq = vec![("alt", "json")];
            if let Some(g) = generation {
                dq.push(("generation", g));
            }
            match api_mutate(
                ctx,
                "DELETE",
                "storage",
                STORAGE_V1,
                &format!("storage/v1/b/{enc_bucket}/o/{enc_obj}"),
                &dq,
                None,
            ) {
                Ok(_) => {
                    if ctx.user_output_enabled() {
                        stderr.push_str(&format!("Removing gs://{bucket}/{o}...\n"));
                    }
                }
                Err(e) if continue_on_error => {
                    had_error = true;
                    stderr.push_str(&format!("{e}\n"));
                }
                Err(e) => return Err(e),
            }
        } else {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Cannot delete bucket [gs://{bucket}/] without --recursive. Use --recursive or `gcloud storage buckets delete`."
                ),
            });
        }
    }
    if had_error {
        return Ok(CommandOutput {
            stdout: String::new(),
            stdout_bytes: None,
            stderr,
            exit_code: 1,
        });
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}
