use crate::crc32c::{crc32c, crc32c_base64};
use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest, build_query_string, format_api_error};
use indexmap::IndexMap;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::io::Write;

const STORAGE_BASE: &str = "https://storage.googleapis.com/";

fn encode_gs_bucket(bucket: &str) -> gcloud_core::Result<String> {
    gcloud_http::validate_path_segment(bucket, "Cloud Storage bucket")?;
    Ok(gcloud_http::encode_path_segment(bucket))
}

fn encode_gs_object(obj: &str) -> gcloud_core::Result<String> {
    if obj.is_empty()
        || obj.bytes().any(|b| b < 0x20 || b == 0x7f)
        || gcloud_http::is_dot_segment(obj)
    {
        return Err(gcloud_core::GcloudError::Message(format!(
            "Invalid Cloud Storage object name: '{obj}'"
        )));
    }
    let decoded = percent_encoding::percent_decode_str(obj).decode_utf8_lossy();
    if gcloud_http::is_dot_segment(&decoded) {
        return Err(gcloud_core::GcloudError::Message(format!(
            "Invalid Cloud Storage object name: '{obj}'"
        )));
    }
    Ok(utf8_percent_encode(obj, GCS_ENCODE_SET).to_string())
}

const GCS_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Native Rust `gsutil` CLI plugin.
pub fn run_gsutil(args: &[String]) -> i32 {
    // Parse leading global gsutil flags (`-q`, `-m`, `-D`, `-o key=val`, `-h Header:Val`, `-u proj`, `-i sa`)
    let mut sub_args: Vec<String> = Vec::new();
    let mut gflags = GlobalFlags::default();
    let mut global_headers: IndexMap<String, String> = IndexMap::new();
    let mut i = 0;
    let mut seen_sub = false;
    while i < args.len() {
        let a = &args[i];
        if !seen_sub && a.starts_with('-') && a != "--help" {
            if a == "-i" && i + 1 < args.len() {
                gflags.impersonate_service_account = Some(args[i + 1].clone());
                i += 2;
                continue;
            }
            if a == "-u" && i + 1 < args.len() {
                gflags.billing_project = Some(args[i + 1].clone());
                i += 2;
                continue;
            }
            if a == "-h" && i + 1 < args.len() {
                if let Some((k, v)) = args[i + 1].split_once(':') {
                    global_headers.insert(k.trim().to_string(), v.trim().to_string());
                }
                i += 2;
                continue;
            }
            if a == "-o" && i + 1 < args.len() {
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
    let ctx = RuntimeContext::new(gflags, format!("gsutil.{sub}"));
    match execute_gsutil(&ctx, &sub_args, &global_headers) {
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
            if !base_path.is_empty() {
                if let Some(stripped) = rel.strip_prefix(base_path) {
                    return format!("{base_slash}{stripped}");
                }
                // Handle versioned storage override (`http://host/storage/v1/`) with upload path
                // (`upload/storage/v1/b/...`) -> `http://host/upload/storage/v1/b/...`
                if let Some(after_upload) = rel.strip_prefix("upload/")
                    && after_upload.starts_with(base_path)
                {
                    let origin = &base_slash[..scheme_end + 3 + slash_idx + 1];
                    return format!("{origin}{rel}");
                }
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
        if a.starts_with('-') && a != "-" {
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

fn gs_glob_match(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (m, n) = (p.len(), t.len());
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=m {
        let is_double_star =
            p[i - 1] == '*' && ((i >= 2 && p[i - 2] == '*') || (i < m && p[i] == '*'));
        for j in 1..=n {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || (dp[i][j - 1] && (is_double_star || t[j - 1] != '/'));
            } else if p[i - 1] == '?' {
                dp[i][j] = t[j - 1] != '/' && dp[i - 1][j - 1];
            } else {
                dp[i][j] = p[i - 1] == t[j - 1] && dp[i - 1][j - 1];
            }
        }
    }
    dp[m][n]
}

fn execute_gsutil(
    ctx: &RuntimeContext,
    args: &[String],
    global_headers: &IndexMap<String, String>,
) -> gcloud_core::Result<Vec<u8>> {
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
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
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
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
                        _ => break,
                    }
                }
            } else {
                let pre_dash_ls: Vec<&String> = args
                    .iter()
                    .skip(1)
                    .take_while(|a| a.as_str() != "--")
                    .collect();
                let ls_recursive = pre_dash_ls.iter().any(|a| {
                    a.as_str() == "-r"
                        || a.as_str() == "-R"
                        || (a.starts_with('-')
                            && !a.starts_with("--")
                            && (a.contains('r') || a.contains('R')))
                });
                let ls_all_versions = pre_dash_ls.iter().any(|a| {
                    a.as_str() == "-a"
                        || (a.starts_with('-') && !a.starts_with("--") && a.contains('a'))
                });
                for t in targets {
                    let (b, pref) = strip_gs_preserve_slash(t);
                    let enc_b = encode_gs_bucket(b)?;
                    let is_wild = pref.is_some_and(|p| p.contains('*') || p.contains('?'));
                    let has_multi_wild = pref.is_some_and(|p| {
                        p.contains("**")
                            || p.find(['*', '?']).is_some_and(|pos| p[pos..].contains('/'))
                    });
                    let api_prefix = pref.map(|p| {
                        let b1 = p.split('*').next().unwrap_or(p);
                        b1.split('?').next().unwrap_or(b1)
                    });
                    let mut page_token: Option<String> = None;
                    let mut seen_tokens: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    for _page in 0..10_000usize {
                        let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                        if !ls_recursive && !has_multi_wild {
                            q.push(("delimiter", "/"));
                        }
                        if ls_all_versions {
                            q.push(("versions", "true"));
                        }
                        if let Some(p) = api_prefix.filter(|s| !s.is_empty()) {
                            q.push(("prefix", p));
                        }
                        if let Some(ref pt) = page_token {
                            q.push(("pageToken", pt.as_str()));
                        }
                        let qs = build_query_string(&q);
                        let url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                        );
                        let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.ls", &resp));
                        }
                        let val = resp.json()?;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                            for o in items {
                                if let Some(n) = o.get("name").and_then(|v| v.as_str()) {
                                    if is_wild
                                        && let Some(pat) = pref
                                        && !gs_glob_match(pat, n)
                                    {
                                        continue;
                                    }
                                    if ls_all_versions
                                        && let Some(gen_s) = o.get("generation").and_then(|v| {
                                            v.as_str()
                                                .map(|s| s.to_string())
                                                .or_else(|| v.as_i64().map(|x| x.to_string()))
                                        })
                                    {
                                        out.push_str(&format!("gs://{b}/{n}#{gen_s}\n"));
                                    } else {
                                        out.push_str(&format!("gs://{b}/{n}\n"));
                                    }
                                }
                            }
                        }
                        if !ls_recursive
                            && let Some(prefixes) = val.get("prefixes").and_then(|v| v.as_array())
                        {
                            for p in prefixes {
                                if let Some(ps) = p.as_str() {
                                    if is_wild
                                        && let Some(pat) = pref
                                        && !gs_glob_match(pat, ps.trim_end_matches('/'))
                                        && !gs_glob_match(pat, ps)
                                    {
                                        continue;
                                    }
                                    out.push_str(&format!("gs://{b}/{ps}\n"));
                                }
                            }
                        }
                        match val.get("nextPageToken").and_then(|v| v.as_str()) {
                            Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                                page_token = Some(pt.to_string());
                            }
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
            let mut range_val: Option<String> = None;
            let mut idx = 1;
            while idx < args.len() {
                if args[idx] == "-r" && idx + 1 < args.len() {
                    range_val = Some(args[idx + 1].clone());
                    idx += 2;
                } else {
                    idx += 1;
                }
            }
            let targets = collect_positionals_skipping_flags(args, &["-r"]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: Wrong number of arguments for \"cat\".".into(),
                ));
            }
            let mut extra_hdrs = global_headers.clone();
            if let Some(ref r) = range_val {
                extra_hdrs.insert("Range".into(), format!("bytes={r}"));
            }
            let hdrs_opt = if extra_hdrs.is_empty() {
                None
            } else {
                Some(&extra_hdrs)
            };
            let mut out: Vec<u8> = Vec::new();
            for t in targets {
                let (b, obj) = strip_gs_preserve_slash(t);
                let enc_b = encode_gs_bucket(b)?;
                let o_raw = obj.filter(|o| !o.is_empty() && !o.ends_with('/')).ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "CommandException: \"cat\" command must specify objects, not buckets ({t})."
                    ))
                })?;
                let (o, obj_gen) = split_obj_gen(o_raw);
                let enc = encode_gs_object(o)?;
                let mut q = vec![("alt", "media")];
                if let Some(g) = obj_gen {
                    q.push(("generation", g));
                }
                let qs = build_query_string(&q);
                let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}")));
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, hdrs_opt)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.cat", &resp));
                }
                // Preserve exact raw bytes — never transcode binary payloads through from_utf8_lossy!
                out.extend_from_slice(&resp.body);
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
            if sources.len() > 1
                && !dst.starts_with("gs://")
                && dst != "-"
                && !std::path::Path::new(dst).is_dir()
            {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: Destination URL must name a directory when copying multiple sources ({dst})."
                )));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut stdout_bytes: Vec<u8> = Vec::new();
            for &src in sources {
                if src.starts_with("gs://") && !dst.starts_with("gs://") {
                    let (b, obj) = strip_gs_preserve_slash(src);
                    let enc_b = encode_gs_bucket(b)?;
                    let o_raw = obj.ok_or_else(|| {
                        gcloud_core::GcloudError::Message("Source URL must include object name".into())
                    })?;
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = encode_gs_object(o)?;
                    let mut q = vec![("alt", "media")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}")));
                    let hdrs_opt = if global_headers.is_empty() {
                        None
                    } else {
                        Some(global_headers)
                    };
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, hdrs_opt)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cp", &resp));
                    }
                    if dst == "-" {
                        stdout_bytes.extend_from_slice(&resp.body);
                    } else {
                        let dst_path = std::path::Path::new(dst);
                        let target_path = if dst_path.is_dir() || dst.ends_with('/') {
                            let fname = o.rsplit('/').next().unwrap_or("object");
                            dst_path.join(fname)
                        } else {
                            dst_path.to_path_buf()
                        };
                        std::fs::write(target_path, &resp.body)?;
                    }
                } else if !src.starts_with("gs://") && dst.starts_with("gs://") {
                    let data = if src == "-" {
                        use std::io::Read;
                        let mut buf = Vec::new();
                        std::io::stdin().read_to_end(&mut buf)?;
                        buf
                    } else {
                        std::fs::read(src)?
                    };
                    let (b, obj_opt) = strip_gs_preserve_slash(dst);
                    let enc_b = encode_gs_bucket(b)?;
                    let obj_name = match obj_opt {
                        Some(o) if !o.ends_with('/') && sources.len() == 1 => o.to_string(),
                        Some(o) => {
                            let fname = if src == "-" {
                                "stdin"
                            } else {
                                std::path::Path::new(src)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("object")
                            };
                            if o.ends_with('/') {
                                format!("{o}{fname}")
                            } else {
                                format!("{o}/{fname}")
                            }
                        }
                        None => {
                            if src == "-" {
                                return Err(gcloud_core::GcloudError::Message(
                                    "Destination object name required when copying from stdin (-)".into(),
                                ));
                            }
                            std::path::Path::new(src)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("object")
                                .to_string()
                        }
                    };
                    let qs = build_query_string(&[("name", obj_name.as_str()), ("uploadType", "media")]);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("upload/storage/v1/b/{enc_b}/o")));
                    let mut headers: IndexMap<String, String> = IndexMap::new();
                    headers.insert("user-agent".into(), ctx.build_user_agent());
                    let ct = global_headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.clone())
                        .unwrap_or_else(|| "application/octet-stream".into());
                    headers.insert("content-type".into(), ct);
                    headers.insert("content-length".into(), data.len().to_string());
                    for (k, v) in global_headers {
                        if k.eq_ignore_ascii_case("transfer-encoding")
                            || k.eq_ignore_ascii_case("content-length")
                            || k.eq_ignore_ascii_case("host")
                        {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Disallowed HTTP framing header '{k}' in -h."
                            )));
                        }
                        if k.eq_ignore_ascii_case("content-type") {
                            continue;
                        }
                        headers.retain(|ek, _| !ek.eq_ignore_ascii_case(k));
                        headers.insert(k.clone(), v.clone());
                    }
                    if let Some(qp) = ctx.flags.billing_project.as_deref() {
                        headers.retain(|ek, _| !ek.eq_ignore_ascii_case("x-goog-user-project"));
                        headers.insert("X-Goog-User-Project".into(), qp.to_string());
                    }
                    if !tok.is_empty() {
                        headers.retain(|ek, _| !ek.eq_ignore_ascii_case("authorization"));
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
            Ok(stdout_bytes)
        }
        "du" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in collect_positionals_skipping_flags(args, &["-e"]) {
                let (b, pref) = strip_gs_preserve_slash(t);
                let enc_b = encode_gs_bucket(b)?;
                let mut page_token: Option<String> = None;
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                    if let Some(p) = pref {
                        q.push(("prefix", p));
                    }
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o")));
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
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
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
            let pre_dash_args: Vec<&String> = args
                .iter()
                .skip(1)
                .take_while(|a| a.as_str() != "--")
                .collect();
            let mut recursive = false;
            let mut all_versions = false;
            let mut force = false;
            for a in &pre_dash_args {
                if !a.starts_with('-') || a.as_str() == "-" {
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Unrecognized option '{a}' for \"gsutil {sub}\"."
                    )));
                }
                for ch in a[1..].chars() {
                    match (sub, ch) {
                        ("rm", 'r' | 'R') => recursive = true,
                        ("rm", 'a') => all_versions = true,
                        ("rm" | "rb", 'f') => force = true,
                        _ => {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Unrecognized option '-{ch}' for \"gsutil {sub}\"."
                            )));
                        }
                    }
                }
            }
            let targets = collect_positionals_skipping_flags(args, &[]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: Wrong number of arguments for \"{}\".",
                    sub
                )));
            }
            let mut out = String::new();
            let mut first_err: Option<gcloud_core::GcloudError> = None;
            for t in targets {
                let (b, obj) = strip_gs_preserve_slash(t);
                let enc_b = encode_gs_bucket(b)?;
                if sub == "rm" && obj.is_none() && !recursive {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Bucket URLs ({t}) require `gsutil rb` or `gsutil rm -r` to delete."
                    )));
                }
                if sub == "rm" && obj.is_some_and(|o| o.ends_with('/')) && !recursive {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Cannot delete directory prefix ({t}) without -r."
                    )));
                }
                if sub == "rb" {
                    if obj.is_some() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: \"rb\" command requires a bucket URL (gs://bucket), got {t}."
                        )));
                    }
                    let url = format!(
                        "{}?alt=json",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                    );
                    let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        let err = format_api_error("gsutil.rb", &resp);
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    } else {
                        out.push_str(&format!("Removing {t}...\n"));
                    }
                    continue;
                }
                let is_wildcard = obj.is_some_and(|o| o.contains('*') || o.contains('?'));
                let has_multi_seg_wild = obj
                    .is_some_and(|o| o.find(['*', '?']).is_some_and(|pos| o[pos..].contains('/')));
                if recursive || all_versions || is_wildcard {
                    let (obj_no_gen, explicit_gen) = match obj {
                        Some(o) => {
                            let (n, g) = split_obj_gen(o);
                            (Some(n), g)
                        }
                        None => (None, None),
                    };
                    let prefix_clean = obj_no_gen.map(|o| {
                        let before_star = o.split('*').next().unwrap_or(o);
                        before_star.split('?').next().unwrap_or(before_star)
                    });
                    let mut page_token: Option<String> = None;
                    let mut seen_tokens: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    let mut deleted = 0usize;
                    let mut list_failed = false;
                    for _page in 0..10_000usize {
                        let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                        if all_versions || explicit_gen.is_some() {
                            q.push(("versions", "true"));
                        }
                        if !recursive && !obj.is_some_and(|o| o.contains("**")) && !has_multi_seg_wild
                        {
                            q.push(("delimiter", "/"));
                        }
                        if let Some(p) = prefix_clean.filter(|s| !s.is_empty()) {
                            q.push(("prefix", p));
                        }
                        if let Some(ref pt) = page_token {
                            q.push(("pageToken", pt.as_str()));
                        }
                        let qs = build_query_string(&q);
                        let list_url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                        );
                        let lresp =
                            http.api_request(ctx, "GET", &list_url, Some(&tok), None, None)?;
                        if !lresp.is_success() {
                            let err = format_api_error("gsutil.rm", &lresp);
                            if !force {
                                return Err(err);
                            }
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                            list_failed = true;
                            break;
                        }
                        let val = lresp.json()?;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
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
                                if is_wildcard
                                    && let Some(pat) = obj_no_gen
                                {
                                    let rec_pat = format!("{}/**", pat.trim_end_matches('/'));
                                    let m = if recursive {
                                        gs_glob_match(pat, name) || gs_glob_match(&rec_pat, name)
                                    } else {
                                        gs_glob_match(pat, name)
                                    };
                                    if !m {
                                        continue;
                                    }
                                } else if let Some(target) = obj_no_gen.filter(|o| !o.ends_with('/'))
                                {
                                    let dir_prefix = format!("{target}/");
                                    if recursive {
                                        if name != target && !name.starts_with(&dir_prefix) {
                                            continue;
                                        }
                                    } else if name != target {
                                        continue;
                                    }
                                }
                                let enc = encode_gs_object(name)?;
                                let mut dq = vec![("alt", "json")];
                                if (all_versions || explicit_gen.is_some())
                                    && let Some(ref g) = item_gen
                                {
                                    dq.push(("generation", g.as_str()));
                                }
                                let dqs = build_query_string(&dq);
                                let durl = format!(
                                    "{}?{dqs}",
                                    join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                                );
                                let dresp =
                                    http.api_request(ctx, "DELETE", &durl, Some(&tok), None, None)?;
                                if !dresp.is_success() {
                                    let err = format_api_error("gsutil.rm", &dresp);
                                    if !force {
                                        return Err(err);
                                    }
                                    if first_err.is_none() {
                                        first_err = Some(err);
                                    }
                                } else {
                                    deleted += 1;
                                    out.push_str(&format!("Removing gs://{b}/{name}...\n"));
                                }
                            }
                        }
                        match val.get("nextPageToken").and_then(|v| v.as_str()) {
                            Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                                page_token = Some(pt.to_string());
                            }
                            _ => break,
                        }
                    }
                    if obj.is_none() && recursive && !list_failed {
                        let burl = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let bresp =
                            http.api_request(ctx, "DELETE", &burl, Some(&tok), None, None)?;
                        if !bresp.is_success() {
                            let err = format_api_error("gsutil.rm", &bresp);
                            if !force {
                                return Err(err);
                            }
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                        } else {
                            deleted += 1;
                            out.push_str(&format!("Removing gs://{b}/...\n"));
                        }
                    }
                    if deleted == 0 && !list_failed {
                        let err = gcloud_core::GcloudError::Message(format!(
                            "CommandException: 1 files/objects could not be removed ({t})."
                        ));
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                    continue;
                }
                if let Some(o_raw) = obj {
                    if o_raw.ends_with('/') {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Cannot delete directory prefix ({t}) without -r."
                        )));
                    }
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = encode_gs_object(o)?;
                    let mut q = vec![("alt", "json")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                    );
                    let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        let err = format_api_error("gsutil.rm", &resp);
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    } else {
                        out.push_str(&format!("Removing {t}...\n"));
                    }
                }
            }
            if let Some(err) = first_err {
                if !out.is_empty() {
                    eprint!("{out}");
                }
                return Err(err);
            }
            Ok(out.into_bytes())
        }
        "stat" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let targets = collect_positionals_skipping_flags(args, &[]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: Wrong number of arguments for \"stat\".".into(),
                ));
            }
            let mut out = String::new();
            for t in targets {
                let (b, obj) = strip_gs_preserve_slash(t);
                let enc_b = encode_gs_bucket(b)?;
                let o_raw = obj.filter(|o| !o.is_empty() && !o.ends_with('/')).ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "CommandException: \"stat\" command must specify objects, not buckets ({t})."
                    ))
                })?;
                let (o, obj_gen) = split_obj_gen(o_raw);
                let enc = encode_gs_object(o)?;
                let mut q = vec![("alt", "json")];
                if let Some(g) = obj_gen {
                    q.push(("generation", g));
                }
                let qs = build_query_string(&q);
                let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}")));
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
            Ok(out.into_bytes())
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unsupported gsutil subcommand: {other}"
        ))),
    }
}
