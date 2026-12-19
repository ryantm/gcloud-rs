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

fn encode_bq_seg(seg: &str, command: &str, label: &str) -> gcloud_core::Result<String> {
    gcloud_http::validate_path_segment(seg, label).map_err(|_| {
        gcloud_core::GcloudError::InvalidArgument {
            command: command.to_string(),
            flag: label.to_string(),
            message: format!("Invalid {label} identifier: '{seg}'."),
        }
    })?;
    Ok(gcloud_http::encode_path_segment(seg))
}

fn split_bq_project_resource<'a>(spec: &'a str, default_proj: &'a str) -> (&'a str, &'a str) {
    if let Some((p, rest)) = spec.split_once(':') {
        let proj = if p.is_empty() { default_proj } else { p };
        (proj, rest)
    } else {
        (default_proj, spec)
    }
}

fn bq_flag_val<'a>(args: &'a [String], names: &[&str]) -> Option<&'a str> {
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        for &n in names {
            if let Some(v) = a.strip_prefix(&format!("{n}=")) {
                return Some(v);
            }
            if a == n && i + 1 < args.len() {
                return Some(args[i + 1].as_str());
            }
        }
        i += 1;
    }
    None
}

fn bq_flag_all_vals<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(v) = a.strip_prefix(&format!("{name}=")) {
            out.push(v);
            i += 1;
        } else if a == name && i + 1 < args.len() {
            out.push(args[i + 1].as_str());
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn bq_bool_flag(args: &[String], name: &str) -> Option<bool> {
    for a in args.iter().skip(1) {
        if a == name {
            return Some(true);
        }
        if let Some(v) = a.strip_prefix(&format!("{name}=")) {
            return Some(matches!(
                v.to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            ));
        }
        if let Some(rest) = name.strip_prefix("--")
            && a == &format!("--no{rest}")
        {
            return Some(false);
        }
    }
    None
}

fn parse_bq_schema_arg(raw: &str) -> Vec<serde_json::Value> {
    if let Ok(content) = std::fs::read_to_string(raw)
        && let Ok(serde_json::Value::Array(arr)) =
            serde_json::from_str::<serde_json::Value>(&content)
    {
        return arr;
    }
    if raw.trim_start().starts_with('[')
        && let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw)
    {
        return arr;
    }
    raw.split(',')
        .filter_map(|col| {
            let col = col.trim();
            if col.is_empty() {
                return None;
            }
            let (name, ty) = col.split_once(':').unwrap_or((col, "STRING"));
            Some(json!({"name": name.trim(), "type": ty.trim().to_ascii_uppercase()}))
        })
        .collect()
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
            let max_results = bq_flag_val(args, &["-n", "--max_results"]);
            let filter_val = bq_flag_val(args, &["--filter"]);
            let list_jobs = args.iter().skip(1).any(|a| a == "-j" || a == "--jobs");
            let list_all = args.iter().skip(1).any(|a| a == "-a" || a == "--all");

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
            let enc_proj = encode_bq_seg(target_proj, "bq.ls", "PROJECT_ID")?;

            if list_jobs {
                let mut items = Vec::new();
                let mut page_token: Option<String> = None;
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json")];
                    if let Some(mr) = max_results {
                        q.push(("maxResults", mr));
                    }
                    if list_all {
                        q.push(("allUsers", "true"));
                    }
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{base}bigquery/v2/projects/{enc_proj}/jobs?{qs}");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get("jobs").and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    if let Some(mr) = max_results.and_then(|s| s.parse::<usize>().ok())
                        && items.len() >= mr
                    {
                        items.truncate(mr);
                        break;
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
                        _ => break,
                    }
                }
                let opts = DisplayOptions {
                    format: ctx.flags.format.clone(),
                    default_format: "table(jobReference.jobId:label=jobId, state:label=State)"
                        .into(),
                    ..Default::default()
                };
                return Ok(format_list(items, &opts));
            }

            if let Some(ds) = target_ds {
                let enc_ds = encode_bq_seg(ds, "bq.ls", "DATASET")?;
                let mut items = Vec::new();
                let mut page_token: Option<String> = None;
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json")];
                    if let Some(mr) = max_results {
                        q.push(("maxResults", mr));
                    }
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables?{qs}");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get("tables").and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    if let Some(mr) = max_results.and_then(|s| s.parse::<usize>().ok())
                        && items.len() >= mr
                    {
                        items.truncate(mr);
                        break;
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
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
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json")];
                    if let Some(mr) = max_results {
                        q.push(("maxResults", mr));
                    }
                    if let Some(f) = filter_val {
                        q.push(("filter", f));
                    }
                    if list_all {
                        q.push(("all", "true"));
                    }
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{base}bigquery/v2/projects/{enc_proj}/datasets?{qs}");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get("datasets").and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    if let Some(mr) = max_results.and_then(|s| s.parse::<usize>().ok())
                        && items.len() >= mr
                    {
                        items.truncate(mr);
                        break;
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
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
            let enc_proj = encode_bq_seg(target_proj, "bq.show", "PROJECT_ID")?;
            let url = if let Some((ds, tbl)) = clean.split_once('.') {
                let enc_ds = encode_bq_seg(ds, "bq.show", "DATASET")?;
                let enc_tbl = encode_bq_seg(tbl, "bq.show", "TABLE")?;
                format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables/{enc_tbl}?alt=json")
            } else {
                let enc_ds = encode_bq_seg(clean, "bq.show", "DATASET")?;
                format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}?alt=json")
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
            let mut want_table = false;
            let mut want_dataset = false;
            for a in args.iter().skip(1).take_while(|a| a.as_str() != "--") {
                match a.as_str() {
                    "-t" | "--table" | "--table=true" => want_table = true,
                    "-d" | "--dataset" | "--dataset=true" => want_dataset = true,
                    "-m" | "--model" | "--routine" | "--connection" | "--reservation"
                    | "--transfer_config" | "--capacity_commitment" => {
                        return Err(gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: a.clone(),
                            message: format!(
                                "Unsupported BigQuery resource type flag '{a}' in bq mk."
                            ),
                        });
                    }
                    s if s.starts_with('-') && !s.starts_with("--") && !s.contains('=') && s.len() > 2 => {
                        for ch in s[1..].chars() {
                            match ch {
                                't' => want_table = true,
                                'd' => want_dataset = true,
                                'f' => {}
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            if want_table && want_dataset {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "--table / --dataset".into(),
                    message: "Cannot specify both --table (-t) and --dataset (-d).".into(),
                });
            }
            let pos = bq_positionals(
                args,
                &[
                    "--location",
                    "--description",
                    "--default_table_expiration",
                    "--default_partition_expiration",
                    "--expiration",
                    "--schema",
                    "--view",
                    "--materialized_view",
                    "--external_table_definition",
                    "--time_partitioning_type",
                    "--time_partitioning_field",
                    "--time_partitioning_expiration",
                    "--clustering_fields",
                    "--label",
                    "--destination_kms_key",
                    "--project_id",
                ],
            );
            let raw = pos.first().copied().filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "DATASET_OR_TABLE".into(),
                    message: "Must specify a dataset or table name.".into(),
                }
            })?;
            let loc = bq_flag_val(args, &["--location"]);
            let desc = bq_flag_val(args, &["--description"]);
            let exp = bq_flag_val(args, &["--default_table_expiration"]);
            let schema_arg = bq_flag_val(args, &["--schema"]).or_else(|| pos.get(1).copied());
            let (target_proj, res) = split_bq_project_resource(raw, &proj);
            if want_table && !res.contains('.') {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "--table".into(),
                    message: format!("Expected DATASET.TABLE for --table (-t), got '{raw}'."),
                });
            }
            if want_dataset && res.contains('.') {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "--dataset".into(),
                    message: format!("Expected DATASET (without '.') for --dataset (-d), got '{raw}'."),
                });
            }
            let enc_proj = encode_bq_seg(target_proj, "bq.mk", "PROJECT_ID")?;
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            if let Some((ds, tbl)) = res.split_once('.') {
                let enc_ds = encode_bq_seg(ds, "bq.mk", "DATASET")?;
                let _ = encode_bq_seg(tbl, "bq.mk", "TABLE")?;
                let url = format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables?alt=json");
                let mut body = serde_json::Map::new();
                body.insert(
                    "tableReference".into(),
                    json!({"projectId": target_proj, "datasetId": ds, "tableId": tbl}),
                );
                if let Some(d) = desc {
                    body.insert("description".into(), json!(d));
                }
                if let Some(sc) = schema_arg {
                    let fields = parse_bq_schema_arg(sc);
                    if !fields.is_empty() {
                        body.insert("schema".into(), json!({"fields": fields}));
                    }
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
                    return Err(format_api_error("bq.mk", &resp));
                }
                Ok(format!("Table '{target_proj}:{ds}.{tbl}' successfully created.\n"))
            } else {
                let _ = encode_bq_seg(res, "bq.mk", "DATASET")?;
                let url = format!("{base}bigquery/v2/projects/{enc_proj}/datasets?alt=json");
                let mut body = serde_json::Map::new();
                body.insert(
                    "datasetReference".into(),
                    json!({"datasetId": res, "projectId": target_proj}),
                );
                if let Some(l) = loc {
                    body.insert("location".into(), json!(l));
                }
                if let Some(d) = desc {
                    body.insert("description".into(), json!(d));
                }
                if let Some(e) = exp {
                    let secs = e.trim().parse::<u64>().map_err(|_| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: "--default_table_expiration".into(),
                            message: format!("Invalid expiration seconds: '{e}'."),
                        }
                    })?;
                    let ms = secs.checked_mul(1000).ok_or_else(|| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: "--default_table_expiration".into(),
                            message: format!("Expiration seconds overflow: '{e}'."),
                        }
                    })?;
                    body.insert("defaultTableExpirationMs".into(), json!(ms.to_string()));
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
                    return Err(format_api_error("bq.mk", &resp));
                }
                Ok(format!("Dataset '{target_proj}:{res}' successfully created.\n"))
            }
        }
        "rm" => {
            let proj = ctx.require_project()?;
            let mut recursive = false;
            let mut want_table = false;
            let mut want_dataset = false;
            for a in args.iter().skip(1).take_while(|a| a.as_str() != "--") {
                match a.as_str() {
                    "-r" | "--recursive" | "--recursive=true" => recursive = true,
                    "-t" | "--table" | "--table=true" => want_table = true,
                    "-d" | "--dataset" | "--dataset=true" => want_dataset = true,
                    "-f" | "--force" | "--force=true" | "--force=false" | "--recursive=false"
                    | "--table=false" | "--dataset=false" => {}
                    s if s.starts_with('-')
                        && !s.starts_with("--")
                        && !s.contains('=')
                        && s.len() > 2 =>
                    {
                        for ch in s[1..].chars() {
                            match ch {
                                'r' => recursive = true,
                                'f' => {}
                                't' => want_table = true,
                                'd' => want_dataset = true,
                                other => {
                                    return Err(gcloud_core::GcloudError::InvalidArgument {
                                        command: "bq.rm".into(),
                                        flag: format!("-{other}"),
                                        message: format!(
                                            "Unsupported or unrecognized flag '-{other}' in bq rm."
                                        ),
                                    });
                                }
                            }
                        }
                    }
                    s if s.starts_with('-') => {
                        return Err(gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.rm".into(),
                            flag: s.to_string(),
                            message: format!(
                                "Unsupported or unrecognized flag '{s}' in bq rm."
                            ),
                        });
                    }
                    _ => {}
                }
            }
            if want_table && want_dataset {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.rm".into(),
                    flag: "--table / --dataset".into(),
                    message: "Cannot specify both --table (-t) and --dataset (-d).".into(),
                });
            }
            let pos = bq_positionals(args, &[]);
            if pos.is_empty() {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.rm".into(),
                    flag: "DATASET_OR_TABLE".into(),
                    message: "Must specify a dataset or table to remove.".into(),
                });
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            for raw in pos {
                if raw.is_empty() {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "DATASET_OR_TABLE".into(),
                        message: "Dataset or table name must not be empty.".into(),
                    });
                }
                let (target_proj, res) = split_bq_project_resource(raw, &proj);
                let is_table = res.contains('.');
                if want_table && !is_table {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--table".into(),
                        message: format!(
                            "Refusing to delete dataset '{raw}' when --table (-t) is specified."
                        ),
                    });
                }
                if want_dataset && is_table {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--dataset".into(),
                        message: format!(
                            "Refusing to delete table '{raw}' when --dataset (-d) is specified."
                        ),
                    });
                }
                if recursive && is_table {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--recursive".into(),
                        message: format!(
                            "Cannot specify --recursive (-r) when deleting a table ('{raw}')."
                        ),
                    });
                }
                let enc_proj = encode_bq_seg(target_proj, "bq.rm", "PROJECT_ID")?;
                let url = if let Some((ds, tbl)) = res.split_once('.') {
                    let enc_ds = encode_bq_seg(ds, "bq.rm", "DATASET")?;
                    let enc_tbl = encode_bq_seg(tbl, "bq.rm", "TABLE")?;
                    format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables/{enc_tbl}?alt=json")
                } else {
                    let enc_ds = encode_bq_seg(res, "bq.rm", "DATASET")?;
                    let mut q = vec![("alt", "json")];
                    if recursive {
                        q.push(("deleteContents", "true"));
                    }
                    let qs = build_query_string(&q);
                    format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}?{qs}")
                };
                let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("bq.rm", &resp));
                }
            }
            Ok(String::new())
        }
        "query" => {
            let proj = ctx.require_project()?;
            let enc_proj = encode_bq_seg(&proj, "bq.query", "PROJECT_ID")?;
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
            let mut sql = pos.join(" ");
            if sql.trim().is_empty() {
                use std::io::{IsTerminal, Read};
                if !std::io::stdin().is_terminal() {
                    let _ = std::io::stdin().read_to_string(&mut sql);
                }
            }
            if sql.trim().is_empty() {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.query".into(),
                    flag: "SQL".into(),
                    message: "Must specify a SQL query.".into(),
                });
            }
            let max_rows = bq_flag_val(args, &["-n", "--max_rows"])
                .and_then(|s| s.parse::<usize>().ok());
            let loc = bq_flag_val(args, &["--location"]);
            let dest_tbl = bq_flag_val(args, &["--destination_table"]);
            let use_legacy_sql = bq_bool_flag(args, "--use_legacy_sql").unwrap_or(false);
            let params_raw = bq_flag_all_vals(args, "--parameter");

            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let mut qparams_val = None;
            if !params_raw.is_empty() {
                let mut qparams = Vec::new();
                for p in params_raw {
                    let parts: Vec<&str> = p.splitn(3, ':').collect();
                    if parts.len() == 3 {
                        qparams.push(json!({
                            "name": parts[0],
                            "parameterType": {"type": if parts[1].is_empty() { "STRING" } else { parts[1] }},
                            "parameterValue": {"value": parts[2]}
                        }));
                    }
                }
                if !qparams.is_empty() {
                    qparams_val = Some(qparams);
                }
            }
            let (url, body, mut needs_results_fetch) = if let Some(dt) = dest_tbl {
                // BigQuery `jobs.query` (QueryRequest) does not support `destinationTable`;
                // use `jobs.insert` (`POST .../jobs`) with `configuration.query.destinationTable`.
                let (dp, dres) = split_bq_project_resource(dt, &proj);
                let Some((dds, dtbl)) = dres.split_once('.') else {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.query".into(),
                        flag: "--destination_table".into(),
                        message: format!(
                            "Invalid destination table '{dt}': expected [project:]dataset.table."
                        ),
                    });
                };
                let _ = encode_bq_seg(dp, "bq.query", "PROJECT_ID")?;
                let _ = encode_bq_seg(dds, "bq.query", "DATASET")?;
                let _ = encode_bq_seg(dtbl, "bq.query", "TABLE")?;
                let mut qcfg = serde_json::Map::new();
                qcfg.insert("query".into(), json!(sql));
                qcfg.insert("useLegacySql".into(), json!(use_legacy_sql));
                qcfg.insert(
                    "destinationTable".into(),
                    json!({"projectId": dp, "datasetId": dds, "tableId": dtbl}),
                );
                if let Some(ref qp) = qparams_val {
                    qcfg.insert("parameterMode".into(), json!("NAMED"));
                    qcfg.insert("queryParameters".into(), json!(qp));
                }
                let mut job_body = serde_json::Map::new();
                job_body.insert("configuration".into(), json!({"query": qcfg}));
                if let Some(l) = loc {
                    job_body.insert("jobReference".into(), json!({"location": l}));
                }
                (
                    format!("{base}bigquery/v2/projects/{enc_proj}/jobs?alt=json"),
                    serde_json::Value::Object(job_body),
                    true,
                )
            } else {
                let mut body_map = serde_json::Map::new();
                body_map.insert("query".into(), json!(sql));
                body_map.insert("useLegacySql".into(), json!(use_legacy_sql));
                if let Some(mr) = max_rows {
                    body_map.insert("maxResults".into(), json!(mr));
                }
                if let Some(l) = loc {
                    body_map.insert("location".into(), json!(l));
                }
                if let Some(ref qp) = qparams_val {
                    body_map.insert("parameterMode".into(), json!("NAMED"));
                    body_map.insert("queryParameters".into(), json!(qp));
                }
                (
                    format!("{base}bigquery/v2/projects/{enc_proj}/queries?alt=json"),
                    serde_json::Value::Object(body_map),
                    false,
                )
            };
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.query", &resp));
            }
            let mut val = resp.json()?;
            if let Some(err_obj) = val.pointer("/status/errorResult").filter(|v| !v.is_null()) {
                let msg = err_obj
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("BigQuery job failed");
                return Err(gcloud_core::GcloudError::CommandError {
                    command: "bq.query".into(),
                    message: msg.to_string(),
                });
            }
            let job_id = val
                .pointer("/jobReference/jobId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let job_loc = val
                .pointer("/jobReference/location")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if val.get("jobComplete").and_then(|v| v.as_bool()) == Some(false) {
                needs_results_fetch = true;
            }
            // Poll getQueryResults until jobComplete == true
            if needs_results_fetch {
                let jid = job_id.as_deref().ok_or_else(|| {
                    gcloud_core::GcloudError::CommandError {
                        command: "bq.query".into(),
                        message: "BigQuery job response missing jobReference.jobId".into(),
                    }
                })?;
                let enc_jid = encode_bq_seg(jid, "bq.query", "JOB_ID")?;
                let mut completed = false;
                for attempt in 0..120 {
                    if attempt > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    let mut q = vec![("alt", "json")];
                    let mr_str = max_rows.map(|m| m.to_string());
                    if let Some(ref mr) = mr_str {
                        q.push(("maxResults", mr.as_str()));
                    }
                    if let Some(ref loc) = job_loc {
                        q.push(("location", loc.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let poll_url = format!("{base}bigquery/v2/projects/{enc_proj}/queries/{enc_jid}?{qs}");
                    let presp = http.api_request(ctx, "GET", &poll_url, Some(&tok), None, None)?;
                    if !presp.is_success() {
                        return Err(format_api_error("bq.query", &presp));
                    }
                    val = presp.json()?;
                    if val.get("jobComplete").and_then(|v| v.as_bool()) == Some(true) {
                        completed = true;
                        break;
                    }
                }
                if !completed {
                    return Err(gcloud_core::GcloudError::CommandError {
                        command: "bq.query".into(),
                        message: format!("Timed out waiting for BigQuery job [{jid}] to complete."),
                    });
                }
            }
            let mut rows = parse_bq_rows(&val);
            let schema_val = val.get("schema").cloned();
            let mut page_token = val
                .get("pageToken")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let mut seen_row_tokens: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut row_pages = 0usize;
            while let (Some(pt), Some(jid)) = (page_token.take(), job_id.as_deref()) {
                row_pages += 1;
                if row_pages > 10_000 || !seen_row_tokens.insert(pt.clone()) {
                    break;
                }
                if let Some(mr) = max_rows
                    && rows.len() >= mr
                {
                    rows.truncate(mr);
                    break;
                }
                let enc_jid = encode_bq_seg(jid, "bq.query", "JOB_ID")?;
                let mut q = vec![("alt", "json"), ("pageToken", pt.as_str())];
                if let Some(ref loc) = job_loc {
                    q.push(("location", loc.as_str()));
                }
                let qs = build_query_string(&q);
                let page_url = format!("{base}bigquery/v2/projects/{enc_proj}/queries/{enc_jid}?{qs}");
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
            if let Some(mr) = max_rows {
                rows.truncate(mr);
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
