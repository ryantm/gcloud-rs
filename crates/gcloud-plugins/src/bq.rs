use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_format::{DisplayOptions, format_list, format_single};
use gcloud_http::{HttpClient, build_query_string, format_api_error};
use serde_json::{Value, json};

const BQ_BASE: &str = "https://bigquery.googleapis.com/";

/// Native Rust BigQuery CLI (`bq` plugin).
pub fn run_bq(args: &[String]) -> i32 {
    let mut project: Option<String> = None;
    let mut format: Option<String> = None;
    let mut api_override: Option<String> = None;
    let mut sub_args: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(p) = a
            .strip_prefix("--project_id=")
            .or_else(|| a.strip_prefix("--project="))
        {
            project = Some(p.to_string());
        } else if (a == "--project_id" || a == "--project") && i + 1 < args.len() {
            i += 1;
            project = Some(args[i].clone());
        } else if let Some(f) = a.strip_prefix("--format=") {
            format = Some(f.to_string());
        } else if a == "--format" && i + 1 < args.len() {
            i += 1;
            format = Some(args[i].clone());
        } else if let Some(u) = a.strip_prefix("--api=") {
            api_override = Some(u.to_string());
        } else if a == "--api" && i + 1 < args.len() {
            i += 1;
            api_override = Some(args[i].clone());
        } else if a == "--version" {
            println!("This is BigQuery CLI 2.1.42");
            return 0;
        } else {
            sub_args.push(a.clone());
        }
        i += 1;
    }

    let flags = GlobalFlags {
        project,
        format: format.clone(),
        ..Default::default()
    };
    let sub = sub_args.first().map(|s| s.as_str()).unwrap_or("help");
    let ctx = RuntimeContext::new(flags, format!("bq.{sub}"));

    match execute_bq(&ctx, &sub_args, api_override.as_deref()) {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            e.exit_code()
        }
    }
}

fn resolve_bq_base(ctx: &RuntimeContext, api_override: Option<&str>) -> String {
    if let Some(u) = api_override {
        return if u.ends_with('/') {
            u.to_string()
        } else {
            format!("{u}/")
        };
    }
    if let Ok(emu) = std::env::var("BIGQUERY_EMULATOR_HOST")
        && !emu.is_empty()
    {
        let u = if emu.starts_with("http://") || emu.starts_with("https://") {
            emu
        } else {
            format!("http://{emu}")
        };
        return if u.ends_with('/') { u } else { format!("{u}/") };
    }
    ctx.resolve_api_base_url("bigquery", BQ_BASE)
}

fn bq_positionals<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            for r in &args[i + 1..] {
                out.push(r.as_str());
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

fn split_bq_project_resource<'a>(spec: &'a str, default_proj: &'a str) -> (&'a str, &'a str) {
    if let Some((p, rest)) = spec.split_once(':') {
        let proj = if p.is_empty() { default_proj } else { p };
        (proj, rest)
    } else {
        (default_proj, spec)
    }
}

fn execute_bq(
    ctx: &RuntimeContext,
    args: &[String],
    api_override: Option<&str>,
) -> gcloud_core::Result<String> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok("This is BigQuery CLI 2.1.42\n".to_string()),
        "help" | "--help" | "-h" => Ok(
            "BigQuery CLI (gcloud-rs native Rust implementation)\n\nCommands:\n  ls [DATASET]      List datasets or tables\n  show RESOURCE     Show dataset, table, or job details\n  mk DATASET        Create a dataset\n  rm DATASET        Delete a dataset\n  query SQL         Execute a SQL query\n  version           Show bq version\n"
                .to_string(),
        ),
        "ls" => {
            let proj = ctx.require_project()?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);

            let pos = bq_positionals(args, &["-n", "--max_results", "--filter"]);
            let (target_proj, target_ds) = match pos.first().copied() {
                Some(spec) if spec.ends_with(':') => {
                    let p = spec.trim_end_matches(':');
                    (if p.is_empty() { proj.as_str() } else { p }, None)
                }
                Some(spec) => {
                    if let Some((p, d)) = spec.split_once(':') {
                        (if p.is_empty() { proj.as_str() } else { p }, Some(d))
                    } else {
                        (proj.as_str(), Some(spec))
                    }
                }
                None => (proj.as_str(), None),
            };

            if let Some(ds) = target_ds {
                let mut items = Vec::new();
                let mut page_token: Option<String> = None;
                loop {
                    let mut q = vec![("alt", "json")];
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{base}bigquery/v2/projects/{target_proj}/datasets/{ds}/tables?{qs}");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get("tables").and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() => page_token = Some(pt.to_string()),
                        _ => break,
                    }
                }
                let opts = DisplayOptions {
                    format: ctx.flags.format.clone(),
                    default_format: "table(tableReference.tableId:label=tableId, type:label=Type)"
                        .into(),
                    ..Default::default()
                };
                Ok(format_list(items, &opts))
            } else {
                let mut items = Vec::new();
                let mut page_token: Option<String> = None;
                loop {
                    let mut q = vec![("alt", "json")];
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{base}bigquery/v2/projects/{target_proj}/datasets?{qs}");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get("datasets").and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() => page_token = Some(pt.to_string()),
                        _ => break,
                    }
                }
                let opts = DisplayOptions {
                    format: ctx.flags.format.clone(),
                    default_format: "table(datasetReference.datasetId:label=datasetId, location)"
                        .into(),
                    ..Default::default()
                };
                Ok(format_list(items, &opts))
            }
        }
        "show" => {
            let proj = ctx.require_project()?;
            let pos = bq_positionals(args, &["--format", "--project_id"]);
            let target = pos.first().copied().filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.show".into(),
                    flag: "RESOURCE".into(),
                    message: "Must specify a dataset or table to show.".into(),
                }
            })?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let (target_proj, clean) = split_bq_project_resource(target, &proj);
            let url = if let Some((ds, tbl)) = clean.split_once('.') {
                format!("{base}bigquery/v2/projects/{target_proj}/datasets/{ds}/tables/{tbl}?alt=json")
            } else {
                format!("{base}bigquery/v2/projects/{target_proj}/datasets/{clean}?alt=json")
            };
            let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.show", &resp));
            }
            let val = resp.json()?;
            let opts = DisplayOptions {
                format: ctx.flags.format.clone(),
                default_format: "json".into(),
                ..Default::default()
            };
            Ok(format_single(&val, &opts))
        }
        "mk" => {
            let proj = ctx.require_project()?;
            let pos = bq_positionals(args, &["--location", "--description", "--default_table_expiration", "--schema"]);
            let raw = pos.first().copied().filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "DATASET_OR_TABLE".into(),
                    message: "Must specify a dataset or table name.".into(),
                }
            })?;
            let (target_proj, res) = split_bq_project_resource(raw, &proj);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            if let Some((ds, tbl)) = res.split_once('.') {
                let url = format!("{base}bigquery/v2/projects/{target_proj}/datasets/{ds}/tables?alt=json");
                let body = json!({"tableReference": {"projectId": target_proj, "datasetId": ds, "tableId": tbl}});
                let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
                if !resp.is_success() {
                    return Err(format_api_error("bq.mk", &resp));
                }
                Ok(format!("Table '{target_proj}:{ds}.{tbl}' successfully created.\n"))
            } else {
                let url = format!("{base}bigquery/v2/projects/{target_proj}/datasets?alt=json");
                let body = json!({"datasetReference": {"datasetId": res, "projectId": target_proj}});
                let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
                if !resp.is_success() {
                    return Err(format_api_error("bq.mk", &resp));
                }
                Ok(format!("Dataset '{target_proj}:{res}' successfully created.\n"))
            }
        }
        "rm" => {
            let proj = ctx.require_project()?;
            let recursive = args.iter().skip(1).any(|a| {
                a == "-r"
                    || a == "--recursive"
                    || a == "--recursive=true"
                    || (a.starts_with('-')
                        && !a.starts_with("--")
                        && !a.contains('=')
                        && a[1..].chars().all(|c| matches!(c, 'r' | 'f' | 'd' | 't'))
                        && a.contains('r'))
            });
            let pos = bq_positionals(args, &[]);
            let raw = pos.last().copied().filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.rm".into(),
                    flag: "DATASET_OR_TABLE".into(),
                    message: "Must specify a dataset or table to remove.".into(),
                }
            })?;
            let (target_proj, res) = split_bq_project_resource(raw, &proj);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let url = if let Some((ds, tbl)) = res.split_once('.') {
                format!("{base}bigquery/v2/projects/{target_proj}/datasets/{ds}/tables/{tbl}?alt=json")
            } else {
                let mut q = vec![("alt", "json")];
                if recursive {
                    q.push(("deleteContents", "true"));
                }
                let qs = build_query_string(&q);
                format!("{base}bigquery/v2/projects/{target_proj}/datasets/{res}?{qs}")
            };
            let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.rm", &resp));
            }
            Ok(String::new())
        }
        "query" => {
            let proj = ctx.require_project()?;
            let pos = bq_positionals(
                args,
                &[
                    "-n",
                    "--max_rows",
                    "--location",
                    "--destination_table",
                    "--parameter",
                    "--project_id",
                    "--format",
                ],
            );
            let sql = pos.join(" ");
            if sql.trim().is_empty() {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.query".into(),
                    flag: "SQL".into(),
                    message: "Must specify a SQL query.".into(),
                });
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let url = format!("{base}bigquery/v2/projects/{proj}/queries?alt=json");
            let body = json!({
                "query": sql,
                "useLegacySql": false
            });
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.query", &resp));
            }
            let mut val = resp.json()?;
            let job_id = val
                .pointer("/jobReference/jobId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let job_loc = val
                .pointer("/jobReference/location")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            // Poll getQueryResults until jobComplete == true
            if val.get("jobComplete").and_then(|v| v.as_bool()) == Some(false)
                && let Some(ref jid) = job_id
            {
                for _ in 0..120 {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    let mut q = vec![("alt", "json")];
                    if let Some(ref loc) = job_loc {
                        q.push(("location", loc.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let poll_url = format!("{base}bigquery/v2/projects/{proj}/queries/{jid}?{qs}");
                    let presp = http.api_request(ctx, "GET", &poll_url, Some(&tok), None, None)?;
                    if !presp.is_success() {
                        return Err(format_api_error("bq.query", &presp));
                    }
                    val = presp.json()?;
                    if val.get("jobComplete").and_then(|v| v.as_bool()) == Some(true) {
                        break;
                    }
                }
            }
            let mut rows = parse_bq_rows(&val);
            let schema_val = val.get("schema").cloned();
            let mut page_token = val
                .get("pageToken")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            while let (Some(pt), Some(jid)) = (page_token.take(), job_id.as_deref()) {
                let mut q = vec![("alt", "json"), ("pageToken", pt.as_str())];
                if let Some(ref loc) = job_loc {
                    q.push(("location", loc.as_str()));
                }
                let qs = build_query_string(&q);
                let page_url = format!("{base}bigquery/v2/projects/{proj}/queries/{jid}?{qs}");
                let presp = http.api_request(ctx, "GET", &page_url, Some(&tok), None, None)?;
                if !presp.is_success() {
                    return Err(format_api_error("bq.query", &presp));
                }
                let mut pval = presp.json()?;
                if pval.get("schema").is_none()
                    && let Some(ref sc) = schema_val
                    && let Some(m) = pval.as_object_mut()
                {
                    m.insert("schema".into(), sc.clone());
                }
                rows.extend(parse_bq_rows(&pval));
                page_token = pval
                    .get("pageToken")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
            }
            let opts = DisplayOptions {
                format: ctx.flags.format.clone(),
                default_format: "json".into(),
                ..Default::default()
            };
            Ok(format_list(rows, &opts))
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unknown bq command: {other}"
        ))),
    }
}

fn parse_bq_rows(val: &Value) -> Vec<Value> {
    let fields: Vec<&str> = val
        .get("schema")
        .and_then(|s| s.get("fields"))
        .and_then(|f| f.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("name").and_then(|n| n.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    if let Some(rows) = val.get("rows").and_then(|r| r.as_array()) {
        for r in rows {
            if let Some(cells) = r.get("f").and_then(|f| f.as_array()) {
                let mut obj = serde_json::Map::new();
                for (idx, cell) in cells.iter().enumerate() {
                    let key = fields.get(idx).copied().unwrap_or("col");
                    obj.insert(
                        key.to_string(),
                        cell.get("v").cloned().unwrap_or(Value::Null),
                    );
                }
                out.push(Value::Object(obj));
            }
        }
    }
    out
}
