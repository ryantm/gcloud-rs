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

    match execute_bq(&ctx, &sub_args) {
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

fn execute_bq(ctx: &RuntimeContext, args: &[String]) -> gcloud_core::Result<String> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok(format!(
            "This is BigQuery CLI (gcloud-rs {})\n",
            env!("CARGO_PKG_VERSION")
        )),
        "help" | "--help" | "-h" => Ok(
            "BigQuery CLI (gcloud-rs native Rust implementation)\n\nCommands:\n  ls [DATASET]      List datasets or tables\n  show RESOURCE     Show dataset, table, or job details\n  mk DATASET        Create a dataset\n  rm DATASET        Delete a dataset\n  query SQL         Execute a SQL query\n  version           Show bq version\n"
                .to_string(),
        ),
        "ls" => {
            let proj = ctx.require_project()?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = ctx.resolve_api_base_url("bigquery", BQ_BASE);

            if let Some(dataset) = args.get(1) {
                let ds = dataset.split(':').next_back().unwrap_or(dataset);
                let url = format!("{base}bigquery/v2/projects/{proj}/datasets/{ds}/tables?alt=json");
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("bq.ls", &resp));
                }
                let val = resp.json()?;
                let items = val
                    .get("tables")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let opts = DisplayOptions {
                    format: ctx.flags.format.clone(),
                    default_format: "table(tableReference.tableId:label=tableId, type:label=Type)"
                        .into(),
                    ..Default::default()
                };
                Ok(format_list(items, &opts))
            } else {
                let url = format!("{base}bigquery/v2/projects/{proj}/datasets?alt=json");
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("bq.ls", &resp));
                }
                let val = resp.json()?;
                let items = val
                    .get("datasets")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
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
            let target = args.get(1).map(|s| s.as_str()).unwrap_or("");
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = ctx.resolve_api_base_url("bigquery", BQ_BASE);
            let clean = target.split(':').next_back().unwrap_or(target);
            let url = if let Some((ds, tbl)) = clean.split_once('.') {
                format!("{base}bigquery/v2/projects/{proj}/datasets/{ds}/tables/{tbl}?alt=json")
            } else {
                format!("{base}bigquery/v2/projects/{proj}/datasets/{clean}?alt=json")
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
            let ds = args.last().map(|s| s.as_str()).unwrap_or("dataset");
            let ds = ds.split(':').next_back().unwrap_or(ds);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = ctx.resolve_api_base_url("bigquery", BQ_BASE);
            let url = format!("{base}bigquery/v2/projects/{proj}/datasets?alt=json");
            let body = json!({"datasetReference": {"datasetId": ds, "projectId": proj}});
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.mk", &resp));
            }
            Ok(format!("Dataset '{proj}:{ds}' successfully created.\n"))
        }
        "rm" => {
            let proj = ctx.require_project()?;
            let ds = args.last().map(|s| s.as_str()).unwrap_or("");
            let ds = ds.split(':').next_back().unwrap_or(ds);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = ctx.resolve_api_base_url("bigquery", BQ_BASE);
            let qs = build_query_string(&[("alt", "json"), ("deleteContents", "true")]);
            let url = format!("{base}bigquery/v2/projects/{proj}/datasets/{ds}?{qs}");
            let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.rm", &resp));
            }
            Ok(String::new())
        }
        "query" => {
            let proj = ctx.require_project()?;
            let sql = args
                .iter()
                .skip(1)
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = ctx.resolve_api_base_url("bigquery", BQ_BASE);
            let url = format!("{base}bigquery/v2/projects/{proj}/queries?alt=json");
            let body = json!({
                "query": sql,
                "useLegacySql": false
            });
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.query", &resp));
            }
            let val = resp.json()?;
            let rows = parse_bq_rows(&val);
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
