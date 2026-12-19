use crate::crc32c::{crc32c, crc32c_base64};
use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest, build_query_string, format_api_error};
use indexmap::IndexMap;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::io::Write;

const STORAGE_BASE: &str = "https://storage.googleapis.com/";

const GCS_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Native Rust `gsutil` CLI plugin.
pub fn run_gsutil(args: &[String]) -> i32 {
    // Strip leading global gsutil flags (`-q`, `-m`, `-D`, `-o key=val`, `-h Header:Val`, `-u proj`, `-i sa`)
    let mut sub_args: Vec<String> = Vec::new();
    let mut i = 0;
    let mut seen_sub = false;
    while i < args.len() {
        let a = &args[i];
        if !seen_sub && a.starts_with('-') && a != "--help" {
            if matches!(a.as_str(), "-o" | "-u" | "-i" | "-h") && i + 1 < args.len() {
                i += 2;
                continue;
            }
            if a == "-h" {
                // Bare `gsutil -h` with no value -> help
                sub_args.push("help".to_string());
                seen_sub = true;
                i += 1;
                continue;
            }
            i += 1;
            continue;
        }
        seen_sub = true;
        sub_args.push(a.clone());
        i += 1;
    }
    let sub = sub_args.first().map(|s| s.as_str()).unwrap_or("help");
    let ctx = RuntimeContext::new(GlobalFlags::default(), format!("gsutil.{sub}"));
    match execute_gsutil(&ctx, &sub_args) {
        Ok(bytes) => {
            let _ = std::io::stdout().write_all(&bytes);
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn join_gcs_url(base: &str, path: &str) -> String {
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

fn split_obj_gen(obj: &str) -> (&str, Option<&str>) {
    if let Some((path, g)) = obj.rsplit_once('#')
        && !g.is_empty()
        && g.chars().all(|c| c.is_ascii_digit())
    {
        return (path, Some(g));
    }
    (obj, None)
}

fn strip_gs_preserve_slash(raw: &str) -> (&str, Option<&str>) {
    let t = raw.strip_prefix("gs://").unwrap_or(raw);
    if let Some((b, o)) = t.split_once('/') {
        if o.is_empty() {
            (b, None)
        } else {
            (b, Some(o))
        }
    } else {
        (t, None)
    }
}

fn collect_positionals_skipping_flags<'a>(
    args: &'a [String],
    value_flags: &[&str],
) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            for rest in &args[i + 1..] {
                out.push(rest.as_str());
            }
            break;
        }
        if value_flags.contains(&a) {
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        out.push(a);
        i += 1;
    }
    out
}

fn resolve_storage_base(ctx: &RuntimeContext) -> String {
    if let Ok(emu) = std::env::var("STORAGE_EMULATOR_HOST")
        && !emu.is_empty()
    {
        let u = if emu.starts_with("http://") || emu.starts_with("https://") {
            emu
        } else {
            format!("http://{emu}")
        };
        return if u.ends_with('/') { u } else { format!("{u}/") };
    }
    ctx.resolve_api_base_url("storage", STORAGE_BASE)
}

fn execute_gsutil(ctx: &RuntimeContext, args: &[String]) -> gcloud_core::Result<Vec<u8>> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok(b"gsutil version: 5.38\n".to_vec()),
        "help" | "--help" | "-h" => Ok(
            b"gsutil (gcloud-rs native Rust)\n\nCommands: ls, cat, cp, rm, mb, rb, stat, du, hash, version\n"
                .to_vec(),
        ),
        "hash" => {
            let mut out = String::new();
            for path in collect_positionals_skipping_flags(args, &[]) {
                let data = std::fs::read(path)?;
                let c = crc32c(&data);
                out.push_str(&format!(
                    "Hashes [base64] for {path}:\n\tHash (crc32c):\t\t{}\n",
                    crc32c_base64(c)
                ));
            }
            Ok(out.into_bytes())
        }
        "ls" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut proj_override: Option<&str> = None;
            let mut idx = 1;
            while idx < args.len() {
                if args[idx] == "-p" && idx + 1 < args.len() {
                    proj_override = Some(args[idx + 1].as_str());
                    idx += 2;
                    continue;
                }
                idx += 1;
            }
            let targets = collect_positionals_skipping_flags(args, &["-p"]);
            let mut out = String::new();
            if targets.is_empty() {
                let proj = match proj_override {
                    Some(p) => p.to_string(),
                    None => ctx.require_project()?,
                };
                let mut page_token: Option<String> = None;
                loop {
                    let mut q = vec![
                        ("alt", "json"),
                        ("project", proj.as_str()),
                        ("projection", "noAcl"),
                    ];
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for b in items {
                            if let Some(n) = b.get("name").and_then(|v| v.as_str()) {
                                out.push_str(&format!("gs://{n}/\n"));
                            }
                        }
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() => page_token = Some(pt.to_string()),
                        _ => break,
                    }
                }
            } else {
                for t in targets {
                    let (b, pref) = strip_gs_preserve_slash(t);
                    let mut page_token: Option<String> = None;
                    loop {
                        let mut q = vec![("alt", "json"), ("delimiter", "/"), ("projection", "noAcl")];
                        if let Some(p) = pref {
                            q.push(("prefix", p));
                        }
                        if let Some(ref pt) = page_token {
                            q.push(("pageToken", pt.as_str()));
                        }
                        let qs = build_query_string(&q);
                        let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{b}/o")));
                        let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.ls", &resp));
                        }
                        let val = resp.json()?;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                            for o in items {
                                if let Some(n) = o.get("name").and_then(|v| v.as_str()) {
                                    out.push_str(&format!("gs://{b}/{n}\n"));
                                }
                            }
                        }
                        if let Some(prefixes) = val.get("prefixes").and_then(|v| v.as_array()) {
                            for p in prefixes {
                                if let Some(ps) = p.as_str() {
                                    out.push_str(&format!("gs://{b}/{ps}\n"));
                                }
                            }
                        }
                        match val.get("nextPageToken").and_then(|v| v.as_str()) {
                            Some(pt) if !pt.is_empty() => page_token = Some(pt.to_string()),
                            _ => break,
                        }
                    }
                }
            }
            Ok(out.into_bytes())
        }
        "cat" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out: Vec<u8> = Vec::new();
            for t in collect_positionals_skipping_flags(args, &["-r"]) {
                let (b, obj) = strip_gs_preserve_slash(t);
                if let Some(o_raw) = obj {
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = utf8_percent_encode(o, GCS_ENCODE_SET).to_string();
                    let mut q = vec![("alt", "media")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{b}/o/{enc}")));
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cat", &resp));
                    }
                    // Preserve exact raw bytes — never transcode binary payloads through from_utf8_lossy!
                    out.extend_from_slice(&resp.body);
                }
            }
            Ok(out)
        }
        "cp" => {
            // Note: `-c`, `-I`, `-Z` are boolean flags in gsutil cp; only `-a`, `-L`, `-s`, `-z` take a value
            let pos = collect_positionals_skipping_flags(args, &["-a", "-L", "-s", "-z"]);
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil cp <src>... <dst>".into(),
                ));
            }
            let dst = *pos.last().unwrap();
            let sources = &pos[..pos.len() - 1];
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            for &src in sources {
                if src.starts_with("gs://") && !dst.starts_with("gs://") {
                    let (b, obj) = strip_gs_preserve_slash(src);
                    let o_raw = obj.ok_or_else(|| {
                        gcloud_core::GcloudError::Message("Source URL must include object name".into())
                    })?;
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = utf8_percent_encode(o, GCS_ENCODE_SET).to_string();
                    let mut q = vec![("alt", "media")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{b}/o/{enc}")));
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cp", &resp));
                    }
                    let dst_path = std::path::Path::new(dst);
                    let target_path = if dst_path.is_dir() || dst.ends_with('/') {
                        let fname = o.rsplit('/').next().unwrap_or("object");
                        dst_path.join(fname)
                    } else {
                        dst_path.to_path_buf()
                    };
                    std::fs::write(target_path, &resp.body)?;
                } else if !src.starts_with("gs://") && dst.starts_with("gs://") {
                    let data = std::fs::read(src)?;
                    let (b, obj_opt) = strip_gs_preserve_slash(dst);
                    let obj_name = match obj_opt {
                        Some(o) if !o.ends_with('/') && sources.len() == 1 => o.to_string(),
                        Some(o) => {
                            let fname = std::path::Path::new(src)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("object");
                            if o.ends_with('/') {
                                format!("{o}{fname}")
                            } else {
                                format!("{o}/{fname}")
                            }
                        }
                        None => std::path::Path::new(src)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("object")
                            .to_string(),
                    };
                    let qs = build_query_string(&[("name", obj_name.as_str()), ("uploadType", "media")]);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("upload/storage/v1/b/{b}/o")));
                    let mut headers = IndexMap::new();
                    headers.insert("user-agent".into(), ctx.build_user_agent());
                    headers.insert("content-type".into(), "application/octet-stream".into());
                    headers.insert("content-length".into(), data.len().to_string());
                    if !tok.is_empty() {
                        headers.insert("authorization".into(), format!("Bearer {tok}"));
                    }
                    let resp = http.execute(&HttpRequest {
                        method: "POST".into(),
                        url,
                        headers,
                        body: data,
                    })?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cp", &resp));
                    }
                } else {
                    return Err(gcloud_core::GcloudError::Message(
                        "gsutil cp currently supports local <-> gs:// transfers".into(),
                    ));
                }
            }
            Ok(Vec::new())
        }
        "du" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in collect_positionals_skipping_flags(args, &["-e"]) {
                let (b, pref) = strip_gs_preserve_slash(t);
                let mut page_token: Option<String> = None;
                loop {
                    let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                    if let Some(p) = pref {
                        q.push(("prefix", p));
                    }
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{b}/o")));
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.du", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for o in items {
                            let sz = o
                                .get("size")
                                .and_then(|v| v.as_str().map(|s| s.to_string()).or_else(|| v.as_i64().map(|n| n.to_string())))
                                .unwrap_or_else(|| "0".into());
                            if let Some(n) = o.get("name").and_then(|v| v.as_str()) {
                                out.push_str(&format!("{sz:<12} gs://{b}/{n}\n"));
                            }
                        }
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() => page_token = Some(pt.to_string()),
                        _ => break,
                    }
                }
            }
            Ok(out.into_bytes())
        }
        "mb" => {
            let mut proj_override: Option<&str> = None;
            let mut loc_override: Option<&str> = None;
            let mut class_override: Option<&str> = None;
            let mut idx = 1;
            while idx < args.len() {
                match args[idx].as_str() {
                    "-p" if idx + 1 < args.len() => {
                        proj_override = Some(args[idx + 1].as_str());
                        idx += 2;
                    }
                    "-l" if idx + 1 < args.len() => {
                        loc_override = Some(args[idx + 1].as_str());
                        idx += 2;
                    }
                    "-c" if idx + 1 < args.len() => {
                        class_override = Some(args[idx + 1].as_str());
                        idx += 2;
                    }
                    _ => idx += 1,
                }
            }
            let proj = match proj_override {
                Some(p) => p.to_string(),
                None => ctx.require_project()?,
            };
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in collect_positionals_skipping_flags(args, &["-p", "-l", "-c", "--retention", "--pap", "--rpo"]) {
                let (b, _) = strip_gs_preserve_slash(t);
                let qs = build_query_string(&[("alt", "json"), ("project", proj.as_str())]);
                let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                let mut body = serde_json::Map::new();
                body.insert("name".into(), json!(b));
                if let Some(l) = loc_override {
                    body.insert("location".into(), json!(l));
                }
                if let Some(c) = class_override {
                    body.insert("storageClass".into(), json!(c));
                }
                let resp = http.api_request(
                    ctx,
                    "POST",
                    &url,
                    Some(&tok),
                    Some(&serde_json::Value::Object(body)),
                    None,
                )?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.mb", &resp));
                }
                out.push_str(&format!("Creating gs://{b}/...\n"));
            }
            Ok(out.into_bytes())
        }
        "rb" | "rm" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in collect_positionals_skipping_flags(args, &[]) {
                let (b, obj) = strip_gs_preserve_slash(t);
                if sub == "rm" && obj.is_none() {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Bucket URLs ({t}) require `gsutil rb` to delete."
                    )));
                }
                let url = if let Some(o_raw) = obj {
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = utf8_percent_encode(o, GCS_ENCODE_SET).to_string();
                    let mut q = vec![("alt", "json")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{b}/o/{enc}")))
                } else {
                    format!("{}?alt=json", join_gcs_url(&base, &format!("storage/v1/b/{b}")))
                };
                let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.rm", &resp));
                }
                out.push_str(&format!("Removing {t}...\n"));
            }
            Ok(out.into_bytes())
        }
        "stat" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in collect_positionals_skipping_flags(args, &[]) {
                let (b, obj) = strip_gs_preserve_slash(t);
                if let Some(o_raw) = obj {
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = utf8_percent_encode(o, GCS_ENCODE_SET).to_string();
                    let mut q = vec![("alt", "json")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{b}/o/{enc}")));
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.stat", &resp));
                    }
                    let v = resp.json()?;
                    let sz = v
                        .get("size")
                        .and_then(|x| x.as_str().map(|s| s.to_string()).or_else(|| x.as_i64().map(|n| n.to_string())))
                        .unwrap_or_else(|| "0".to_string());
                    let gen_s = v
                        .get("generation")
                        .and_then(|x| x.as_str().map(|s| s.to_string()).or_else(|| x.as_i64().map(|n| n.to_string())))
                        .unwrap_or_default();
                    out.push_str(&format!(
                        "gs://{b}/{o}:\n    Content-Length: {sz}\n    Content-Type: {}\n    Generation: {gen_s}\n",
                        v.get("contentType").and_then(|x| x.as_str()).unwrap_or(""),
                    ));
                }
            }
            Ok(out.into_bytes())
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unsupported gsutil subcommand: {other}"
        ))),
    }
}
