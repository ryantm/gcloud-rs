use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, format_api_error};
use serde_json::json;

const BT_BASE: &str = "https://bigtableadmin.googleapis.com/";

/// Native Rust Cloud Bigtable CLI (`cbt` plugin).
pub fn run_cbt(args: &[String]) -> i32 {
    let mut project: Option<String> = None;
    let mut instance: Option<String> = None;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(p) = a
            .strip_prefix("-project=")
            .or_else(|| a.strip_prefix("--project="))
        {
            project = Some(p.to_string());
        } else if let Some(inst) = a
            .strip_prefix("-instance=")
            .or_else(|| a.strip_prefix("--instance="))
        {
            instance = Some(inst.to_string());
        } else {
            match a {
                "-project" | "--project" if i + 1 < args.len() => {
                    i += 1;
                    project = Some(args[i].clone());
                }
                "-instance" | "--instance" if i + 1 < args.len() => {
                    i += 1;
                    instance = Some(args[i].clone());
                }
                other => rest.push(other.to_string()),
            }
        }
        i += 1;
    }

    let sub = rest.first().map(|s| s.as_str()).unwrap_or("help");
    let ctx = RuntimeContext::new(
        GlobalFlags {
            project,
            ..Default::default()
        },
        format!("cbt.{sub}"),
    );

    match execute_cbt(&ctx, instance.as_deref(), &rest) {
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

fn resolve_bt_base(ctx: &RuntimeContext) -> String {
    let raw = if let Ok(emu) = std::env::var("BIGTABLE_EMULATOR_HOST")
        && !emu.trim().is_empty()
    {
        let u = if emu.starts_with("http://") || emu.starts_with("https://") {
            emu
        } else {
            format!("http://{emu}")
        };
        if u.ends_with('/') { u } else { format!("{u}/") }
    } else {
        ctx.resolve_api_base_url("bigtableadmin", BT_BASE)
    };
    if let Some(stripped) = raw.strip_suffix("v2/") {
        if stripped.ends_with('/') {
            stripped.to_string()
        } else {
            format!("{stripped}/")
        }
    } else {
        raw
    }
}

fn validate_bt_resource_id(seg: &str, label: &str) -> gcloud_core::Result<()> {
    gcloud_http::validate_path_segment(seg, label)?;
    let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
    if seg.contains(':') || decoded.contains(':') {
        return Err(gcloud_core::GcloudError::Message(format!(
            "Invalid {label} identifier '{seg}': must not contain ':'."
        )));
    }
    Ok(())
}

fn execute_cbt(
    ctx: &RuntimeContext,
    instance: Option<&str>,
    args: &[String],
) -> gcloud_core::Result<String> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok(format!("cbt (gcloud-rs {} native Rust)\n", env!("CARGO_PKG_VERSION"))),
        "help" | "-h" | "--help" => Ok(
            "cbt - Cloud Bigtable CLI (gcloud-rs native Rust)\n\nCommands: listinstances, ls, createtable, deletetable, version\n"
                .into(),
        ),
        "listinstances" => {
            let proj = ctx.require_project()?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bt_base(ctx);
            let mut out = String::from("Instance Name\tInfo\n-------------\t----\n");
            let mut page_token: Option<String> = None;
            let mut seen_tokens: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for _page in 0..10_000usize {
                let mut q = vec![("alt", "json")];
                if let Some(ref pt) = page_token {
                    q.push(("pageToken", pt.as_str()));
                }
                let qs = gcloud_http::build_query_string(&q);
                gcloud_http::validate_path_segment(&proj, "project")?;
                let enc_proj = gcloud_http::encode_path_segment(&proj);
                let url = format!("{base}v2/projects/{enc_proj}/instances?{qs}");
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("cbt.listinstances", &resp));
                }
                let val = resp.json()?;
                if let Some(arr) = val.get("instances").and_then(|v| v.as_array()) {
                    for inst in arr {
                        let name = inst
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .rsplit('/')
                            .next()
                            .unwrap_or("");
                        let disp = inst
                            .get("displayName")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        out.push_str(&format!("{name}\t{disp}\n"));
                    }
                }
                match val.get("nextPageToken").and_then(|v| v.as_str()) {
                    Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                        page_token = Some(pt.to_string());
                    }
                    _ => break,
                }
            }
            Ok(out)
        }
        "ls" => {
            let proj = ctx.require_project()?;
            let inst = instance.unwrap_or("default");
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bt_base(ctx);
            let mut out = String::new();
            let mut page_token: Option<String> = None;
            let mut seen_tokens: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for _page in 0..10_000usize {
                let mut q = vec![("alt", "json")];
                if let Some(ref pt) = page_token {
                    q.push(("pageToken", pt.as_str()));
                }
                let qs = gcloud_http::build_query_string(&q);
                gcloud_http::validate_path_segment(&proj, "project")?;
                validate_bt_resource_id(inst, "instance")?;
                let enc_proj = gcloud_http::encode_path_segment(&proj);
                let enc_inst = gcloud_http::encode_path_segment(inst);
                let url = format!("{base}v2/projects/{enc_proj}/instances/{enc_inst}/tables?{qs}");
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("cbt.ls", &resp));
                }
                let val = resp.json()?;
                if let Some(arr) = val.get("tables").and_then(|v| v.as_array()) {
                    for t in arr {
                        if let Some(name) = t.get("name").and_then(|v| v.as_str()) {
                            out.push_str(name.rsplit('/').next().unwrap_or(name));
                            out.push('\n');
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
            Ok(out)
        }
        "createtable" => {
            let proj = ctx.require_project()?;
            let inst = instance.unwrap_or("default");
            let tbl = args.get(1).map(|s| s.as_str()).filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::Message("Usage: cbt createtable <table>".into())
            })?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bt_base(ctx);
            gcloud_http::validate_path_segment(&proj, "project")?;
            validate_bt_resource_id(inst, "instance")?;
            validate_bt_resource_id(tbl, "table")?;
            let enc_proj = gcloud_http::encode_path_segment(&proj);
            let enc_inst = gcloud_http::encode_path_segment(inst);
            let url = format!("{base}v2/projects/{enc_proj}/instances/{enc_inst}/tables?alt=json");
            let body = json!({"tableId": tbl, "table": {}});
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("cbt.createtable", &resp));
            }
            Ok(String::new())
        }
        "deletetable" => {
            let proj = ctx.require_project()?;
            let inst = instance.unwrap_or("default");
            let tbl = args.get(1).map(|s| s.as_str()).filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::Message("Usage: cbt deletetable <table>".into())
            })?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bt_base(ctx);
            gcloud_http::validate_path_segment(&proj, "project")?;
            validate_bt_resource_id(inst, "instance")?;
            validate_bt_resource_id(tbl, "table")?;
            let enc_proj = gcloud_http::encode_path_segment(&proj);
            let enc_inst = gcloud_http::encode_path_segment(inst);
            let enc_tbl = gcloud_http::encode_path_segment(tbl);
            let url = format!("{base}v2/projects/{enc_proj}/instances/{enc_inst}/tables/{enc_tbl}?alt=json");
            let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
            if !resp.is_success() {
                return Err(format_api_error("cbt.deletetable", &resp));
            }
            Ok(String::new())
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unsupported cbt command: {other}"
        ))),
    }
}
