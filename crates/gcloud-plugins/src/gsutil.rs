use crate::crc32c::{crc32c, crc32c_base64};
use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, build_query_string, format_api_error};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;

const STORAGE_BASE: &str = "https://storage.googleapis.com/";

/// Native Rust `gsutil` CLI plugin.
pub fn run_gsutil(args: &[String]) -> i32 {
    // Strip leading global gsutil flags (`-q`, `-m`, `-D`, `-o key=val`, `-h hdr`)
    let mut sub_args: Vec<String> = Vec::new();
    let mut i = 0;
    let mut seen_sub = false;
    while i < args.len() {
        let a = &args[i];
        if !seen_sub && a.starts_with('-') && a != "--help" && a != "-h" {
            if matches!(a.as_str(), "-o" | "-u" | "-i") && i + 1 < args.len() {
                i += 2;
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
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn strip_gs(raw: &str) -> (&str, Option<&str>) {
    let t = raw
        .strip_prefix("gs://")
        .unwrap_or(raw)
        .trim_end_matches('/');
    if let Some((b, o)) = t.split_once('/') {
        (b, Some(o))
    } else {
        (t, None)
    }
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

fn execute_gsutil(ctx: &RuntimeContext, args: &[String]) -> gcloud_core::Result<String> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok("gsutil version: 5.38\n".to_string()),
        "help" | "--help" | "-h" => Ok(
            "gsutil (gcloud-rs native Rust)\n\nCommands: ls, cat, cp, rm, mb, rb, stat, du, hash, version\n"
                .into(),
        ),
        "hash" => {
            let mut out = String::new();
            for path in args.iter().skip(1).filter(|a| !a.starts_with('-')) {
                let data = std::fs::read(path)?;
                let c = crc32c(&data);
                out.push_str(&format!(
                    "Hashes [base64] for {path}:\n\tHash (crc32c):\t\t{}\n",
                    crc32c_base64(c)
                ));
            }
            Ok(out)
        }
        "ls" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let targets: Vec<&String> = args.iter().skip(1).filter(|a| !a.starts_with('-')).collect();
            let mut out = String::new();
            if targets.is_empty() {
                let proj = ctx.require_project()?;
                let qs = build_query_string(&[
                    ("alt", "json"),
                    ("project", proj.as_str()),
                    ("projection", "noAcl"),
                ]);
                let url = format!("{base}storage/v1/b?{qs}");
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
            } else {
                for t in targets {
                    let (b, pref) = strip_gs(t);
                    let mut q = vec![("alt", "json"), ("delimiter", "/"), ("projection", "noAcl")];
                    if let Some(p) = pref {
                        q.push(("prefix", p));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{base}storage/v1/b/{b}/o?{qs}");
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
                }
            }
            Ok(out)
        }
        "cat" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in args.iter().skip(1).filter(|a| !a.starts_with('-')) {
                let (b, obj) = strip_gs(t);
                if let Some(o) = obj {
                    let enc = utf8_percent_encode(o, NON_ALPHANUMERIC).to_string();
                    let url = format!("{base}storage/v1/b/{b}/o/{enc}?alt=media");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cat", &resp));
                    }
                    out.push_str(&resp.text());
                }
            }
            Ok(out)
        }
        "mb" => {
            let proj = ctx.require_project()?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in args.iter().skip(1).filter(|a| !a.starts_with('-')) {
                let (b, _) = strip_gs(t);
                let qs = build_query_string(&[("alt", "json"), ("project", proj.as_str())]);
                let url = format!("{base}storage/v1/b?{qs}");
                let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&json!({"name": b})), None)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.mb", &resp));
                }
                out.push_str(&format!("Creating gs://{b}/...\n"));
            }
            Ok(out)
        }
        "rb" | "rm" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in args.iter().skip(1).filter(|a| !a.starts_with('-')) {
                let (b, obj) = strip_gs(t);
                let url = if let Some(o) = obj {
                    let enc = utf8_percent_encode(o, NON_ALPHANUMERIC).to_string();
                    format!("{base}storage/v1/b/{b}/o/{enc}?alt=json")
                } else {
                    format!("{base}storage/v1/b/{b}?alt=json")
                };
                let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.rm", &resp));
                }
                out.push_str(&format!("Removing {t}...\n"));
            }
            Ok(out)
        }
        "stat" => {
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for t in args.iter().skip(1).filter(|a| !a.starts_with('-')) {
                let (b, obj) = strip_gs(t);
                if let Some(o) = obj {
                    let enc = utf8_percent_encode(o, NON_ALPHANUMERIC).to_string();
                    let url = format!("{base}storage/v1/b/{b}/o/{enc}?alt=json");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.stat", &resp));
                    }
                    let v = resp.json()?;
                    out.push_str(&format!(
                        "gs://{b}/{o}:\n    Content-Length: {}\n    Content-Type: {}\n    Generation: {}\n",
                        v.get("size").and_then(|x| x.as_str()).unwrap_or("0"),
                        v.get("contentType").and_then(|x| x.as_str()).unwrap_or(""),
                        v.get("generation").and_then(|x| x.as_str()).unwrap_or(""),
                    ));
                }
            }
            Ok(out)
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unsupported gsutil subcommand: {other}"
        ))),
    }
}
