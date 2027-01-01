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
    let mut global_location: Option<String> = None;
    let mut sub_args: Vec<String> = Vec::new();

    const SUBCMD_VALUE_FLAGS: &[&str] = &[
        "-n",
        "--max_results",
        "--max_rows",
        "--filter",
        "--location",
        "--description",
        "--default_table_expiration",
        "--default_partition_expiration",
        "--expiration",
        "--schema",
        "--view",
        "--label",
        "--time_partitioning_type",
        "--time_partitioning_field",
        "--time_partitioning_expiration",
        "--clustering_fields",
        "--destination_kms_key",
        "--destination_table",
        "--parameter",
        "--maximum_bytes_billed",
    ];
    let mut i = 0;
    let mut after_double_dash = false;
    let mut seen_sub = false;
    let mut synchronous_mode = true;
    let mut quiet_global = false;
    let mut headless_global = false;
    // R25-S4-10: absl.flags accepts single-dash long flags (`-project_id=...`, `-format=...`, etc.).
    let norm_absl_global = |raw: &str| -> String {
        if raw.starts_with('-') && !raw.starts_with("--") && raw.len() > 2 && raw != "-q" {
            format!("-{raw}")
        } else {
            raw.to_string()
        }
    };
    while i < args.len() {
        let a_raw = &args[i];
        if after_double_dash {
            sub_args.push(a_raw.clone());
            i += 1;
            continue;
        }
        if a_raw == "--" {
            after_double_dash = true;
            sub_args.push(a_raw.clone());
            i += 1;
            continue;
        }
        if seen_sub && SUBCMD_VALUE_FLAGS.contains(&a_raw.as_str()) && i + 1 < args.len() {
            sub_args.push(a_raw.clone());
            sub_args.push(args[i + 1].clone());
            i += 2;
            continue;
        }
        let a_norm = if !seen_sub {
            norm_absl_global(a_raw)
        } else if a_raw.starts_with("-project_id")
            || a_raw.starts_with("-format")
            || a_raw.starts_with("-api")
        {
            format!("-{a_raw}")
        } else {
            a_raw.clone()
        };
        let a = &a_norm;
        if let Some(p) = a.strip_prefix("--project_id=") {
            project = Some(p.to_string());
        } else if a == "--project_id" {
            if i + 1 >= args.len() {
                eprintln!("FATAL Flags parsing error: Missing value for flag {a}");
                return 1;
            }
            i += 1;
            project = Some(args[i].clone());
        } else if let Some(f) = a.strip_prefix("--format=") {
            format = Some(f.to_string());
        } else if a == "--format" {
            if i + 1 >= args.len() {
                eprintln!("FATAL Flags parsing error: Missing value for flag {a}");
                return 1;
            }
            i += 1;
            format = Some(args[i].clone());
        } else if let Some(u) = a.strip_prefix("--api=") {
            api_override = Some(u.to_string());
        } else if a == "--api" {
            if i + 1 >= args.len() {
                eprintln!("FATAL Flags parsing error: Missing value for flag {a}");
                return 1;
            }
            i += 1;
            api_override = Some(args[i].clone());
        } else if !seen_sub && let Some(loc) = a.strip_prefix("--location=") {
            global_location = Some(loc.to_string());
        } else if !seen_sub && a == "--location" {
            if i + 1 >= args.len() {
                eprintln!("FATAL Flags parsing error: Missing value for flag {a}");
                return 1;
            }
            i += 1;
            global_location = Some(args[i].clone());
        } else if !seen_sub
            && matches!(
                a.as_str(),
                "-q" | "--quiet"
                    | "--noquiet"
                    | "--headless"
                    | "--noheadless"
                    | "--synchronous_mode"
                    | "--nosynchronous_mode"
                    | "--debug_mode"
                    | "--nodebug_mode"
                    | "--enable_gdrive"
                    | "--noenable_gdrive"
                    | "--use_gce_service_account"
            )
        {
            match a.as_str() {
                "-q" | "--quiet" => quiet_global = true,
                "--noquiet" => quiet_global = false,
                "--headless" => headless_global = true,
                "--noheadless" => headless_global = false,
                "--synchronous_mode" => synchronous_mode = true,
                "--nosynchronous_mode" => synchronous_mode = false,
                _ => {}
            }
        } else if !seen_sub
            && (a.starts_with("--quiet=")
                || a.starts_with("--headless=")
                || a.starts_with("--synchronous_mode=")
                || a.starts_with("--debug_mode="))
        {
            let (flag_k, val) = a.split_once('=').unwrap();
            match parse_bq_bool_str(a, val) {
                Ok(b) => match flag_k {
                    "--quiet" => quiet_global = b,
                    "--headless" => headless_global = b,
                    "--synchronous_mode" => synchronous_mode = b,
                    _ => {}
                },
                Err(e) => {
                    eprintln!("{e}");
                    return 1;
                }
            }
        } else if !seen_sub
            && (a.starts_with("--apilog=")
                || a.starts_with("--api_version=")
                || a.starts_with("--credential_file=")
                || a.starts_with("--bigqueryrc="))
        {
            // Global string flags accepted before subcommand
        } else if !seen_sub
            && matches!(
                a.as_str(),
                "--apilog" | "--api_version" | "--credential_file" | "--bigqueryrc"
            )
        {
            if i + 1 >= args.len() {
                eprintln!("FATAL Flags parsing error: Missing value for flag {a}");
                return 1;
            }
            i += 1;
        } else if a == "--version" && sub_args.is_empty() {
            println!("This is BigQuery CLI 2.1.42");
            return 0;
        } else if !seen_sub && matches!(a.as_str(), "--help" | "--helpshort") {
            println!(
                "Python script for interacting with BigQuery.\n\nUSAGE: bq [--global_flags] <command> [--command_flags] [args]\n\nCommands: ls, show, mk, rm, cp, update, head, query, load, extract, cancel, wait, version, help"
            );
            return 0;
        } else if !seen_sub && a_raw.starts_with('-') && a_raw != "-" && a_raw != "--" {
            let clean = a_raw
                .trim_start_matches('-')
                .split('=')
                .next()
                .unwrap_or(a_raw);
            eprintln!("FATAL Flags parsing error: Unknown command line flag '{clean}'");
            return 1;
        } else {
            if !a_raw.starts_with('-') {
                seen_sub = true;
            }
            sub_args.push(a_raw.clone());
        }
        i += 1;
    }

    if let Some(ref fmt) = format
        && !matches!(
            fmt.as_str(),
            "none" | "json" | "prettyjson" | "csv" | "sparse" | "pretty"
        )
    {
        eprintln!(
            "FATAL Flags parsing error: flag --format={fmt}: value should be one of <none|json|prettyjson|csv|sparse|pretty>"
        );
        return 1;
    }
    if let Some(ref loc) = global_location
        && !sub_args.is_empty()
        && !sub_args
            .iter()
            .any(|s| s == "--location" || s.starts_with("--location="))
    {
        // Forward global --location to the subcommand args (after subcommand name)
        sub_args.insert(1, format!("--location={loc}"));
    }

    let flags = GlobalFlags {
        project,
        format: format.clone(),
        quiet: quiet_global || headless_global,
        ..Default::default()
    };
    let sub = sub_args.first().map(|s| s.as_str()).unwrap_or("help");
    let ctx = RuntimeContext::new(flags, format!("bq.{sub}"));

    match execute_bq(&ctx, &sub_args, api_override.as_deref(), synchronous_mode) {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            // Upstream `bq` (`absl.flags` / `appcommands`) always exits 1 on errors (never 2).
            if e.exit_code() == 0 { 0 } else { 1 }
        }
    }
}

fn resolve_bq_base(ctx: &RuntimeContext, api_override: Option<&str>) -> String {
    let raw = if let Some(u) = api_override {
        if u.ends_with('/') {
            u.to_string()
        } else {
            format!("{u}/")
        }
    } else if let Ok(emu) = std::env::var("BIGQUERY_EMULATOR_HOST")
        && !emu.is_empty()
    {
        let u = if emu.starts_with("http://") || emu.starts_with("https://") {
            emu
        } else {
            format!("http://{emu}")
        };
        if u.ends_with('/') { u } else { format!("{u}/") }
    } else {
        ctx.resolve_api_base_url("bigquery", BQ_BASE)
    };
    if let Some(stripped) = raw.strip_suffix("bigquery/v2/") {
        if stripped.ends_with('/') {
            stripped.to_string()
        } else {
            format!("{stripped}/")
        }
    } else {
        raw
    }
}

/// Normalize an `absl.flags` single-dash long flag (`-all`, `-max_results=5`, `-nouse_cache`)
/// into its canonical `--` form when its flag head has length > 2.
fn norm_bq_long_tok<'a>(raw: &'a str) -> std::borrow::Cow<'a, str> {
    if raw.starts_with('-') && !raw.starts_with("--") {
        let head = raw.split_once('=').map(|(h, _)| h).unwrap_or(raw);
        if head.len() > 2 {
            return std::borrow::Cow::Owned(format!("-{raw}"));
        }
    }
    std::borrow::Cow::Borrowed(raw)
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
        let a_norm = norm_bq_long_tok(a);
        if value_flags.contains(&a) || value_flags.contains(&a_norm.as_ref()) {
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
    // Use `rsplit_once(':')` so domain-scoped project IDs like `example.com:my-proj:ds.tbl`
    // split into `("example.com:my-proj", "ds.tbl")`.
    if let Some((p, rest)) = spec.rsplit_once(':') {
        let proj = if p.is_empty() { default_proj } else { p };
        (proj, rest)
    } else {
        (default_proj, spec)
    }
}

fn bq_flag_val<'a>(args: &'a [String], names: &[&str], value_flags: &[&str]) -> Option<&'a str> {
    let mut i = 1;
    let mut last: Option<&'a str> = None;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        let a_norm = norm_bq_long_tok(a);
        let a_cmp = a_norm.as_ref();
        let mut matched_eq = false;
        let mut matched_sep = false;
        for &n in names {
            let prefix = format!("{n}=");
            if let Some(v) = a.strip_prefix(&prefix) {
                last = Some(v);
                matched_eq = true;
                break;
            }
            if a_cmp.starts_with(&prefix)
                && let Some((_, v)) = a.split_once('=')
            {
                last = Some(v);
                matched_eq = true;
                break;
            }
            if a == n || a_cmp == n {
                if i + 1 < args.len() {
                    last = Some(args[i + 1].as_str());
                }
                matched_sep = true;
                break;
            }
        }
        if matched_sep {
            i += 2;
            continue;
        }
        if matched_eq {
            i += 1;
            continue;
        }
        if value_flags.contains(&a) || value_flags.contains(&a_cmp) {
            i += 2;
            continue;
        }
        i += 1;
    }
    last
}

fn bq_flag_all_vals<'a>(args: &'a [String], name: &str, value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 1;
    let prefix = format!("{name}=");
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        let a_norm = norm_bq_long_tok(a);
        let a_cmp = a_norm.as_ref();
        if let Some(v) = a.strip_prefix(&prefix) {
            out.push(v);
            i += 1;
        } else if a_cmp.starts_with(&prefix)
            && let Some((_, v)) = a.split_once('=')
        {
            out.push(v);
            i += 1;
        } else if a == name || a_cmp == name {
            if i + 1 < args.len() {
                out.push(args[i + 1].as_str());
            }
            i += 2;
        } else if value_flags.contains(&a) || value_flags.contains(&a_cmp) {
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn parse_bq_bool_str(flag_tok: &str, raw: &str) -> gcloud_core::Result<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "t" => Ok(true),
        "false" | "0" | "f" => Ok(false),
        _ => Err(gcloud_core::GcloudError::Message(format!(
            "FATAL Flags parsing error: flag {flag_tok}: ('Non-boolean argument to boolean flag', '{raw}')"
        ))),
    }
}

fn validate_bq_subcmd_flags(
    args: &[String],
    value_flags: &[&str],
    bool_flags: &[&str],
    short_bool_chars: &[char],
) -> gcloud_core::Result<()> {
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        let a_norm = norm_bq_long_tok(a);
        let a_cmp = a_norm.as_ref();
        if value_flags.contains(&a) || value_flags.contains(&a_cmp) {
            if i + 1 >= args.len() {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "FATAL Flags parsing error: flag {a} requires a value."
                )));
            }
            i += 2;
            continue;
        }
        if let Some((flag_name, val)) = a_cmp.split_once('=') {
            let raw_head = a.split_once('=').map(|(h, _)| h).unwrap_or(a);
            if value_flags.contains(&flag_name) || value_flags.contains(&raw_head) {
                i += 1;
                continue;
            }
            if bool_flags.contains(&flag_name) && !flag_name.starts_with("--no") {
                let _ = parse_bq_bool_str(a, val)?;
                i += 1;
                continue;
            }
            if a.starts_with('-') {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "FATAL Flags parsing error: Unknown command line flag '{raw_head}'"
                )));
            }
        }
        let is_neg_bool = a_cmp.strip_prefix("--no").is_some_and(|rest| {
            bool_flags
                .iter()
                .any(|bf| bf.strip_prefix("--") == Some(rest))
        });
        if bool_flags.contains(&a) || bool_flags.contains(&a_cmp) || is_neg_bool {
            i += 1;
            continue;
        }
        if a.starts_with('-') && !a.starts_with("--") && a.len() >= 2 {
            let all_ok = a[1..].chars().all(|c| short_bool_chars.contains(&c));
            if all_ok {
                i += 1;
                continue;
            }
        }
        if a.starts_with('-') && a != "-" {
            return Err(gcloud_core::GcloudError::Message(format!(
                "FATAL Flags parsing error: Unknown command line flag '{a}'"
            )));
        }
        i += 1;
    }
    Ok(())
}

fn bq_display_options(
    ctx: &RuntimeContext,
    table_spec: &str,
    csv_cols: &str,
    default_fmt: &str,
) -> DisplayOptions {
    let mapped = match ctx.flags.format.as_deref().map(|s| s.trim()) {
        None | Some("") => None,
        Some(f) if f.eq_ignore_ascii_case("prettyjson") || f.eq_ignore_ascii_case("json") => {
            Some("json".to_string())
        }
        Some(f) if f.eq_ignore_ascii_case("csv") => {
            if csv_cols.is_empty() {
                Some("csv".to_string())
            } else {
                Some(format!("csv({csv_cols})"))
            }
        }
        Some(f) if f.eq_ignore_ascii_case("pretty") || f.eq_ignore_ascii_case("sparse") => {
            Some(table_spec.to_string())
        }
        Some(other) => Some(other.to_string()),
    };
    DisplayOptions {
        format: mapped,
        default_format: default_fmt.to_string(),
        ..Default::default()
    }
}

fn bq_format_epoch_ms(v: &Value) -> String {
    let ms_opt = v
        .as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()));
    if let Some(ms) = ms_opt
        && let Some(dt) = chrono::DateTime::from_timestamp_millis(ms)
    {
        return dt
            .with_timezone(&chrono::Local)
            .format("%d %b %H:%M:%S")
            .to_string();
    }
    v.as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| v.to_string())
}

fn bq_format_timedelta_ms(diff_ms: i64) -> String {
    let neg = diff_ms < 0;
    let abs_ms = diff_ms.unsigned_abs();
    let total_secs = abs_ms / 1000;
    let rem_ms = abs_ms % 1000;
    let days = total_secs / 86_400;
    let rem_secs = total_secs % 86_400;
    let hours = rem_secs / 3600;
    let mins = (rem_secs % 3600) / 60;
    let secs = rem_secs % 60;
    let prefix = if neg { "-" } else { "" };
    let day_part = if days == 1 {
        "1 day, ".to_string()
    } else if days > 1 {
        format!("{days} days, ")
    } else {
        String::new()
    };
    if rem_ms > 0 {
        format!("{prefix}{day_part}{hours}:{mins:02}:{secs:02}.{rem_ms:03}000")
    } else {
        format!("{prefix}{day_part}{hours}:{mins:02}:{secs:02}")
    }
}

fn bq_format_labels(v: Option<&Value>) -> String {
    let Some(obj) = v.and_then(|x| x.as_object()) else {
        return String::new();
    };
    obj.iter()
        .map(|(k, val)| {
            let vs = val
                .as_str()
                .map(|s| s.to_string())
                .unwrap_or_else(|| val.to_string());
            format!("{k}:{vs}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn bq_format_time_partitioning(v: &Value) -> String {
    let Some(tp) = v.get("timePartitioning").and_then(|x| x.as_object()) else {
        return String::new();
    };
    let mut s = tp
        .get("type")
        .and_then(|x| x.as_str())
        .unwrap_or("DAY")
        .to_string();
    let mut extra = Vec::new();
    if let Some(f) = tp.get("field").and_then(|x| x.as_str()) {
        extra.push(format!("field: {f}"));
    }
    if let Some(exp) = tp.get("expirationMs").and_then(|x| {
        x.as_i64()
            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
    }) {
        extra.push(format!("expirationMs: {exp}"));
    }
    if !extra.is_empty() {
        s.push_str(&format!(" ({})", extra.join(", ")));
    }
    s
}

fn bq_format_clustering(v: &Value) -> String {
    v.pointer("/clustering/fields")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn bq_format_acl(acl: &[Value]) -> String {
    use std::collections::BTreeMap;
    type AclKey = (String, Vec<(String, String)>);
    let mut entries: BTreeMap<AclKey, Vec<String>> = BTreeMap::new();
    for raw in acl {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        if let Some(view) = obj.get("view").and_then(|v| v.as_object()) {
            let p = view.get("projectId").and_then(|v| v.as_str()).unwrap_or("");
            let d = view.get("datasetId").and_then(|v| v.as_str()).unwrap_or("");
            let t = view.get("tableId").and_then(|v| v.as_str()).unwrap_or("");
            entries
                .entry(("VIEW".to_string(), Vec::new()))
                .or_default()
                .push(format!("{p}:{d}.{t}"));
        } else if let Some(ds) = obj.get("dataset").and_then(|v| v.as_object()) {
            let ds_ref = ds.get("dataset").and_then(|v| v.as_object());
            let p = ds_ref
                .and_then(|r| r.get("projectId"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let d = ds_ref
                .and_then(|r| r.get("datasetId"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if let Some(targets) = ds.get("targetTypes").and_then(|v| v.as_array()) {
                for t in targets {
                    if let Some(ts) = t.as_str() {
                        entries
                            .entry((format!("All {ts} in DATASET"), Vec::new()))
                            .or_default()
                            .push(format!("{p}:{d}"));
                    }
                }
            }
        } else if let Some(rt) = obj.get("routine").and_then(|v| v.as_object()) {
            let p = rt.get("projectId").and_then(|v| v.as_str()).unwrap_or("");
            let d = rt.get("datasetId").and_then(|v| v.as_str()).unwrap_or("");
            let r = rt.get("routineId").and_then(|v| v.as_str()).unwrap_or("");
            let rref = format!("{p}:{d}.{r}");
            if let Some(role) = obj.get("role").and_then(|v| v.as_str()) {
                entries
                    .entry((role.to_string(), Vec::new()))
                    .or_default()
                    .push(format!("ROUTINE: {rref}"));
            } else {
                entries
                    .entry(("ROUTINE".to_string(), Vec::new()))
                    .or_default()
                    .push(rref);
            }
        } else if let Some(role) = obj.get("role").and_then(|v| v.as_str()) {
            let cond: Vec<(String, String)> = obj
                .get("condition")
                .and_then(|c| c.as_object())
                .map(|cm| {
                    cm.iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                v.as_str()
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| v.to_string()),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (k, v) in obj {
                if matches!(
                    k.as_str(),
                    "role" | "condition" | "view" | "dataset" | "routine"
                ) {
                    continue;
                }
                if let Some(val_s) = v.as_str() {
                    entries
                        .entry((role.to_string(), cond.clone()))
                        .or_default()
                        .push(val_s.to_string());
                }
            }
        }
    }
    let original_roles = [
        ("OWNER", "Owners"),
        ("WRITER", "Writers"),
        ("READER", "Readers"),
        ("VIEW", "Authorized Views"),
    ];
    let mut lines = Vec::new();
    for (role, label) in original_roles {
        if let Some(mut members) = entries.remove(&(role.to_string(), Vec::new())) {
            members.sort();
            lines.push(format!("{label}:"));
            lines.push(
                members
                    .iter()
                    .map(|m| format!("  {m}"))
                    .collect::<Vec<_>>()
                    .join(",\n"),
            );
        }
    }
    for ((role, cond), mut members) in entries {
        members.sort();
        let label = original_roles
            .iter()
            .find(|(r, _)| *r == role)
            .map(|(_, l)| *l)
            .unwrap_or(role.as_str());
        lines.push(format!("{label}:"));
        lines.push(
            members
                .iter()
                .map(|m| format!("  {m}"))
                .collect::<Vec<_>>()
                .join(",\n"),
        );
        if !cond.is_empty() {
            lines.push("    condition:".to_string());
            for (k, v) in cond {
                lines.push(format!("      {k}: {v}"));
            }
        }
    }
    lines.join("\n")
}

fn bq_format_schema(schema: &Value) -> String {
    fn print_fields(fields: &[Value], indent: usize, out: &mut Vec<String>) {
        let prefix = "|  ".repeat(indent);
        for f in fields {
            let name = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let ty = f.get("type").and_then(|v| v.as_str()).unwrap_or("STRING");
            let junction = if ty != "RECORD" { "|" } else { "+" };
            let mut entry = format!("{junction}- {name}: {}", ty.to_ascii_lowercase());
            if let Some(ml) = f.get("maxLength") {
                let mls = ml
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| ml.to_string());
                entry.push_str(&format!("({mls})"));
            } else if let Some(prec) = f.get("precision") {
                let ps = prec
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| prec.to_string());
                if let Some(scale) = f.get("scale") {
                    let ss = scale
                        .as_str()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| scale.to_string());
                    entry.push_str(&format!("({ps}, {ss})"));
                } else {
                    entry.push_str(&format!("({ps})"));
                }
                if let Some(rm) = f.get("roundingMode").and_then(|v| v.as_str()) {
                    entry.push_str(&format!(" options(rounding_mode=\"{rm}\")"));
                }
            }
            let mode = f.get("mode").and_then(|v| v.as_str()).unwrap_or("NULLABLE");
            if mode != "NULLABLE" {
                entry.push_str(&format!(" ({})", mode.to_ascii_lowercase()));
            }
            out.push(format!("{prefix}{entry}"));
            if let Some(sub) = f.get("fields").and_then(|v| v.as_array()) {
                print_fields(sub, indent + 1, out);
            }
        }
    }
    let Some(fields) = schema.get("fields").and_then(|v| v.as_array()) else {
        return String::new();
    };
    let mut out = Vec::new();
    print_fields(fields, 0, &mut out);
    out.join("\n")
}

fn render_bq_sparse_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    // Exact port of upstream `platform/bq/table_formatter.py:SparsePrettyFormatter`
    // (`junction_char=' '`, `vertical_char=' '`, centered headers, left-aligned cells,
    // 3-space inter-column gap, 2-space outer margins, multi-line cell support).
    if headers.is_empty() || rows.is_empty() {
        return String::new();
    }
    let mut widths: Vec<usize> = headers
        .iter()
        .map(|h| h.lines().map(|l| l.chars().count()).max().unwrap_or(0))
        .collect();
    for r in rows {
        for (i, cell) in r.iter().enumerate() {
            if i < widths.len() {
                for line in cell.lines() {
                    widths[i] = widths[i].max(line.chars().count());
                }
            }
        }
    }
    let pad_center = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        let left = rem / 2;
        let right = rem - left;
        format!(" {}{}{} ", " ".repeat(left), s, " ".repeat(right))
    };
    let pad_left = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        format!(" {}{} ", s, " ".repeat(rem))
    };
    let pad_right = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        format!(" {}{} ", " ".repeat(rem), s)
    };
    render_bq_sparse_table_impl(headers, rows, None, pad_center, pad_left, pad_right)
}

fn render_bq_sparse_table_with_types(
    headers: &[&str],
    col_types: &[String],
    rows: &[Vec<String>],
) -> String {
    if headers.is_empty() || rows.is_empty() {
        return String::new();
    }
    let mut widths: Vec<usize> = headers
        .iter()
        .map(|h| h.lines().map(|l| l.chars().count()).max().unwrap_or(0))
        .collect();
    for r in rows {
        for (i, cell) in r.iter().enumerate() {
            if i < widths.len() {
                let w = cell.lines().map(|l| l.chars().count()).max().unwrap_or(0);
                widths[i] = widths[i].max(w);
            }
        }
    }
    let pad_center = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        let left = rem / 2;
        let right = rem - left;
        format!(" {}{}{} ", " ".repeat(left), s, " ".repeat(right))
    };
    let pad_left = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        format!(" {}{} ", s, " ".repeat(rem))
    };
    let pad_right = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        format!(" {}{} ", " ".repeat(rem), s)
    };
    render_bq_sparse_table_impl(
        headers,
        rows,
        Some((col_types, &widths)),
        pad_center,
        pad_left,
        pad_right,
    )
}

fn render_bq_sparse_table_impl<FC, FL, FR>(
    headers: &[&str],
    rows: &[Vec<String>],
    types_and_widths: Option<(&[String], &[usize])>,
    pad_center: FC,
    pad_left: FL,
    pad_right: FR,
) -> String
where
    FC: Fn(&str, usize) -> String,
    FL: Fn(&str, usize) -> String,
    FR: Fn(&str, usize) -> String,
{
    let computed_widths: Vec<usize>;
    let widths: &[usize] = if let Some((_, w)) = types_and_widths {
        w
    } else {
        computed_widths = {
            let mut w: Vec<usize> = headers
                .iter()
                .map(|h| h.lines().map(|l| l.chars().count()).max().unwrap_or(0))
                .collect();
            for r in rows {
                for (i, cell) in r.iter().enumerate() {
                    if i < w.len() {
                        let cw = cell.lines().map(|l| l.chars().count()).max().unwrap_or(0);
                        w[i] = w[i].max(cw);
                    }
                }
            }
            w
        };
        &computed_widths
    };
    let col_types = types_and_widths.map(|(ct, _)| ct);
    let mut out = String::new();
    // Header lines (centered)
    let hdr_lines: Vec<Vec<&str>> = headers
        .iter()
        .map(|h| {
            let ls: Vec<&str> = h.lines().collect();
            if ls.is_empty() { vec![""] } else { ls }
        })
        .collect();
    let hdr_h = hdr_lines.iter().map(|ls| ls.len()).max().unwrap_or(1);
    for li in 0..hdr_h {
        out.push(' ');
        for (i, ls) in hdr_lines.iter().enumerate() {
            let text = ls.get(li).copied().unwrap_or("");
            out.push_str(&pad_center(text, widths[i]));
            out.push(' ');
        }
        out.push('\n');
    }
    // Dashed separator row (`' '.join([''] + ['-'*(w+2) ...] + [''])`)
    out.push(' ');
    for w in widths {
        out.push_str(&"-".repeat(w + 2));
        out.push(' ');
    }
    out.push('\n');
    // Data rows (upstream `table_formatter.py`: left-align STRING, right-align all other types)
    for r in rows {
        let cell_lines: Vec<Vec<&str>> = (0..headers.len())
            .map(|i| {
                let s = r.get(i).map(|x| x.as_str()).unwrap_or("");
                let ls: Vec<&str> = s.lines().collect();
                if ls.is_empty() { vec![""] } else { ls }
            })
            .collect();
        let row_h = cell_lines.iter().map(|ls| ls.len()).max().unwrap_or(1);
        for li in 0..row_h {
            out.push(' ');
            for (i, ls) in cell_lines.iter().enumerate() {
                let text = ls.get(li).copied().unwrap_or("");
                let right_align = col_types
                    .and_then(|ct| ct.get(i))
                    .is_some_and(|t| t != "STRING");
                if right_align {
                    out.push_str(&pad_right(text, widths[i]));
                } else {
                    out.push_str(&pad_left(text, widths[i]));
                }
                out.push(' ');
            }
            out.push('\n');
        }
    }
    out
}

fn format_bq_list_output(
    ctx: &RuntimeContext,
    items: Vec<Value>,
    headers: &[&str],
    extract_row: impl Fn(&Value) -> Vec<String>,
    csv_cols: &str,
) -> String {
    let explicit_fmt = ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    // Upstream `platform/bq/frontend/command_list.py:702-709`: skip printing entirely when
    // `results` is empty (emitting empty stdout even for `--format=json`/`prettyjson`).
    if items.is_empty() {
        return String::new();
    }
    match explicit_fmt.as_deref() {
        Some("none") => return String::new(),
        Some("json") => {
            let sorted: Vec<Value> = items.iter().map(gcloud_format::sort_json_keys).collect();
            return format!(
                "{}\n",
                serde_json::to_string(&sorted).unwrap_or_else(|_| "[]".into())
            );
        }
        Some("prettyjson") => {
            let sorted: Vec<Value> = items.iter().map(gcloud_format::sort_json_keys).collect();
            return format!(
                "{}\n",
                serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "[]".into())
            );
        }
        _ => {}
    }
    match explicit_fmt.as_deref() {
        Some("none" | "json" | "prettyjson") => unreachable!(),
        Some("csv") => {
            let _ = csv_cols;
            String::new()
        }
        Some("pretty") => {
            let col_names: Vec<String> = headers.iter().map(|s| (*s).to_string()).collect();
            let col_types: Vec<String> = vec!["STRING".to_string(); col_names.len()];
            let obj_rows: Vec<Value> = items
                .iter()
                .map(|it| {
                    let cells = extract_row(it);
                    let mut m = serde_json::Map::new();
                    for (idx, h) in headers.iter().enumerate() {
                        m.insert(
                            (*h).to_string(),
                            Value::String(cells.get(idx).cloned().unwrap_or_default()),
                        );
                    }
                    Value::Object(m)
                })
                .collect();
            render_bq_pretty_table(&col_names, &col_types, &obj_rows)
        }
        None | Some("sparse") => {
            let rows: Vec<Vec<String>> = items.iter().map(extract_row).collect();
            render_bq_sparse_table(headers, &rows)
        }
        _ => {
            let opts = bq_display_options(ctx, "json", csv_cols, "json");
            format_list(items, &opts)
        }
    }
}

fn format_bq_show_output(ctx: &RuntimeContext, val: &Value) -> String {
    let explicit_fmt = ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    match explicit_fmt.as_deref() {
        Some("none") => String::new(),
        Some("json") => {
            let sorted = gcloud_format::sort_json_keys(val);
            format!(
                "{}\n",
                serde_json::to_string(&sorted).unwrap_or_else(|_| "{}".into())
            )
        }
        Some("prettyjson") => {
            let sorted = gcloud_format::sort_json_keys(val);
            format!(
                "{}\n",
                serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "{}".into())
            )
        }
        None | Some("sparse") | Some("pretty") => {
            let is_pretty = explicit_fmt.as_deref() == Some("pretty");
            let render_kv_table = |cols: &[(&str, String)]| -> String {
                let hdrs: Vec<&str> = cols.iter().map(|(h, _)| *h).collect();
                let vals: Vec<String> = cols.iter().map(|(_, v)| v.clone()).collect();
                if is_pretty {
                    let cn: Vec<String> = hdrs.iter().map(|s| (*s).to_string()).collect();
                    let ct = vec!["STRING".to_string(); cn.len()];
                    let mut m = serde_json::Map::new();
                    for (h, v) in cols {
                        m.insert((*h).to_string(), Value::String(v.clone()));
                    }
                    render_bq_pretty_table(&cn, &ct, &[Value::Object(m)])
                } else {
                    render_bq_sparse_table(&hdrs, &[vals])
                }
            };
            let kind = val.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if kind == "bigquery#dataset" || val.get("datasetReference").is_some() {
                let last_mod = val
                    .get("lastModifiedTime")
                    .map(bq_format_epoch_ms)
                    .unwrap_or_default();
                let acls = val
                    .get("access")
                    .and_then(|v| v.as_array())
                    .map(|arr| bq_format_acl(arr))
                    .unwrap_or_default();
                let labels = bq_format_labels(val.get("labels"));
                let mut cols: Vec<(&str, String)> = vec![
                    ("Last modified", last_mod),
                    ("ACLs", acls),
                    ("Labels", labels),
                ];
                if let Some(kms) = val
                    .pointer("/defaultEncryptionConfiguration/kmsKeyName")
                    .and_then(|v| v.as_str())
                {
                    cols.push(("kmsKeyName", kms.to_string()));
                }
                if let Some(ty) = val.get("type").and_then(|v| v.as_str()) {
                    cols.push(("Type", ty.to_string()));
                }
                if let Some(mtt) = val.get("maxTimeTravelHours") {
                    cols.push((
                        "Max time travel (Hours)",
                        mtt.as_str()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| mtt.to_string()),
                    ));
                }
                let tbl = render_kv_table(&cols);
                format!("Dataset {id}\n\n{tbl}\n")
            } else if kind == "bigquery#table" || val.get("tableReference").is_some() {
                let str_num = |k: &str| -> String {
                    val.get(k)
                        .and_then(|v| {
                            v.as_str()
                                .map(str::to_string)
                                .or_else(|| v.as_i64().map(|n| n.to_string()))
                        })
                        .unwrap_or_default()
                };
                let last_mod = val
                    .get("lastModifiedTime")
                    .map(bq_format_epoch_ms)
                    .unwrap_or_default();
                let schema_s = val.get("schema").map(bq_format_schema).unwrap_or_default();
                let expiration = val
                    .get("expirationTime")
                    .map(bq_format_epoch_ms)
                    .unwrap_or_default();
                let tp = bq_format_time_partitioning(val);
                let clustering = bq_format_clustering(val);
                let labels = bq_format_labels(val.get("labels"));
                let tbl_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("TABLE");
                let mut cols: Vec<(&str, String)> = if tbl_type == "VIEW" {
                    vec![
                        ("Last modified", last_mod),
                        ("Schema", schema_s),
                        ("Type", tbl_type.to_string()),
                        ("Expiration", expiration),
                    ]
                } else if tbl_type == "EXTERNAL" {
                    let uris = val
                        .pointer("/externalDataConfiguration/sourceUris")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len().to_string())
                        .unwrap_or_default();
                    vec![
                        ("Last modified", last_mod),
                        ("Schema", schema_s),
                        ("Type", tbl_type.to_string()),
                        ("Total URIs", uris),
                        ("Expiration", expiration),
                    ]
                } else {
                    vec![
                        ("Last modified", last_mod),
                        ("Schema", schema_s),
                        ("Total Rows", str_num("numRows")),
                        ("Total Bytes", str_num("numBytes")),
                        ("Expiration", expiration),
                        ("Time Partitioning", tp),
                        ("Clustered Fields", clustering),
                        ("Total Logical Bytes", str_num("numTotalLogicalBytes")),
                        ("Total Physical Bytes", str_num("numTotalPhysicalBytes")),
                    ]
                };
                cols.push(("Labels", labels));
                if let Some(kms) = val
                    .pointer("/encryptionConfiguration/kmsKeyName")
                    .and_then(|v| v.as_str())
                {
                    cols.push(("kmsKeyName", kms.to_string()));
                }
                let tbl = render_kv_table(&cols);
                format!("Table {id}\n\n{tbl}\n")
            } else if kind == "bigquery#job" || val.get("jobReference").is_some() {
                let job_id_display = if !id.is_empty() {
                    id.to_string()
                } else {
                    let jp = val
                        .pointer("/jobReference/projectId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let jid = val
                        .pointer("/jobReference/jobId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let jloc = val
                        .pointer("/jobReference/location")
                        .and_then(|v| v.as_str());
                    match jloc {
                        Some(l) if !l.is_empty() => format!("{jp}:{l}.{jid}"),
                        _ => format!("{jp}:{jid}"),
                    }
                };
                let job_type = val
                    .get("configuration")
                    .and_then(|v| v.as_object())
                    .and_then(|cfg| {
                        ["query", "load", "extract", "copy"]
                            .into_iter()
                            .find(|k| cfg.contains_key(*k))
                    })
                    .unwrap_or("unknown")
                    .to_string();
                let raw_state = val
                    .pointer("/status/state")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let state = if raw_state == "DONE" {
                    if val.pointer("/status/errorResult").is_some() {
                        "FAILURE".to_string()
                    } else {
                        "SUCCESS".to_string()
                    }
                } else {
                    raw_state.to_string()
                };
                let start_ms = val.pointer("/statistics/startTime").and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                });
                let end_ms = val.pointer("/statistics/endTime").and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                });
                let start_time = val
                    .pointer("/statistics/startTime")
                    .map(bq_format_epoch_ms)
                    .unwrap_or_default();
                let duration = match (start_ms, end_ms) {
                    (Some(s), Some(e)) => bq_format_timedelta_ms(e - s),
                    _ => String::new(),
                };
                let user_email = val
                    .get("user_email")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let str_ptr = |ptr: &str| -> String {
                    val.pointer(ptr)
                        .and_then(|v| {
                            v.as_str()
                                .map(str::to_string)
                                .or_else(|| v.as_i64().map(|n| n.to_string()))
                        })
                        .unwrap_or_default()
                };
                let bytes_processed = str_ptr("/statistics/query/totalBytesProcessed");
                let bytes_billed = str_ptr("/statistics/query/totalBytesBilled");
                let billing_tier = str_ptr("/statistics/query/billingTier");
                let labels = bq_format_labels(val.pointer("/configuration/labels"));
                let cols: Vec<(&str, String)> = vec![
                    ("Job Type", job_type),
                    ("State", state),
                    ("Start Time", start_time),
                    ("Duration", duration),
                    ("User Email", user_email),
                    ("Bytes Processed", bytes_processed),
                    ("Bytes Billed", bytes_billed),
                    ("Billing Tier", billing_tier),
                    ("Labels", labels),
                ];
                let tbl = render_kv_table(&cols);
                format!("Job {job_id_display}\n\n{tbl}\n")
            } else {
                let opts = bq_display_options(ctx, "json", "", "json");
                format_single(val, &opts)
            }
        }
        Some("csv") => render_bq_show_csv(val),
        _ => {
            let opts = bq_display_options(ctx, "json", "", "json");
            format_single(val, &opts)
        }
    }
}

fn bq_py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            let escaped = s.replace('\\', "\\\\").replace('\'', "\\'");
            format!("'{escaped}'")
        }
        Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(bq_py_repr).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, mv)| {
                    let ek = k.replace('\\', "\\\\").replace('\'', "\\'");
                    format!("'{ek}': {}", bq_py_repr(mv))
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn bq_csv_escape(cell: &str) -> String {
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

fn render_bq_show_csv(val: &Value) -> String {
    let Some(map) = val.as_object() else {
        return String::new();
    };
    if map.is_empty() {
        return String::new();
    }
    let headers: Vec<String> = map.keys().map(|k| bq_csv_escape(k)).collect();
    let cells: Vec<String> = map
        .values()
        .map(|v| {
            let s = match v {
                Value::Null => String::new(),
                Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
                Value::Number(n) => n.to_string(),
                Value::String(st) => st.clone(),
                other => bq_py_repr(other),
            };
            bq_csv_escape(&s)
        })
        .collect();
    format!("{}\n{}\n", headers.join(","), cells.join(","))
}

fn bq_bool_flag(
    args: &[String],
    names: &[&str],
    value_flags: &[&str],
) -> gcloud_core::Result<Option<bool>> {
    let mut last: Option<bool> = None;
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        if value_flags.contains(&a) || value_flags.contains(&norm_bq_long_tok(a).as_ref()) {
            i += 2;
            continue;
        }
        let a_norm = norm_bq_long_tok(a);
        let a_cmp = a_norm.as_ref();
        for &name in names {
            if a == name || a_cmp == name {
                last = Some(true);
                break;
            }
            if let Some(v) = a_cmp.strip_prefix(&format!("{name}=")) {
                last = Some(parse_bq_bool_str(a, v)?);
                break;
            }
            if let Some(rest) = name.strip_prefix("--")
                && a_cmp == format!("--no{rest}")
            {
                last = Some(false);
                break;
            }
        }
        i += 1;
    }
    Ok(last)
}

fn check_bq_job_errors(val: &Value) -> gcloud_core::Result<()> {
    if let Some(err_obj) = val.pointer("/status/errorResult").filter(|v| !v.is_null()) {
        let msg = err_obj
            .get("message")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| err_obj.to_string());
        return Err(gcloud_core::GcloudError::CommandError {
            command: "bq.query".into(),
            message: msg,
        });
    }
    if let Some(errs) = val
        .get("errors")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        let msg = errs[0]
            .get("message")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| errs[0].to_string());
        return Err(gcloud_core::GcloudError::CommandError {
            command: "bq.query".into(),
            message: msg,
        });
    }
    Ok(())
}

fn parse_bq_schema_arg(raw: &str) -> gcloud_core::Result<Vec<serde_json::Value>> {
    if let Ok(content) = std::fs::read_to_string(raw)
        && let Ok(serde_json::Value::Array(arr)) =
            serde_json::from_str::<serde_json::Value>(&content)
    {
        return Ok(arr);
    }
    if raw.trim_start().starts_with('[')
        && let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw)
    {
        return Ok(arr);
    }
    let mut fields = Vec::new();
    for col in raw.split(',') {
        let col = col.trim();
        if col.is_empty() {
            continue;
        }
        if col.matches(':').count() > 1 {
            return Err(gcloud_core::GcloudError::InvalidArgument {
                command: "bq.mk".into(),
                flag: "--schema".into(),
                message: format!("Invalid schema entry '{col}': expected name[:type]."),
            });
        }
        let (name_raw, ty_raw) = col.split_once(':').unwrap_or((col, "STRING"));
        let name = name_raw.trim();
        if name.is_empty() {
            return Err(gcloud_core::GcloudError::InvalidArgument {
                command: "bq.mk".into(),
                flag: "--schema".into(),
                message: format!("Invalid schema entry '{col}': field name must not be empty."),
            });
        }
        let ty = if ty_raw.trim().is_empty() {
            "STRING".to_string()
        } else {
            ty_raw.trim().to_ascii_uppercase()
        };
        fields.push(json!({"name": name, "type": ty}));
    }
    Ok(fields)
}

fn execute_bq(
    ctx: &RuntimeContext,
    args: &[String],
    api_override: Option<&str>,
    synchronous_mode: bool,
) -> gcloud_core::Result<String> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok("This is BigQuery CLI 2.1.42\n".to_string()),
        "help" | "--help" | "-h" => Ok(
            "BigQuery CLI (gcloud-rs native Rust implementation)\n\nCommands:\n  ls [DATASET]      List datasets or tables\n  show RESOURCE     Show dataset, table, or job details\n  mk DATASET        Create a dataset\n  rm DATASET        Delete a dataset\n  query SQL         Execute a SQL query\n  version           Show bq version\n"
                .to_string(),
        ),
        "ls" => {
            let ls_value_flags = [
                "-n",
                "--max_results",
                "--filter",
                "--project_id",
                "--format",
                "--min_creation_time",
                "--max_creation_time",
                "--location",
            ];
            let ls_bool_flags = [
                "-j",
                "--jobs",
                "-a",
                "--all",
                "-p",
                "--projects",
                "-d",
                "--datasets",
                "--models",
                "--routines",
                "--transfers",
                "--connections",
                "--reservation",
                "--capacity_commitment",
                "--reservation_assignment",
            ];
            validate_bq_subcmd_flags(
                args,
                &ls_value_flags,
                &ls_bool_flags,
                &['j', 'a', 'p', 'd'],
            )?;
            let max_results = bq_flag_val(args, &["-n", "--max_results"], &ls_value_flags);
            if let Some(mr) = max_results
                && mr.trim().parse::<usize>().is_err()
            {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "FATAL Flags parsing error: flag --max_results={mr}: invalid literal for int() with base 10: '{mr}'"
                )));
            }
            let filter_val = bq_flag_val(args, &["--filter"], &ls_value_flags);
            let min_creation_time =
                bq_flag_val(args, &["--min_creation_time"], &ls_value_flags);
            let max_creation_time =
                bq_flag_val(args, &["--max_creation_time"], &ls_value_flags);
            let list_jobs =
                bq_bool_flag(args, &["-j", "--jobs"], &ls_value_flags)?.unwrap_or(false);
            let list_all =
                bq_bool_flag(args, &["-a", "--all"], &ls_value_flags)?.unwrap_or(false);
            let list_projects =
                bq_bool_flag(args, &["-p", "--projects"], &ls_value_flags)?.unwrap_or(false);
            let list_datasets =
                bq_bool_flag(args, &["-d", "--datasets"], &ls_value_flags)?.unwrap_or(false);
            let list_models =
                bq_bool_flag(args, &["--models"], &ls_value_flags)?.unwrap_or(false);
            let list_routines =
                bq_bool_flag(args, &["--routines"], &ls_value_flags)?.unwrap_or(false);
            for unsupported in [
                "--transfers",
                "--connections",
                "--reservation",
                "--capacity_commitment",
                "--reservation_assignment",
            ] {
                if bq_bool_flag(args, &[unsupported], &ls_value_flags)?.unwrap_or(false) {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.ls".into(),
                        flag: unsupported.into(),
                        message: format!(
                            "Unsupported BigQuery list resource flag '{unsupported}' in bq ls."
                        ),
                    });
                }
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);

            if list_projects {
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
                    let url = format!("{base}bigquery/v2/projects?{qs}");
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get("projects").and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    if max_results.is_none() {
                        break;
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
                return Ok(format_bq_list_output(
                    ctx,
                    items,
                    &["projectId", "friendlyName"],
                    |it| {
                        vec![
                            it.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                            it.get("friendlyName")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                        ]
                    },
                    "id:label=projectId,friendlyName",
                ));
            }
            let pos = bq_positionals(args, &ls_value_flags);
            let explicit_proj_spec = if list_jobs || list_datasets {
                pos.first()
                    .copied()
                    .map(|s| s.strip_suffix(':').unwrap_or(s))
                    .is_some_and(|p| !p.is_empty())
            } else {
                pos.first().copied().is_some_and(|spec| {
                    spec.rsplit_once(':')
                        .map(|(p, _)| !p.is_empty())
                        .unwrap_or(false)
                })
            };
            let proj = if explicit_proj_spec {
                String::new()
            } else {
                ctx.require_project()?
            };
            let (target_proj, target_ds) = if list_jobs || list_datasets {
                match pos.first().copied() {
                    Some(spec) => {
                        let p = spec.strip_suffix(':').unwrap_or(spec);
                        (if p.is_empty() { proj.as_str() } else { p }, None)
                    }
                    None => (proj.as_str(), None),
                }
            } else {
                match pos.first().copied() {
                    Some(spec) if spec.ends_with(':') => {
                        let p = spec.strip_suffix(':').unwrap_or(spec);
                        (if p.is_empty() { proj.as_str() } else { p }, None)
                    }
                    Some(spec) => {
                        if let Some((p, d)) = spec.rsplit_once(':') {
                            (if p.is_empty() { proj.as_str() } else { p }, Some(d))
                        } else {
                            (proj.as_str(), Some(spec))
                        }
                    }
                    None => (proj.as_str(), None),
                }
            };
            let enc_proj = encode_bq_seg(target_proj, "bq.ls", "PROJECT_ID")?;

            if list_jobs {
                let mut items = Vec::new();
                let mut page_token: Option<String> = None;
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json"), ("projection", "full")];
                    if let Some(mr) = max_results {
                        q.push(("maxResults", mr));
                    }
                    if list_all {
                        q.push(("allUsers", "true"));
                    }
                    if let Some(mct) = min_creation_time {
                        q.push(("minCreationTime", mct));
                    }
                    if let Some(mct) = max_creation_time {
                        q.push(("maxCreationTime", mct));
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
                    if max_results.is_none() {
                        break;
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
                return Ok(format_bq_list_output(
                    ctx,
                    items,
                    &["jobId", "Job Type", "State", "Start Time", "Duration"],
                    |it| {
                        let job_id = it
                            .pointer("/jobReference/jobId")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let job_type = it
                            .get("configuration")
                            .and_then(|c| c.as_object())
                            .and_then(|m| {
                                ["query", "load", "extract", "copy"]
                                    .into_iter()
                                    .find(|k| m.contains_key(*k))
                            })
                            .unwrap_or("")
                            .to_string();
                        let raw_state = it
                            .pointer("/status/state")
                            .or_else(|| it.get("state"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let state = if raw_state == "DONE" {
                            let has_err = it
                                .pointer("/status/errorResult")
                                .is_some_and(|v| !v.is_null())
                                || it.get("errorResult").is_some_and(|v| !v.is_null());
                            if has_err { "FAILURE" } else { "SUCCESS" }
                        } else {
                            raw_state
                        }
                        .to_string();
                        let start_val = it.pointer("/statistics/startTime");
                        let start_time = start_val.map(bq_format_epoch_ms).unwrap_or_default();
                        let duration = match (
                            start_val.and_then(|v| {
                                v.as_i64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                            }),
                            it.pointer("/statistics/endTime").and_then(|v| {
                                v.as_i64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                            }),
                        ) {
                            (Some(st), Some(et)) => bq_format_timedelta_ms(et - st),
                            _ => String::new(),
                        };
                        vec![job_id, job_type, state, start_time, duration]
                    },
                    "jobReference.jobId:label=jobId,state:label=State",
                ));
            }

            if let Some(ds) = target_ds {
                let enc_ds = encode_bq_seg(ds, "bq.ls", "DATASET")?;
                let (endpoint_seg, array_key) = if list_models {
                    ("models", "models")
                } else if list_routines {
                    ("routines", "routines")
                } else {
                    ("tables", "tables")
                };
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
                    let url = format!(
                        "{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/{endpoint_seg}?{qs}"
                    );
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("bq.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(arr) = val.get(array_key).and_then(|v| v.as_array()) {
                        items.extend(arr.iter().cloned());
                    }
                    if max_results.is_none() {
                        break;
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
                if list_models {
                    return Ok(format_bq_list_output(
                        ctx,
                        items,
                        &["modelId", "Model Type", "Labels", "Creation Time"],
                        |it| {
                            vec![
                                it.pointer("/modelReference/modelId")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                it.get("modelType")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                bq_format_labels(it.get("labels")),
                                it.get("creationTime")
                                    .map(bq_format_epoch_ms)
                                    .unwrap_or_default(),
                            ]
                        },
                        "modelReference.modelId:label=modelId,modelType:label='Model Type'",
                    ));
                }
                if list_routines {
                    return Ok(format_bq_list_output(
                        ctx,
                        items,
                        &["Id", "Routine Type", "Language", "Creation Time", "Last Modified Time"],
                        |it| {
                            vec![
                                it.pointer("/routineReference/routineId")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                it.get("routineType")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                it.get("language")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                it.get("creationTime")
                                    .map(bq_format_epoch_ms)
                                    .unwrap_or_default(),
                                it.get("lastModifiedTime")
                                    .map(bq_format_epoch_ms)
                                    .unwrap_or_default(),
                            ]
                        },
                        "routineReference.routineId:label=Id,routineType:label='Routine Type'",
                    ));
                }
                Ok(format_bq_list_output(
                    ctx,
                    items,
                    &[
                        "tableId",
                        "Type",
                        "Labels",
                        "Time Partitioning",
                        "Clustered Fields",
                    ],
                    |it| {
                        vec![
                            it.pointer("/tableReference/tableId")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            it.get("type")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            bq_format_labels(it.get("labels")),
                            bq_format_time_partitioning(it),
                            bq_format_clustering(it),
                        ]
                    },
                    "tableReference.tableId:label=tableId,type:label=Type",
                ))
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
                    if max_results.is_none() {
                        break;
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
                Ok(format_bq_list_output(
                    ctx,
                    items,
                    &["datasetId"],
                    |it| {
                        vec![
                            it.pointer("/datasetReference/datasetId")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                        ]
                    },
                    "datasetReference.datasetId:label=datasetId,location",
                ))
            }
        }
        "show" => {
            let show_value_flags = ["--format", "--project_id", "--location"];
            let show_bool_flags = [
                "-j",
                "--job",
                "--schema",
                "--view",
                "--materialized_view",
                "--model",
                "--routine",
                "--connection",
                "--reservation",
                "--capacity_commitment",
                "--transfer_config",
                "--transfer_run",
            ];
            validate_bq_subcmd_flags(args, &show_value_flags, &show_bool_flags, &['j'])?;
            let is_job =
                bq_bool_flag(args, &["-j", "--job"], &show_value_flags)?.unwrap_or(false);
            let is_model =
                bq_bool_flag(args, &["--model"], &show_value_flags)?.unwrap_or(false);
            let is_routine =
                bq_bool_flag(args, &["--routine"], &show_value_flags)?.unwrap_or(false);
            for unsupported in [
                "--connection",
                "--reservation",
                "--capacity_commitment",
                "--transfer_config",
                "--transfer_run",
            ] {
                if bq_bool_flag(args, &[unsupported], &show_value_flags)?.unwrap_or(false) {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.show".into(),
                        flag: unsupported.into(),
                        message: format!(
                            "Unsupported BigQuery show resource flag '{unsupported}' in bq show."
                        ),
                    });
                }
            }
            let pos = bq_positionals(args, &show_value_flags);
            let target = pos.first().copied().filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.show".into(),
                    flag: "RESOURCE".into(),
                    message: "Must specify a dataset, table, or job to show.".into(),
                }
            })?;
            let default_proj = if target.rsplit_once(':').is_some_and(|(p, _)| !p.is_empty()) {
                String::new()
            } else {
                ctx.require_project()?
            };
            let loc = bq_flag_val(args, &["--location"], &show_value_flags);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let (target_proj, clean) = split_bq_project_resource(target, &default_proj);
            let enc_proj = encode_bq_seg(target_proj, "bq.show", "PROJECT_ID")?;
            let url = if is_job {
                let (job_loc, job_id) = match clean.split_once('.') {
                    Some((l, id)) => (Some(l), id),
                    None => (loc, clean),
                };
                let enc_job = encode_bq_seg(job_id, "bq.show", "JOB_ID")?;
                let mut q = vec![("alt", "json")];
                if let Some(l) = job_loc {
                    q.push(("location", l));
                }
                let qs = build_query_string(&q);
                format!("{base}bigquery/v2/projects/{enc_proj}/jobs/{enc_job}?{qs}")
            } else if let Some((ds, tbl)) = clean.split_once('.') {
                let enc_ds = encode_bq_seg(ds, "bq.show", "DATASET")?;
                let enc_tbl = encode_bq_seg(tbl, "bq.show", "TABLE")?;
                let seg = if is_model {
                    "models"
                } else if is_routine {
                    "routines"
                } else {
                    "tables"
                };
                format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/{seg}/{enc_tbl}?alt=json")
            } else {
                let enc_ds = encode_bq_seg(clean, "bq.show", "DATASET")?;
                format!(
                    "{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}?accessPolicyVersion=3&alt=json"
                )
            };
            let want_schema =
                bq_bool_flag(args, &["--schema"], &show_value_flags)?.unwrap_or(false);
            let want_view =
                bq_bool_flag(args, &["--view"], &show_value_flags)?.unwrap_or(false);
            let want_mat_view = bq_bool_flag(args, &["--materialized_view"], &show_value_flags)?
                .unwrap_or(false);
            if want_schema
                && let Some(fmt) = ctx.flags.format.as_deref().map(str::trim).filter(|s| !s.is_empty())
                && !fmt.eq_ignore_ascii_case("json")
                && !fmt.eq_ignore_ascii_case("prettyjson")
            {
                return Err(gcloud_core::GcloudError::Message(
                    "Table schema output format must be json or prettyjson.".into(),
                ));
            }
            let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.show", &resp));
            }
            let val = resp.json()?;
            if want_schema {
                let Some(fields) = val.pointer("/schema/fields") else {
                    return Err(gcloud_core::GcloudError::Message(
                        "Unable to retrieve schema from specified table.".into(),
                    ));
                };
                let is_pretty = ctx
                    .flags
                    .format
                    .as_deref()
                    .is_some_and(|f| f.trim().eq_ignore_ascii_case("prettyjson"));
                let rendered = if is_pretty {
                    let sorted = gcloud_format::sort_json_keys(fields);
                    serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "[]".into())
                } else {
                    serde_json::to_string(fields).unwrap_or_else(|_| "[]".into())
                };
                return Ok(format!("{rendered}\n"));
            }
            if want_view || want_mat_view {
                let explicit_fmt = ctx
                    .flags
                    .format
                    .as_deref()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty());
                if matches!(
                    explicit_fmt.as_deref(),
                    Some("none" | "json" | "prettyjson")
                ) {
                    return Ok(format_bq_show_output(ctx, &val));
                }
                let id_s = val.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let heading = format!("Table {id_s}");
                let is_pretty = explicit_fmt.as_deref() == Some("pretty");
                let cols: Vec<(&str, String)> = if want_mat_view {
                    let mv = val.get("materializedView");
                    let query_s = mv
                        .and_then(|m| m.get("query"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let enable_refresh = mv
                        .and_then(|m| m.get("enableRefresh"))
                        .map(|v| match v {
                            Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    let refresh_interval = mv
                        .and_then(|m| m.get("refreshIntervalMs"))
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    let last_refresh = mv
                        .and_then(|m| m.get("lastRefreshTime"))
                        .map(bq_format_epoch_ms)
                        .unwrap_or_default();
                    vec![
                        ("Query", query_s),
                        ("Enable Refresh", enable_refresh),
                        ("Refresh Interval Ms", refresh_interval),
                        ("Last Refresh Time", last_refresh),
                    ]
                } else {
                    let query_s = val
                        .pointer("/view/query")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    vec![("Query", query_s)]
                };
                let tbl = if is_pretty {
                    let cn: Vec<String> = cols.iter().map(|(h, _)| (*h).to_string()).collect();
                    let ct = vec!["STRING".to_string(); cn.len()];
                    let mut m = serde_json::Map::new();
                    for (h, v) in &cols {
                        m.insert((*h).to_string(), Value::String(v.clone()));
                    }
                    render_bq_pretty_table(&cn, &ct, &[Value::Object(m)])
                } else {
                    let hdrs: Vec<&str> = cols.iter().map(|(h, _)| *h).collect();
                    let vals: Vec<String> = cols.iter().map(|(_, v)| v.clone()).collect();
                    render_bq_sparse_table(&hdrs, &[vals])
                };
                return Ok(format!("{heading}\n\n{tbl}\n"));
            }
            Ok(format_bq_show_output(ctx, &val))
        }
        "mk" => {
            let mk_value_flags = [
                "--location",
                "--description",
                "--default_table_expiration",
                "--default_partition_expiration",
                "--expiration",
                "--schema",
                "--view",
                "--time_partitioning_type",
                "--time_partitioning_field",
                "--time_partitioning_expiration",
                "--clustering_fields",
                "--label",
                "--destination_kms_key",
                "--project_id",
            ];
            let mk_bool_flags = [
                "-t",
                "--table",
                "-d",
                "--dataset",
                "-f",
                "--force",
                "--use_legacy_sql",
                "--require_partition_filter",
            ];
            let mut want_table = false;
            let mut want_dataset = false;
            let mut mi = 1;
            while mi < args.len() {
                let a_raw = &args[mi];
                if a_raw == "--" {
                    break;
                }
                // R28-S4-15: Normalize single-dash absl long flags (`-dataset`, `-table`,
                // `-description=...`) before matching so `-dataset` is not treated as `-d -a -t...`.
                let a_cow = norm_bq_long_tok(a_raw);
                let a = a_cow.as_ref();
                if mk_value_flags.contains(&a) {
                    if mi + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "FATAL Flags parsing error: flag {a} requires a value."
                        )));
                    }
                    mi += 2;
                    continue;
                }
                match a {
                    "-t" | "--table" => want_table = true,
                    "--notable" => want_table = false,
                    "-d" | "--dataset" => want_dataset = true,
                    "--nodataset" => want_dataset = false,
                    "-f" | "--force" | "--noforce" | "--use_legacy_sql" | "--nouse_legacy_sql"
                    | "--require_partition_filter" | "--norequire_partition_filter" => {}
                    "-m" | "--model" | "--routine" | "--connection" | "--reservation"
                    | "--transfer_config" | "--capacity_commitment" => {
                        return Err(gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: a.to_string(),
                            message: format!(
                                "Unsupported BigQuery resource type flag '{a}' in bq mk."
                            ),
                        });
                    }
                    s if s == "--materialized_view"
                        || s.starts_with("--materialized_view=")
                        || s == "--external_table_definition"
                        || s.starts_with("--external_table_definition=") =>
                    {
                        return Err(gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: s.split('=').next().unwrap_or(s).to_string(),
                            message: format!(
                                "Unsupported flag '{}' in bq mk (refusing to silently ignore).",
                                s.split('=').next().unwrap_or(s)
                            ),
                        });
                    }
                    s if s.contains('=') && s.starts_with('-') => {
                        let (fname, val) = s.split_once('=').unwrap();
                        if mk_value_flags.contains(&fname) {
                            // valid value flag
                        } else if mk_bool_flags.contains(&fname) {
                            let b = parse_bq_bool_str(s, val)?;
                            if fname == "--table" {
                                want_table = b;
                            } else if fname == "--dataset" {
                                want_dataset = b;
                            }
                        } else {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "FATAL Flags parsing error: Unknown command line flag '{fname}'"
                            )));
                        }
                    }
                    s if s.starts_with('-')
                        && !s.starts_with("--")
                        && !s.contains('=')
                        && s.len() > 2 =>
                    {
                        for ch in s[1..].chars() {
                            match ch {
                                't' => want_table = true,
                                'd' => want_dataset = true,
                                'f' => {}
                                other => {
                                    return Err(gcloud_core::GcloudError::Message(format!(
                                        "FATAL Flags parsing error: Unknown command line flag '-{other}'"
                                    )));
                                }
                            }
                        }
                    }
                    s if s.starts_with('-') && s != "-" => {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "FATAL Flags parsing error: Unknown command line flag '{s}'"
                        )));
                    }
                    _ => {}
                }
                mi += 1;
            }
            if want_table && want_dataset {
                return Err(gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "--table / --dataset".into(),
                    message: "Cannot specify both --table (-t) and --dataset (-d).".into(),
                });
            }
            let pos = bq_positionals(args, &mk_value_flags);
            let raw = pos.first().copied().filter(|s| !s.is_empty()).ok_or_else(|| {
                gcloud_core::GcloudError::InvalidArgument {
                    command: "bq.mk".into(),
                    flag: "DATASET_OR_TABLE".into(),
                    message: "Must specify a dataset or table name.".into(),
                }
            })?;
            let use_legacy_sql = bq_bool_flag(args, &["--use_legacy_sql"], &mk_value_flags)?;
            let mk_force =
                bq_bool_flag(args, &["-f", "--force"], &mk_value_flags)?.unwrap_or(false);
            let require_partition_filter =
                bq_bool_flag(args, &["--require_partition_filter"], &mk_value_flags)?
                    .unwrap_or(false);
            let proj = if raw.rsplit_once(':').is_some_and(|(p, _)| !p.is_empty()) {
                String::new()
            } else {
                ctx.require_project()?
            };
            let loc = bq_flag_val(args, &["--location"], &mk_value_flags);
            let desc = bq_flag_val(args, &["--description"], &mk_value_flags);
            let exp = bq_flag_val(args, &["--default_table_expiration"], &mk_value_flags);
            let part_exp = bq_flag_val(args, &["--default_partition_expiration"], &mk_value_flags);
            let tbl_exp = bq_flag_val(args, &["--expiration"], &mk_value_flags);
            let view_sql = bq_flag_val(args, &["--view"], &mk_value_flags);
            let tp_type = bq_flag_val(args, &["--time_partitioning_type"], &mk_value_flags);
            let tp_field = bq_flag_val(args, &["--time_partitioning_field"], &mk_value_flags);
            let tp_exp = bq_flag_val(args, &["--time_partitioning_expiration"], &mk_value_flags);
            let cluster_fields = bq_flag_val(args, &["--clustering_fields"], &mk_value_flags);
            let kms_key = bq_flag_val(args, &["--destination_kms_key"], &mk_value_flags);
            let label_vals = bq_flag_all_vals(args, "--label", &mk_value_flags);
            let mut labels_map = serde_json::Map::new();
            for lv in label_vals {
                parse_bq_label_entry(lv, "bq.mk", "--label", &mut labels_map)?;
            }
            let schema_arg =
                bq_flag_val(args, &["--schema"], &mk_value_flags).or_else(|| pos.get(1).copied());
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
                    let fields = parse_bq_schema_arg(sc)?;
                    if !fields.is_empty() {
                        body.insert("schema".into(), json!({"fields": fields}));
                    }
                }
                if let Some(vsql) = view_sql {
                    let mut view_obj = serde_json::Map::new();
                    view_obj.insert("query".into(), json!(vsql));
                    if let Some(uls) = use_legacy_sql {
                        view_obj.insert("useLegacySql".into(), json!(uls));
                    }
                    body.insert("view".into(), Value::Object(view_obj));
                }
                if let Some(e) = tbl_exp {
                    let secs = e.trim().parse::<u64>().map_err(|_| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: "--expiration".into(),
                            message: format!("Invalid expiration seconds: '{e}'."),
                        }
                    })?;
                    if secs > 0 {
                        let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
                        let exp_ms = secs
                            .checked_mul(1000)
                            .and_then(|ms| now_ms.checked_add(ms))
                            .ok_or_else(|| gcloud_core::GcloudError::InvalidArgument {
                                command: "bq.mk".into(),
                                flag: "--expiration".into(),
                                message: format!("Expiration seconds overflow: '{e}'."),
                            })?;
                        body.insert("expirationTime".into(), json!(exp_ms.to_string()));
                    }
                }
                if require_partition_filter {
                    body.insert("requirePartitionFilter".into(), json!(true));
                }
                if tp_type.is_some() || tp_field.is_some() || tp_exp.is_some() {
                    let mut tp = serde_json::Map::new();
                    tp.insert("type".into(), json!(tp_type.unwrap_or("DAY")));
                    if let Some(f) = tp_field {
                        tp.insert("field".into(), json!(f));
                    }
                    if let Some(te) = tp_exp {
                        let secs = te.trim().parse::<u64>().map_err(|_| {
                            gcloud_core::GcloudError::InvalidArgument {
                                command: "bq.mk".into(),
                                flag: "--time_partitioning_expiration".into(),
                                message: format!("Invalid expiration seconds: '{te}'."),
                            }
                        })?;
                        let ms = secs.checked_mul(1000).ok_or_else(|| {
                            gcloud_core::GcloudError::InvalidArgument {
                                command: "bq.mk".into(),
                                flag: "--time_partitioning_expiration".into(),
                                message: format!("Expiration seconds overflow: '{te}'."),
                            }
                        })?;
                        tp.insert("expirationMs".into(), json!(ms.to_string()));
                    }
                    body.insert("timePartitioning".into(), Value::Object(tp));
                }
                if let Some(cf) = cluster_fields {
                    let fields: Vec<String> = cf
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !fields.is_empty() {
                        body.insert("clustering".into(), json!({"fields": fields}));
                    }
                }
                if let Some(kms) = kms_key {
                    body.insert(
                        "encryptionConfiguration".into(),
                        json!({"kmsKeyName": kms}),
                    );
                }
                if !labels_map.is_empty() {
                    body.insert("labels".into(), Value::Object(labels_map));
                }
                let resp = http.api_request(
                    ctx,
                    "POST",
                    &url,
                    Some(&tok),
                    Some(&serde_json::Value::Object(body)),
                    None,
                )?;
                if mk_force && resp.status == 409 {
                    return Ok(String::new());
                }
                if !resp.is_success() {
                    return Err(format_api_error("bq.mk", &resp));
                }
                if view_sql.is_some() {
                    Ok(format!("View '{target_proj}:{ds}.{tbl}' successfully created.\n"))
                } else {
                    Ok(format!("Table '{target_proj}:{ds}.{tbl}' successfully created.\n"))
                }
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
                if let Some(pe) = part_exp {
                    let secs = pe.trim().parse::<u64>().map_err(|_| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: "--default_partition_expiration".into(),
                            message: format!("Invalid expiration seconds: '{pe}'."),
                        }
                    })?;
                    let ms = secs.checked_mul(1000).ok_or_else(|| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.mk".into(),
                            flag: "--default_partition_expiration".into(),
                            message: format!("Expiration seconds overflow: '{pe}'."),
                        }
                    })?;
                    body.insert("defaultPartitionExpirationMs".into(), json!(ms.to_string()));
                }
                if let Some(kms) = kms_key {
                    body.insert(
                        "defaultEncryptionConfiguration".into(),
                        json!({"kmsKeyName": kms}),
                    );
                }
                if !labels_map.is_empty() {
                    body.insert("labels".into(), Value::Object(labels_map));
                }
                let resp = http.api_request(
                    ctx,
                    "POST",
                    &url,
                    Some(&tok),
                    Some(&serde_json::Value::Object(body)),
                    None,
                )?;
                if mk_force && resp.status == 409 {
                    return Ok(String::new());
                }
                if !resp.is_success() {
                    return Err(format_api_error("bq.mk", &resp));
                }
                Ok(format!("Dataset '{target_proj}:{res}' successfully created.\n"))
            }
        }
        "rm" => {
            let rm_value_flags: [&str; 2] = ["--project_id", "--location"];
            let rm_bool_flags = [
                "-r",
                "--recursive",
                "-f",
                "--force",
                "-t",
                "--table",
                "-d",
                "--dataset",
                "-m",
                "--model",
                "--routine",
            ];
            validate_bq_subcmd_flags(
                args,
                &rm_value_flags,
                &rm_bool_flags,
                &['r', 'f', 't', 'd', 'm'],
            )?;
            let recursive = bq_bool_flag(args, &["-r", "--recursive"], &rm_value_flags)?
                .unwrap_or(false);
            let rm_force =
                bq_bool_flag(args, &["-f", "--force"], &rm_value_flags)?.unwrap_or(false);
            let want_table =
                bq_bool_flag(args, &["-t", "--table"], &rm_value_flags)?.unwrap_or(false);
            let want_dataset =
                bq_bool_flag(args, &["-d", "--dataset"], &rm_value_flags)?.unwrap_or(false);
            let want_model =
                bq_bool_flag(args, &["-m", "--model"], &rm_value_flags)?.unwrap_or(false);
            let want_routine =
                bq_bool_flag(args, &["--routine"], &rm_value_flags)?.unwrap_or(false);
            let type_flag_count = [want_table, want_dataset, want_model, want_routine]
                .into_iter()
                .filter(|&b| b)
                .count();
            if type_flag_count > 1 {
                return Err(gcloud_core::GcloudError::Message(
                    "Cannot specify more than one of --table (-t), --dataset (-d), --model (-m), and --routine.".into(),
                ));
            }
            let pos = bq_positionals(args, &rm_value_flags);
            if pos.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "Must specify a dataset or table to remove.".into(),
                ));
            }
            let proj = if pos
                .iter()
                .all(|r| r.rsplit_once(':').is_some_and(|(p, _)| !p.is_empty()))
            {
                String::new()
            } else {
                ctx.require_project()?
            };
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
                let has_dot = res.contains('.');
                if want_table && !has_dot {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--table".into(),
                        message: format!(
                            "Refusing to delete dataset '{raw}' when --table (-t) is specified."
                        ),
                    });
                }
                if want_model && !has_dot {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--model".into(),
                        message: format!(
                            "Expected DATASET.MODEL for --model (-m), got '{raw}'."
                        ),
                    });
                }
                if want_routine && !has_dot {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--routine".into(),
                        message: format!(
                            "Expected DATASET.ROUTINE for --routine, got '{raw}'."
                        ),
                    });
                }
                if want_dataset && has_dot {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--dataset".into(),
                        message: format!(
                            "Refusing to delete table '{raw}' when --dataset (-d) is specified."
                        ),
                    });
                }
                if recursive && (has_dot || want_model || want_routine) {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.rm".into(),
                        flag: "--recursive".into(),
                        message: format!(
                            "Cannot specify --recursive (-r) when deleting a table, model, or routine ('{raw}')."
                        ),
                    });
                }
                let enc_proj = encode_bq_seg(target_proj, "bq.rm", "PROJECT_ID")?;
                let (url, kind) = if let Some((ds, child)) = res.split_once('.') {
                    let enc_ds = encode_bq_seg(ds, "bq.rm", "DATASET")?;
                    if want_model {
                        let enc_m = encode_bq_seg(child, "bq.rm", "MODEL")?;
                        (
                            format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/models/{enc_m}?alt=json"),
                            "model",
                        )
                    } else if want_routine {
                        let enc_r = encode_bq_seg(child, "bq.rm", "ROUTINE")?;
                        (
                            format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/routines/{enc_r}?alt=json"),
                            "routine",
                        )
                    } else {
                        let enc_tbl = encode_bq_seg(child, "bq.rm", "TABLE")?;
                        (
                            format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables/{enc_tbl}?alt=json"),
                            "table",
                        )
                    }
                } else {
                    let enc_ds = encode_bq_seg(res, "bq.rm", "DATASET")?;
                    let mut q = vec![("alt", "json")];
                    if recursive {
                        q.push(("deleteContents", "true"));
                    }
                    let qs = build_query_string(&q);
                    (
                        format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}?{qs}"),
                        "dataset",
                    )
                };
                // R25-S4-8: Upstream `bq rm` prompts `(y/N)` unless `-f`/`--force` is specified,
                // skipping DELETE and exiting 0 when the user declines (or stdin is empty).
                if !rm_force {
                    use std::io::Write;
                    eprint!("rm: remove {kind} '{target_proj}:{res}'? (y/N) ");
                    let _ = std::io::stderr().flush();
                    let mut answer = String::new();
                    let _ = std::io::stdin().read_line(&mut answer);
                    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                        continue;
                    }
                }
                let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                if rm_force && resp.status == 404 {
                    continue;
                }
                if !resp.is_success() {
                    return Err(format_api_error("bq.rm", &resp));
                }
            }
            Ok(String::new())
        }
        "query" => {
            let query_value_flags = [
                "-n",
                "--max_rows",
                "--location",
                "--destination_table",
                "--parameter",
                "--maximum_bytes_billed",
                "--maximum_billing_tier",
                "--dataset_id",
                "--label",
                "--priority",
                "--write_disposition",
                "--project_id",
                "--format",
            ];
            let query_bool_flags = [
                "--use_legacy_sql",
                "--dry_run",
                "--use_cache",
                "--batch",
                "--allow_large_results",
                "--replace",
                "--append_table",
                "--flatten_results",
            ];
            validate_bq_subcmd_flags(args, &query_value_flags, &query_bool_flags, &[])?;
            let dry_run =
                bq_bool_flag(args, &["--dry_run"], &query_value_flags)?.unwrap_or(false);
            let use_legacy_sql_opt =
                bq_bool_flag(args, &["--use_legacy_sql"], &query_value_flags)?;
            let use_cache_opt = bq_bool_flag(args, &["--use_cache"], &query_value_flags)?;
            let batch_opt = bq_bool_flag(args, &["--batch"], &query_value_flags)?;
            let allow_large_opt =
                bq_bool_flag(args, &["--allow_large_results"], &query_value_flags)?;
            let replace_opt = bq_bool_flag(args, &["--replace"], &query_value_flags)?;
            let append_opt = bq_bool_flag(args, &["--append_table"], &query_value_flags)?;
            let flatten_opt = bq_bool_flag(args, &["--flatten_results"], &query_value_flags)?;
            let default_dataset = bq_flag_val(args, &["--dataset_id"], &query_value_flags);
            let priority_flag = bq_flag_val(args, &["--priority"], &query_value_flags);
            let write_disp_flag = bq_flag_val(args, &["--write_disposition"], &query_value_flags);
            let max_billing_tier = bq_flag_val(args, &["--maximum_billing_tier"], &query_value_flags);
            let labels_raw = bq_flag_all_vals(args, "--label", &query_value_flags);
            let proj = ctx.require_project()?;
            let enc_proj = encode_bq_seg(&proj, "bq.query", "PROJECT_ID")?;
            let pos = bq_positionals(args, &query_value_flags);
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
            let max_rows = match bq_flag_val(args, &["-n", "--max_rows"], &query_value_flags) {
                Some(raw) => {
                    let parsed = raw.trim().parse::<usize>().map_err(|_| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.query".into(),
                            flag: "--max_rows".into(),
                            message: format!("Invalid integer value for --max_rows: '{raw}'."),
                        }
                    })?;
                    Some(parsed)
                }
                None => Some(100),
            };
            let max_bytes_billed =
                match bq_flag_val(args, &["--maximum_bytes_billed"], &query_value_flags) {
                    Some(raw) => {
                        let parsed = raw.trim().parse::<i64>().map_err(|_| {
                            gcloud_core::GcloudError::InvalidArgument {
                                command: "bq.query".into(),
                                flag: "--maximum_bytes_billed".into(),
                                message: format!(
                                    "Invalid integer value for --maximum_bytes_billed: '{raw}'."
                                ),
                            }
                        })?;
                        Some(parsed)
                    }
                    None => None,
                };
            let loc = bq_flag_val(args, &["--location"], &query_value_flags);
            let dest_tbl = bq_flag_val(args, &["--destination_table"], &query_value_flags);
            let params_raw = bq_flag_all_vals(args, "--parameter", &query_value_flags);

            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let mut qparams_val = None;
            let mut param_mode = "NAMED";
            if !params_raw.is_empty() {
                let mut qparams = Vec::new();
                let mut saw_named = false;
                let mut saw_positional = false;
                for p in params_raw {
                    let parts: Vec<&str> = p.splitn(3, ':').collect();
                    if parts.len() != 3 {
                        return Err(gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.query".into(),
                            flag: "--parameter".into(),
                            message: format!("Invalid --parameter '{p}': expected [name]:[type]:value."),
                        });
                    }
                    let ptype = if parts[1].is_empty() {
                        "STRING".to_string()
                    } else {
                        parts[1].to_ascii_uppercase()
                    };
                    if parts[0].is_empty() {
                        saw_positional = true;
                        qparams.push(json!({
                            "parameterType": {"type": ptype},
                            "parameterValue": {"value": parts[2]}
                        }));
                    } else {
                        saw_named = true;
                        qparams.push(json!({
                            "name": parts[0],
                            "parameterType": {"type": ptype},
                            "parameterValue": {"value": parts[2]}
                        }));
                    }
                }
                if saw_named && saw_positional {
                    return Err(gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.query".into(),
                        flag: "--parameter".into(),
                        message: "Cannot mix named and positional --parameter values.".into(),
                    });
                }
                if saw_positional {
                    param_mode = "POSITIONAL";
                }
                if !qparams.is_empty() {
                    qparams_val = Some(qparams);
                }
            }
            // Upstream `bq query` always submits a Query job via `jobs.insert` (`POST .../jobs`)
            // and then polls `jobs.getQueryResults` (`GET .../queries/{jobId}`) when `!dry_run`.
            let mut qcfg = serde_json::Map::new();
            qcfg.insert("query".into(), json!(sql));
            if let Some(uls) = use_legacy_sql_opt {
                qcfg.insert("useLegacySql".into(), json!(uls));
            }
            if let Some(dt) = dest_tbl {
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
                qcfg.insert(
                    "destinationTable".into(),
                    json!({"projectId": dp, "datasetId": dds, "tableId": dtbl}),
                );
            }
            if let Some(ref qp) = qparams_val {
                qcfg.insert("parameterMode".into(), json!(param_mode));
                qcfg.insert("queryParameters".into(), json!(qp));
            }
            if let Some(mbb) = max_bytes_billed {
                qcfg.insert("maximumBytesBilled".into(), json!(mbb.to_string()));
            }
            if let Some(uc) = use_cache_opt {
                qcfg.insert("useQueryCache".into(), json!(uc));
            }
            if batch_opt == Some(true) {
                qcfg.insert("priority".into(), json!("BATCH"));
            } else if let Some(pr) = priority_flag {
                let pr_up = pr.trim().to_ascii_uppercase();
                if !matches!(pr_up.as_str(), "INTERACTIVE" | "BATCH") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "FATAL Flags parsing error: flag --priority={pr}: value should be one of <INTERACTIVE|BATCH>"
                    )));
                }
                qcfg.insert("priority".into(), json!(pr_up));
            }
            if let Some(alr) = allow_large_opt {
                qcfg.insert("allowLargeResults".into(), json!(alr));
            }
            if let Some(fr) = flatten_opt {
                qcfg.insert("flattenResults".into(), json!(fr));
            }
            if replace_opt == Some(true) {
                qcfg.insert("writeDisposition".into(), json!("WRITE_TRUNCATE"));
            } else if append_opt == Some(true) {
                qcfg.insert("writeDisposition".into(), json!("WRITE_APPEND"));
            } else if let Some(wd) = write_disp_flag {
                let wd_up = wd.trim().to_ascii_uppercase();
                if !matches!(
                    wd_up.as_str(),
                    "WRITE_TRUNCATE" | "WRITE_APPEND" | "WRITE_EMPTY"
                ) {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "FATAL Flags parsing error: flag --write_disposition={wd}: invalid value"
                    )));
                }
                qcfg.insert("writeDisposition".into(), json!(wd_up));
            }
            if let Some(mbt) = max_billing_tier {
                let n = mbt.trim().parse::<i64>().map_err(|_| {
                    gcloud_core::GcloudError::Message(format!(
                        "FATAL Flags parsing error: flag --maximum_billing_tier={mbt}: invalid literal for int() with base 10: '{mbt}'"
                    ))
                })?;
                qcfg.insert("maximumBillingTier".into(), json!(n));
            }
            if let Some(ds) = default_dataset {
                let (dp, dds) = split_bq_project_resource(ds, &proj);
                qcfg.insert(
                    "defaultDataset".into(),
                    json!({"projectId": dp, "datasetId": dds}),
                );
            }
            let mut cfg_obj = serde_json::Map::new();
            cfg_obj.insert("query".into(), Value::Object(qcfg));
            if dry_run {
                cfg_obj.insert("dryRun".into(), json!(true));
            }
            if !labels_raw.is_empty() {
                let mut lmap = serde_json::Map::new();
                for lr in labels_raw {
                    parse_bq_label_entry(lr, "bq.query", "--label", &mut lmap)?;
                }
                if !lmap.is_empty() {
                    cfg_obj.insert("labels".into(), Value::Object(lmap));
                }
            }
            let mut job_body = serde_json::Map::new();
            job_body.insert("configuration".into(), Value::Object(cfg_obj));
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let rand_job_id = format!("bqjob_r{:016x}_{now_ms:013x}_1", std::process::id() as u64 ^ (now_ms as u64));
            let mut job_ref = serde_json::Map::new();
            job_ref.insert("projectId".into(), json!(proj));
            job_ref.insert("jobId".into(), json!(rand_job_id));
            if let Some(l) = loc {
                job_ref.insert("location".into(), json!(l));
            }
            job_body.insert("jobReference".into(), Value::Object(job_ref));
            let url = format!("{base}bigquery/v2/projects/{enc_proj}/jobs?alt=json");
            let body = serde_json::Value::Object(job_body);
            let mut needs_results_fetch = !dry_run;
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.query", &resp));
            }
            let mut val = resp.json()?;
            check_bq_job_errors(&val)?;
            if dry_run {
                let fmt_low = ctx
                    .flags
                    .format
                    .as_deref()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty());
                if fmt_low.as_deref() == Some("json") {
                    let sorted = gcloud_format::sort_json_keys(&val);
                    return Ok(format!(
                        "{}\n",
                        serde_json::to_string(&sorted).unwrap_or_else(|_| "{}".into())
                    ));
                }
                if fmt_low.as_deref() == Some("prettyjson") {
                    let sorted = gcloud_format::sort_json_keys(&val);
                    return Ok(format!(
                        "{}\n",
                        serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "{}".into())
                    ));
                }
                let bytes_opt = val
                    .pointer("/statistics/query/totalBytesProcessed")
                    .or_else(|| val.pointer("/statistics/totalBytesProcessed"))
                    .or_else(|| val.get("totalBytesProcessed"))
                    .and_then(|v| {
                        v.as_str()
                            .map(|s| s.to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    });
                if fmt_low.as_deref() == Some("csv") {
                    return Ok(match bytes_opt {
                        Some(b) => format!("{b}\n"),
                        None => String::new(),
                    });
                }
                return Ok(match bytes_opt {
                    Some(bytes) => format!(
                        "Query successfully validated. Assuming the tables are not modified, running this query will process {bytes} bytes of data.\n"
                    ),
                    None => "Query successfully validated. Assuming the tables are not modified, running this query will process an unknown number of bytes of data.\n".to_string(),
                });
            }
            let job_id = val
                .pointer("/jobReference/jobId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let job_loc = val
                .pointer("/jobReference/location")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| loc.map(|s| s.to_string()));
            // R25-S4-9: Honor `--nosynchronous_mode` / `--synchronous_mode=false`:
            // return immediately after `POST .../jobs` without polling `getQueryResults`.
            if !synchronous_mode {
                let jid = job_id.as_deref().unwrap_or("");
                return Ok(format_bq_job_output(
                    ctx,
                    &val,
                    format!("Successfully started query {proj}:{jid}\n"),
                ));
            }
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
                    check_bq_job_errors(&val)?;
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
                let rem_str = max_rows.map(|mr| mr.saturating_sub(rows.len()).to_string());
                if let Some(ref rem) = rem_str {
                    q.push(("maxResults", rem.as_str()));
                }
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
                check_bq_job_errors(&pval)?;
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
            let col_names: Vec<String> = val
                .pointer("/schema/fields")
                .and_then(|f| f.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| c.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let col_types: Vec<String> = val
                .pointer("/schema/fields")
                .and_then(|f| f.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|c| {
                            c.get("type")
                                .and_then(|t| t.as_str())
                                .unwrap_or("STRING")
                                .to_ascii_uppercase()
                        })
                        .collect()
                })
                .unwrap_or_default();
            render_bq_rows_output(ctx, &val, &col_names, &col_types, rows)
        }
        "head" => {
            let head_value_flags = [
                "-n",
                "--max_rows",
                "-s",
                "--start_row",
                "-c",
                "--selected_fields",
                "--location",
                "--project_id",
                "--format",
            ];
            let head_bool_flags = ["-j", "--job"];
            validate_bq_subcmd_flags(args, &head_value_flags, &head_bool_flags, &['j'])?;
            let want_job = bq_bool_flag(args, &["-j", "--job"], &head_value_flags)?.unwrap_or(false);
            let max_rows = bq_flag_val(args, &["-n", "--max_rows"], &head_value_flags)
                .map(|s| {
                    s.parse::<usize>().map_err(|_| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.head".into(),
                            flag: "--max_rows".into(),
                            message: format!("Invalid --max_rows value: '{s}'"),
                        }
                    })
                })
                .transpose()?
                .unwrap_or(100);
            let start_row = bq_flag_val(args, &["-s", "--start_row"], &head_value_flags)
                .map(|s| {
                    s.parse::<u64>().map_err(|_| {
                        gcloud_core::GcloudError::InvalidArgument {
                            command: "bq.head".into(),
                            flag: "--start_row".into(),
                            message: format!("Invalid --start_row value: '{s}'"),
                        }
                    })
                })
                .transpose()?;
            let selected_fields = bq_flag_val(args, &["-c", "--selected_fields"], &head_value_flags);
            let loc = bq_flag_val(args, &["--location"], &head_value_flags);
            let pos = bq_positionals(args, &head_value_flags);
            let target = pos.first().copied().ok_or_else(|| {
                gcloud_core::GcloudError::Message(if want_job {
                    "Must specify a job_id for bq head -j.".into()
                } else {
                    "Must specify a table for bq head.".into()
                })
            })?;
            let proj = if target.rsplit_once(':').is_some_and(|(p, _)| !p.is_empty()) {
                String::new()
            } else {
                ctx.require_project()?
            };
            let (target_proj, res) = split_bq_project_resource(target, &proj);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let enc_proj = encode_bq_seg(target_proj, "bq.head", "PROJECT_ID")?;
            let data_val = if want_job {
                let (loc_from_id, jid) = match res.split_once('.') {
                    Some((l, j)) => (Some(l), j),
                    None => (None, res),
                };
                let eff_loc = loc.or(loc_from_id);
                let enc_jid = encode_bq_seg(jid, "bq.head", "JOB_ID")?;
                let mut q = vec![
                    ("maxResults", max_rows.to_string()),
                    ("timeoutMs", "0".to_string()),
                    ("startIndex", start_row.unwrap_or(0).to_string()),
                    ("alt", "json".to_string()),
                ];
                if let Some(l) = eff_loc {
                    q.push(("location", l.to_string()));
                }
                let qrefs: Vec<(&str, &str)> = q.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let url = format!(
                    "{base}bigquery/v2/projects/{enc_proj}/queries/{enc_jid}?{}",
                    build_query_string(&qrefs)
                );
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("bq.head", &resp));
                }
                resp.json()?
            } else {
                let (ds, tbl) = res.split_once('.').ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "bq head requires a table reference 'dataset.table', got '{target}'."
                    ))
                })?;
                let enc_ds = encode_bq_seg(ds, "bq.head", "DATASET")?;
                let enc_tbl = encode_bq_seg(tbl, "bq.head", "TABLE")?;
                let mut meta_q: Vec<(&str, &str)> = Vec::new();
                if let Some(sf) = selected_fields {
                    meta_q.push(("selectedFields", sf));
                }
                meta_q.push(("alt", "json"));
                let meta_url = format!(
                    "{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables/{enc_tbl}?{}",
                    build_query_string(&meta_q)
                );
                let mresp = http.api_request(ctx, "GET", &meta_url, Some(&tok), None, None)?;
                if !mresp.is_success() {
                    return Err(format_api_error("bq.head", &mresp));
                }
                let mut meta_val = mresp.json()?;
                // Filter schema fields locally if server returned full schema despite selectedFields.
                if let Some(sf) = selected_fields
                    && let Some(fields) = meta_val
                        .pointer_mut("/schema/fields")
                        .and_then(|v| v.as_array_mut())
                {
                    let wanted: Vec<&str> = sf
                        .split(',')
                        .map(|s| s.trim().split('.').next().unwrap_or("").trim())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !wanted.is_empty() {
                        fields.retain(|f| {
                            f.get("name")
                                .and_then(|n| n.as_str())
                                .is_some_and(|name| wanted.iter().any(|w| w.eq_ignore_ascii_case(name)))
                        });
                    }
                }
                let mut q = vec![
                    ("alt", "json".to_string()),
                    ("maxResults", max_rows.to_string()),
                ];
                if let Some(sr) = start_row {
                    q.push(("startIndex", sr.to_string()));
                }
                if let Some(sf) = selected_fields {
                    q.push(("selectedFields", sf.to_string()));
                }
                let qrefs: Vec<(&str, &str)> = q.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let data_url = format!(
                    "{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables/{enc_tbl}/data?{}",
                    build_query_string(&qrefs)
                );
                let dresp = http.api_request(ctx, "GET", &data_url, Some(&tok), None, None)?;
                if !dresp.is_success() {
                    return Err(format_api_error("bq.head", &dresp));
                }
                let mut dv = dresp.json()?;
                if let Some(schema) = meta_val.get("schema").cloned()
                    && let Some(obj) = dv.as_object_mut()
                {
                    obj.entry("schema".to_string()).or_insert(schema);
                }
                dv
            };
            let rows = parse_bq_rows(&data_val);
            let col_names: Vec<String> = data_val
                .pointer("/schema/fields")
                .and_then(|f| f.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|f| f.get("name").and_then(|n| n.as_str()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let col_types: Vec<String> = data_val
                .pointer("/schema/fields")
                .and_then(|f| f.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|f| {
                            f.get("type")
                                .and_then(|t| t.as_str())
                                .unwrap_or("STRING")
                                .to_ascii_uppercase()
                        })
                        .collect()
                })
                .unwrap_or_default();
            render_bq_rows_output(ctx, &data_val, &col_names, &col_types, rows)
        }
        "cp" => {
            let cp_value_flags = ["--location", "--project_id", "--format"];
            let cp_bool_flags = [
                "-f",
                "--force",
                "-n",
                "--no_clobber",
                "-a",
                "--append_table",
            ];
            validate_bq_subcmd_flags(args, &cp_value_flags, &cp_bool_flags, &['f', 'n', 'a'])?;
            let force = bq_bool_flag(args, &["-f", "--force"], &cp_value_flags)?.unwrap_or(false);
            let no_clobber =
                bq_bool_flag(args, &["-n", "--no_clobber"], &cp_value_flags)?.unwrap_or(false);
            let append =
                bq_bool_flag(args, &["-a", "--append_table"], &cp_value_flags)?.unwrap_or(false);
            let loc = bq_flag_val(args, &["--location"], &cp_value_flags);
            let pos = bq_positionals(args, &cp_value_flags);
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: bq cp <source_table>... <destination_table>".into(),
                ));
            }
            let proj = ctx.require_project()?;
            let parse_tbl = |raw: &str| -> gcloud_core::Result<Value> {
                let (tp, res) = split_bq_project_resource(raw, &proj);
                let (ds, tbl) = res.split_once('.').ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "Invalid table reference '{raw}': expected 'dataset.table'."
                    ))
                })?;
                Ok(json!({
                    "projectId": tp,
                    "datasetId": ds,
                    "tableId": tbl,
                }))
            };
            let dst = parse_tbl(pos[pos.len() - 1])?;
            let mut srcs = Vec::new();
            // Upstream `command_copy.py:241`: comma-separated source tables (`ds.t1,ds.t2`).
            for s in &pos[..pos.len() - 1] {
                for part in s.split(',').map(|p| p.trim()).filter(|p| !p.is_empty()) {
                    srcs.push(parse_tbl(part)?);
                }
            }
            // Upstream `command_copy.py:250-258`: append -> WRITE_APPEND, no_clobber -> WRITE_EMPTY,
            // default -> WRITE_TRUNCATE.
            let write_disp = if append {
                "WRITE_APPEND"
            } else if no_clobber {
                "WRITE_EMPTY"
            } else {
                "WRITE_TRUNCATE"
            };
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let dst_proj = dst.get("projectId").and_then(|v| v.as_str()).unwrap_or(&proj);
            let dst_ds = dst.get("datasetId").and_then(|v| v.as_str()).unwrap_or("");
            let dst_tbl = dst.get("tableId").and_then(|v| v.as_str()).unwrap_or("");
            let dst_ref_str = format!("{dst_proj}:{dst_ds}.{dst_tbl}");
            let src_ref_str = srcs
                .iter()
                .map(|s| {
                    format!(
                        "{}:{}.{}",
                        s.get("projectId").and_then(|v| v.as_str()).unwrap_or(&proj),
                        s.get("datasetId").and_then(|v| v.as_str()).unwrap_or(""),
                        s.get("tableId").and_then(|v| v.as_str()).unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            if !force && !append && !no_clobber && !ctx.flags.quiet {
                let enc_dp = encode_bq_seg(dst_proj, "bq.cp", "PROJECT_ID")?;
                let enc_dd = encode_bq_seg(dst_ds, "bq.cp", "DATASET")?;
                let enc_dt = encode_bq_seg(dst_tbl, "bq.cp", "TABLE")?;
                let check_url = format!(
                    "{base}bigquery/v2/projects/{enc_dp}/datasets/{enc_dd}/tables/{enc_dt}?alt=json"
                );
                if let Ok(chk) = http.api_request(ctx, "GET", &check_url, Some(&tok), None, None)
                    && chk.is_success()
                {
                    use std::io::Write;
                    eprint!("cp: Table {dst_ref_str} already exists. Replace the table? [y/N]: ");
                    let _ = std::io::stderr().flush();
                    let mut answer = String::new();
                    let _ = std::io::stdin().read_line(&mut answer);
                    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                        return Ok(String::new());
                    }
                }
            }
            let enc_proj = encode_bq_seg(&proj, "bq.cp", "PROJECT_ID")?;
            let mut job_ref = serde_json::Map::new();
            job_ref.insert("projectId".into(), json!(proj));
            if let Some(l) = loc {
                job_ref.insert("location".into(), json!(l));
            }
            let body = json!({
                "configuration": {
                    "copy": {
                        "sourceTables": srcs,
                        "destinationTable": dst,
                        "writeDisposition": write_disp,
                    }
                },
                "jobReference": job_ref,
            });
            let url = format!("{base}bigquery/v2/projects/{enc_proj}/jobs?alt=json");
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.cp", &resp));
            }
            let mut val = resp.json()?;
            check_bq_job_errors(&val)?;
            let jid = val
                .pointer("/jobReference/jobId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !synchronous_mode {
                return Ok(format_bq_job_output(
                    ctx,
                    &val,
                    format!("Successfully started copy job {proj}:{jid}\n"),
                ));
            }
            if !jid.is_empty()
                && val.pointer("/status/state").and_then(|v| v.as_str()) != Some("DONE")
            {
                val = poll_bq_job_done(ctx, &http, &tok, &base, &proj, &jid, loc, "bq.cp", None)?;
            }
            Ok(format_bq_job_output(
                ctx,
                &val,
                format!("Table '{src_ref_str}' successfully copied to '{dst_ref_str}'\n"),
            ))
        }
        "update" => {
            let upd_value_flags = [
                "--description",
                "--expiration",
                "--default_table_expiration",
                "--default_partition_expiration",
                "--schema",
                "--set_label",
                "--clear_label",
                "--project_id",
                "--location",
                "--format",
            ];
            let upd_bool_flags = ["-t", "--table", "-d", "--dataset"];
            validate_bq_subcmd_flags(args, &upd_value_flags, &upd_bool_flags, &['t', 'd'])?;
            let want_table =
                bq_bool_flag(args, &["-t", "--table"], &upd_value_flags)?.unwrap_or(false);
            let want_dataset =
                bq_bool_flag(args, &["-d", "--dataset"], &upd_value_flags)?.unwrap_or(false);
            let pos = bq_positionals(args, &upd_value_flags);
            let target = pos.first().copied().ok_or_else(|| {
                gcloud_core::GcloudError::Message(
                    "Must specify a dataset or table to update.".into(),
                )
            })?;
            let proj = if target.rsplit_once(':').is_some_and(|(p, _)| !p.is_empty()) {
                String::new()
            } else {
                ctx.require_project()?
            };
            let (target_proj, res) = split_bq_project_resource(target, &proj);
            let is_table = want_table || (!want_dataset && res.contains('.'));
            let mut body = serde_json::Map::new();
            if let Some(desc) = bq_flag_val(args, &["--description"], &upd_value_flags) {
                body.insert("description".into(), json!(desc));
            }
            if let Some(exp) = bq_flag_val(args, &["--expiration"], &upd_value_flags) {
                if !is_table {
                    return Err(gcloud_core::GcloudError::Message(
                        "Cannot specify --expiration with a dataset.".into(),
                    ));
                }
                let secs: i64 = exp.trim().parse().ok().filter(|&n| n >= 0).ok_or_else(|| {
                    gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.update".into(),
                        flag: "--expiration".into(),
                        message: format!("Invalid --expiration value: '{exp}'"),
                    }
                })?;
                if secs == 0 {
                    body.insert("expirationTime".into(), Value::Null);
                } else {
                    let exp_ms = chrono::Utc::now().timestamp_millis() + secs * 1000;
                    body.insert("expirationTime".into(), json!(exp_ms.to_string()));
                }
            }
            if let Some(dte) = bq_flag_val(args, &["--default_table_expiration"], &upd_value_flags) {
                if is_table {
                    return Err(gcloud_core::GcloudError::Message(
                        "Cannot specify --default_table_expiration with a table.".into(),
                    ));
                }
                let secs: i64 = dte.trim().parse().ok().filter(|&n| n >= 0).ok_or_else(|| {
                    gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.update".into(),
                        flag: "--default_table_expiration".into(),
                        message: format!("Invalid --default_table_expiration value: '{dte}'"),
                    }
                })?;
                if secs == 0 {
                    body.insert("defaultTableExpirationMs".into(), Value::Null);
                } else {
                    body.insert(
                        "defaultTableExpirationMs".into(),
                        json!((secs * 1000).to_string()),
                    );
                }
            }
            if let Some(dpe) =
                bq_flag_val(args, &["--default_partition_expiration"], &upd_value_flags)
            {
                if is_table {
                    return Err(gcloud_core::GcloudError::Message(
                        "Cannot specify --default_partition_expiration with a table.".into(),
                    ));
                }
                let secs: i64 = dpe.trim().parse().ok().filter(|&n| n >= 0).ok_or_else(|| {
                    gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.update".into(),
                        flag: "--default_partition_expiration".into(),
                        message: format!("Invalid --default_partition_expiration value: '{dpe}'"),
                    }
                })?;
                if secs == 0 {
                    body.insert("defaultPartitionExpirationMs".into(), Value::Null);
                } else {
                    body.insert(
                        "defaultPartitionExpirationMs".into(),
                        json!((secs * 1000).to_string()),
                    );
                }
            }
            let mut labels_map = serde_json::Map::new();
            let mut i_arg = 1usize;
            while i_arg < args.len() {
                if args[i_arg] == "--" {
                    break;
                }
                let a_cow = norm_bq_long_tok(&args[i_arg]);
                let a = a_cow.as_ref();
                if let Some(v) = a.strip_prefix("--set_label=") {
                    parse_bq_label_entry(v, "bq.update", "--set_label", &mut labels_map)?;
                } else if a == "--set_label" && i_arg + 1 < args.len() {
                    parse_bq_label_entry(
                        &args[i_arg + 1],
                        "bq.update",
                        "--set_label",
                        &mut labels_map,
                    )?;
                    i_arg += 1;
                } else if let Some(k) = a.strip_prefix("--clear_label=") {
                    labels_map.insert(k.to_string(), Value::Null);
                } else if a == "--clear_label" && i_arg + 1 < args.len() {
                    labels_map.insert(args[i_arg + 1].clone(), Value::Null);
                    i_arg += 1;
                }
                i_arg += 1;
            }
            if !labels_map.is_empty() {
                body.insert("labels".into(), Value::Object(labels_map));
            }
            if let Some(schema_arg) =
                bq_flag_val(args, &["--schema"], &upd_value_flags).or_else(|| pos.get(1).copied())
                && is_table
            {
                let fields = parse_bq_schema_arg(schema_arg)?;
                body.insert("schema".into(), json!({ "fields": fields }));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let enc_proj = encode_bq_seg(target_proj, "bq.update", "PROJECT_ID")?;
            let url = if is_table {
                let (ds, tbl) = res.split_once('.').ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "Invalid table reference '{target}': expected 'dataset.table'."
                    ))
                })?;
                let enc_ds = encode_bq_seg(ds, "bq.update", "DATASET")?;
                let enc_tbl = encode_bq_seg(tbl, "bq.update", "TABLE")?;
                format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}/tables/{enc_tbl}?alt=json")
            } else {
                let enc_ds = encode_bq_seg(res, "bq.update", "DATASET")?;
                format!("{base}bigquery/v2/projects/{enc_proj}/datasets/{enc_ds}?alt=json")
            };
            let resp = http.api_request(
                ctx,
                "PATCH",
                &url,
                Some(&tok),
                Some(&Value::Object(body)),
                None,
            )?;
            if !resp.is_success() {
                return Err(format_api_error("bq.update", &resp));
            }
            let kind = if is_table { "Table" } else { "Dataset" };
            Ok(format!("{kind} '{target_proj}:{res}' successfully updated.\n"))
        }
        "load" => {
            let load_value_flags = [
                "--source_format",
                "--skip_leading_rows",
                "--field_delimiter",
                "--location",
                "--project_id",
                "--format",
                "--schema",
            ];
            let load_bool_flags = ["--autodetect", "--replace", "--noreplace"];
            validate_bq_subcmd_flags(args, &load_value_flags, &load_bool_flags, &[])?;
            let pos = bq_positionals(args, &load_value_flags);
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: bq load <destination_table> <source_uris> [schema]".into(),
                ));
            }
            let proj = ctx.require_project()?;
            let (target_proj, res) = split_bq_project_resource(pos[0], &proj);
            let (ds, tbl) = res.split_once('.').ok_or_else(|| {
                gcloud_core::GcloudError::Message(format!(
                    "Invalid destination table '{0}': expected 'dataset.table'.",
                    pos[0]
                ))
            })?;
            let source_uris: Vec<String> = pos[1]
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let loc = bq_flag_val(args, &["--location"], &load_value_flags);
            let mut load_cfg = serde_json::Map::new();
            load_cfg.insert("sourceUris".into(), json!(source_uris));
            load_cfg.insert(
                "destinationTable".into(),
                json!({
                    "projectId": target_proj,
                    "datasetId": ds,
                    "tableId": tbl,
                }),
            );
            if let Some(sf) = bq_flag_val(args, &["--source_format"], &load_value_flags) {
                load_cfg.insert("sourceFormat".into(), json!(sf.to_ascii_uppercase()));
            }
            if let Some(slr) = bq_flag_val(args, &["--skip_leading_rows"], &load_value_flags) {
                let n: i64 = slr.parse().map_err(|_| {
                    gcloud_core::GcloudError::InvalidArgument {
                        command: "bq.load".into(),
                        flag: "--skip_leading_rows".into(),
                        message: format!(
                            "flag --skip_leading_rows={slr}: invalid literal for int() with base 10: '{slr}'"
                        ),
                    }
                })?;
                load_cfg.insert("skipLeadingRows".into(), json!(n));
            }
            if let Some(fd) = bq_flag_val(args, &["--field_delimiter"], &load_value_flags) {
                load_cfg.insert("fieldDelimiter".into(), json!(fd));
            }
            if bq_bool_flag(args, &["--autodetect"], &load_value_flags)?.unwrap_or(false) {
                load_cfg.insert("autodetect".into(), json!(true));
            }
            if bq_bool_flag(args, &["--replace"], &load_value_flags)?.unwrap_or(false) {
                load_cfg.insert("writeDisposition".into(), json!("WRITE_TRUNCATE"));
            }
            if let Some(schema_arg) = bq_flag_val(args, &["--schema"], &load_value_flags)
                .or_else(|| pos.get(2).copied())
            {
                let fields = parse_bq_schema_arg(schema_arg)?;
                load_cfg.insert("schema".into(), json!({ "fields": fields }));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let enc_proj = encode_bq_seg(&proj, "bq.load", "PROJECT_ID")?;
            let mut job_ref = serde_json::Map::new();
            job_ref.insert("projectId".into(), json!(proj));
            if let Some(l) = loc {
                job_ref.insert("location".into(), json!(l));
            }
            let body = json!({
                "configuration": { "load": Value::Object(load_cfg) },
                "jobReference": job_ref,
            });
            let url = format!("{base}bigquery/v2/projects/{enc_proj}/jobs?alt=json");
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.load", &resp));
            }
            let val = resp.json()?;
            check_bq_job_errors(&val)?;
            let jid = val
                .pointer("/jobReference/jobId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !synchronous_mode {
                return Ok(format_bq_job_output(
                    ctx,
                    &val,
                    format!("Successfully started load job {proj}:{jid}\n"),
                ));
            }
            if !jid.is_empty()
                && val.pointer("/status/state").and_then(|v| v.as_str()) != Some("DONE")
            {
                poll_bq_job_done(ctx, &http, &tok, &base, &proj, jid, loc, "bq.load", None)?;
            }
            Ok(String::new())
        }
        "extract" => {
            let ext_value_flags = [
                "--destination_format",
                "--compression",
                "--field_delimiter",
                "--location",
                "--project_id",
                "--format",
            ];
            let ext_bool_flags = ["--print_header", "--noprint_header"];
            validate_bq_subcmd_flags(args, &ext_value_flags, &ext_bool_flags, &[])?;
            let pos = bq_positionals(args, &ext_value_flags);
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: bq extract <source_table> <destination_uris>".into(),
                ));
            }
            let proj = ctx.require_project()?;
            let (target_proj, res) = split_bq_project_resource(pos[0], &proj);
            let (ds, tbl) = res.split_once('.').ok_or_else(|| {
                gcloud_core::GcloudError::Message(format!(
                    "Invalid source table '{0}': expected 'dataset.table'.",
                    pos[0]
                ))
            })?;
            let dst_uris: Vec<String> = pos[1]
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let loc = bq_flag_val(args, &["--location"], &ext_value_flags);
            let mut ext_cfg = serde_json::Map::new();
            ext_cfg.insert(
                "sourceTable".into(),
                json!({
                    "projectId": target_proj,
                    "datasetId": ds,
                    "tableId": tbl,
                }),
            );
            ext_cfg.insert("destinationUris".into(), json!(dst_uris));
            if let Some(df) = bq_flag_val(args, &["--destination_format"], &ext_value_flags) {
                ext_cfg.insert("destinationFormat".into(), json!(df.to_ascii_uppercase()));
            }
            if let Some(comp) = bq_flag_val(args, &["--compression"], &ext_value_flags) {
                ext_cfg.insert("compression".into(), json!(comp.to_ascii_uppercase()));
            }
            if let Some(fd) = bq_flag_val(args, &["--field_delimiter"], &ext_value_flags) {
                ext_cfg.insert("fieldDelimiter".into(), json!(fd));
            }
            if let Some(ph) = bq_bool_flag(args, &["--print_header"], &ext_value_flags)? {
                ext_cfg.insert("printHeader".into(), json!(ph));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let enc_proj = encode_bq_seg(&proj, "bq.extract", "PROJECT_ID")?;
            let mut job_ref = serde_json::Map::new();
            job_ref.insert("projectId".into(), json!(proj));
            if let Some(l) = loc {
                job_ref.insert("location".into(), json!(l));
            }
            let body = json!({
                "configuration": { "extract": Value::Object(ext_cfg) },
                "jobReference": job_ref,
            });
            let url = format!("{base}bigquery/v2/projects/{enc_proj}/jobs?alt=json");
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.extract", &resp));
            }
            let val = resp.json()?;
            check_bq_job_errors(&val)?;
            let jid = val
                .pointer("/jobReference/jobId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !synchronous_mode {
                return Ok(format_bq_job_output(
                    ctx,
                    &val,
                    format!("Successfully started extract job {proj}:{jid}\n"),
                ));
            }
            if !jid.is_empty()
                && val.pointer("/status/state").and_then(|v| v.as_str()) != Some("DONE")
            {
                poll_bq_job_done(ctx, &http, &tok, &base, &proj, jid, loc, "bq.extract", None)?;
            }
            Ok(String::new())
        }
        "cancel" => {
            let cancel_value_flags = ["--location", "--project_id", "--format"];
            validate_bq_subcmd_flags(args, &cancel_value_flags, &[], &[])?;
            let pos = bq_positionals(args, &cancel_value_flags);
            let raw_job = pos.first().copied().ok_or_else(|| {
                gcloud_core::GcloudError::Message("Must specify a job_id to cancel.".into())
            })?;
            let default_proj = if raw_job.contains(':') {
                String::new()
            } else {
                ctx.require_project()?
            };
            let (target_proj, job_rest) = split_bq_project_resource(raw_job, &default_proj);
            let (loc_from_id, jid) = match job_rest.split_once('.') {
                Some((l, j)) => (Some(l), j),
                None => (None, job_rest),
            };
            let loc = bq_flag_val(args, &["--location"], &cancel_value_flags).or(loc_from_id);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let enc_proj = encode_bq_seg(target_proj, "bq.cancel", "PROJECT_ID")?;
            let enc_jid = encode_bq_seg(jid, "bq.cancel", "JOB_ID")?;
            let mut q = vec![("alt", "json")];
            if let Some(l) = loc {
                q.push(("location", l));
            }
            let url = format!(
                "{base}bigquery/v2/projects/{enc_proj}/jobs/{enc_jid}/cancel?{}",
                build_query_string(&q)
            );
            let resp = http.api_request(ctx, "POST", &url, Some(&tok), Some(&json!({})), None)?;
            if !resp.is_success() {
                return Err(format_api_error("bq.cancel", &resp));
            }
            let resp_val = resp.json().unwrap_or_else(|_| json!({}));
            let job_val = resp_val.get("job").unwrap_or(&resp_val);
            Ok(format_bq_show_output(ctx, job_val))
        }
        "wait" => {
            let wait_value_flags = ["--location", "--project_id", "--format"];
            validate_bq_subcmd_flags(args, &wait_value_flags, &[], &[])?;
            let pos = bq_positionals(args, &wait_value_flags);
            let raw_job = pos.first().copied().ok_or_else(|| {
                gcloud_core::GcloudError::Message("Must specify a job_id to wait for.".into())
            })?;
            let max_wait_secs: Option<u64> = if let Some(&secs_raw) = pos.get(1) {
                match secs_raw.trim().parse::<u64>() {
                    Ok(n) => Some(n),
                    Err(_) => {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "Invalid wait time: {secs_raw}"
                        )));
                    }
                }
            } else {
                None
            };
            let default_proj = if raw_job.contains(':') {
                String::new()
            } else {
                ctx.require_project()?
            };
            let (target_proj, job_rest) = split_bq_project_resource(raw_job, &default_proj);
            let (loc_from_id, jid) = match job_rest.split_once('.') {
                Some((l, j)) => (Some(l), j),
                None => (None, job_rest),
            };
            let loc = bq_flag_val(args, &["--location"], &wait_value_flags).or(loc_from_id);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_bq_base(ctx, api_override);
            let done_val = poll_bq_job_done(
                ctx,
                &http,
                &tok,
                &base,
                target_proj,
                jid,
                loc,
                "bq.wait",
                max_wait_secs,
            )?;
            Ok(format_bq_show_output(ctx, &done_val))
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unknown bq command: {other}"
        ))),
    }
}

fn parse_bq_label_entry(
    raw: &str,
    cmd: &str,
    flag: &str,
    map: &mut serde_json::Map<String, Value>,
) -> gcloud_core::Result<()> {
    let (k_raw, v_raw) = match raw.split_once(':') {
        Some((k, v)) => (k, v),
        None => (raw, ""),
    };
    let k = k_raw.trim();
    let v = v_raw.trim();
    if k.is_empty() {
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: cmd.into(),
            flag: flag.into(),
            message: format!("Invalid label '{raw}': label key cannot be empty."),
        });
    }
    if map.contains_key(k) {
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: cmd.into(),
            flag: flag.into(),
            message: format!("Duplicate label key '{k}'."),
        });
    }
    map.insert(k.to_string(), json!(v));
    Ok(())
}

fn render_bq_rows_output(
    ctx: &RuntimeContext,
    schema_val: &Value,
    col_names: &[String],
    col_types: &[String],
    rows: Vec<Value>,
) -> gcloud_core::Result<String> {
    let csv_cols = col_names.join(",");
    let explicit_fmt = ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    if matches!(explicit_fmt.as_deref(), None | Some("pretty")) {
        return Ok(render_bq_pretty_table(col_names, col_types, &rows));
    }
    if explicit_fmt.as_deref() == Some("none") {
        return Ok(String::new());
    }
    if explicit_fmt.as_deref() == Some("json") {
        let sorted: Vec<Value> = rows.iter().map(gcloud_format::sort_json_keys).collect();
        return Ok(format!(
            "{}\n",
            serde_json::to_string(&sorted).unwrap_or_else(|_| "[]".into())
        ));
    }
    if explicit_fmt.as_deref() == Some("prettyjson") {
        let sorted: Vec<Value> = rows.iter().map(gcloud_format::sort_json_keys).collect();
        return Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "[]".into())
        ));
    }
    if explicit_fmt.as_deref() == Some("sparse") {
        let hdrs: Vec<&str> = col_names.iter().map(|s| s.as_str()).collect();
        let srows: Vec<Vec<String>> = rows
            .iter()
            .map(|r| {
                col_names
                    .iter()
                    .map(|c| match r.get(c) {
                        None | Some(Value::Null) => "NULL".to_string(),
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                    })
                    .collect()
            })
            .collect();
        return Ok(render_bq_sparse_table_with_types(&hdrs, col_types, &srows));
    }
    if explicit_fmt.as_deref() == Some("csv")
        && let Some(fields) = schema_val
            .pointer("/schema/fields")
            .and_then(|f| f.as_array())
    {
        for f in fields {
            let mode = f.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            let ftype = f.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if mode.eq_ignore_ascii_case("REPEATED")
                || ftype.eq_ignore_ascii_case("RECORD")
                || ftype.eq_ignore_ascii_case("STRUCT")
            {
                let fname = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                return Err(gcloud_core::GcloudError::Message(format!(
                    "Error printing table: Cannot print repeated/record field \"{fname}\" in CSV format."
                )));
            }
        }
    }
    let table_spec = if col_names.is_empty() {
        "table".to_string()
    } else {
        format!("table({})", col_names.join(", "))
    };
    let opts = bq_display_options(ctx, &table_spec, &csv_cols, "json");
    Ok(format_list(rows, &opts))
}

fn format_bq_job_output(ctx: &RuntimeContext, val: &Value, fallback: String) -> String {
    let fmt_low = ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    match fmt_low.as_deref() {
        Some("json") => {
            let sorted = gcloud_format::sort_json_keys(val);
            format!(
                "{}\n",
                serde_json::to_string(&sorted).unwrap_or_else(|_| "{}".into())
            )
        }
        Some("prettyjson") => {
            let sorted = gcloud_format::sort_json_keys(val);
            format!(
                "{}\n",
                serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "{}".into())
            )
        }
        Some("none") => String::new(),
        _ => fallback,
    }
}

#[allow(clippy::too_many_arguments)]
fn poll_bq_job_done(
    ctx: &RuntimeContext,
    http: &HttpClient,
    tok: &str,
    base: &str,
    project: &str,
    job_id: &str,
    location: Option<&str>,
    cmd: &str,
    max_wait_secs: Option<u64>,
) -> gcloud_core::Result<Value> {
    let enc_proj = encode_bq_seg(project, cmd, "PROJECT_ID")?;
    let enc_jid = encode_bq_seg(job_id, cmd, "JOB_ID")?;
    let mut q = vec![("alt", "json")];
    if let Some(l) = location {
        q.push(("location", l));
    }
    let url = format!(
        "{base}bigquery/v2/projects/{enc_proj}/jobs/{enc_jid}?{}",
        build_query_string(&q)
    );
    let start = std::time::Instant::now();
    let max_dur = max_wait_secs.map(std::time::Duration::from_secs);
    let mut last_state = "UNKNOWN".to_string();
    for attempt in 0..120 {
        if attempt > 0 {
            let step = std::time::Duration::from_millis(250);
            if let Some(limit) = max_dur {
                let elapsed = start.elapsed();
                if elapsed >= limit {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "\nWait timed out. Operation not finished, in state {last_state}"
                    )));
                }
                std::thread::sleep((limit - elapsed).min(step));
            } else {
                std::thread::sleep(step);
            }
        }
        let resp = http.api_request(ctx, "GET", &url, Some(tok), None, None)?;
        if !resp.is_success() {
            return Err(format_api_error(cmd, &resp));
        }
        let val = resp.json()?;
        check_bq_job_errors(&val)?;
        let state = val
            .pointer("/status/state")
            .and_then(|v| v.as_str())
            .unwrap_or("UNKNOWN");
        if state == "DONE" {
            return Ok(val);
        }
        last_state = state.to_string();
        if let Some(limit) = max_dur
            && (limit.is_zero() || start.elapsed() >= limit)
        {
            return Err(gcloud_core::GcloudError::Message(format!(
                "\nWait timed out. Operation not finished, in state {last_state}"
            )));
        }
    }
    Err(gcloud_core::GcloudError::CommandError {
        command: cmd.to_string(),
        message: format!("Timed out waiting for BigQuery job [{job_id}] to complete."),
    })
}

fn format_bq_timestamp_cell(s: &str) -> String {
    // Upstream `bigquery_client.py`: `datetime.datetime.utcfromtimestamp(int(float(val))).strftime('%Y-%m-%d %H:%M:%S')`
    // truncates sub-second fractional digits rather than printing `.5`.
    if let Ok(epoch_f) = s.trim().parse::<f64>()
        && epoch_f.is_finite()
    {
        let secs = epoch_f.trunc() as i64;
        if let Some(dt) = chrono::DateTime::from_timestamp(secs, 0) {
            return dt.format("%Y-%m-%d %H:%M:%S").to_string();
        }
    }
    s.to_string()
}

fn render_bq_pretty_table(col_names: &[String], col_types: &[String], rows: &[Value]) -> String {
    if col_names.is_empty() || rows.is_empty() {
        return String::new();
    }
    let cell_str = |v: Option<&Value>, col_ty: &str| -> String {
        match v {
            None | Some(Value::Null) => "NULL".to_string(),
            Some(Value::String(s)) => {
                if col_ty == "TIMESTAMP" {
                    format_bq_timestamp_cell(s)
                } else {
                    s.clone()
                }
            }
            Some(Value::Bool(b)) => b.to_string(),
            Some(Value::Number(n)) => {
                if col_ty == "TIMESTAMP" {
                    format_bq_timestamp_cell(&n.to_string())
                } else {
                    n.to_string()
                }
            }
            Some(other) => other.to_string(),
        }
    };
    let mut widths: Vec<usize> = col_names.iter().map(|c| c.chars().count()).collect();
    let mut formatted_rows: Vec<Vec<String>> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut rcells = Vec::with_capacity(col_names.len());
        for (i, col) in col_names.iter().enumerate() {
            let col_ty = col_types.get(i).map(|s| s.as_str()).unwrap_or("");
            let s = cell_str(row.get(col), col_ty);
            for line in s.lines() {
                widths[i] = widths[i].max(line.chars().count());
            }
            rcells.push(s);
        }
        formatted_rows.push(rcells);
    }
    let mut hrule = String::from("+");
    for w in &widths {
        for _ in 0..(w + 2) {
            hrule.push('-');
        }
        hrule.push('+');
    }
    let pad_center = |s: &str, w: usize| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        let left = rem / 2;
        let right = rem - left;
        format!(" {}{}{} ", " ".repeat(left), s, " ".repeat(right))
    };
    let pad_cell = |s: &str, w: usize, right_align: bool| -> String {
        let len = s.chars().count();
        let rem = w.saturating_sub(len);
        if right_align {
            format!(" {}{} ", " ".repeat(rem), s)
        } else {
            format!(" {}{} ", s, " ".repeat(rem))
        }
    };
    let mut out = String::new();
    out.push_str(&hrule);
    out.push('\n');
    out.push('|');
    for (i, col) in col_names.iter().enumerate() {
        out.push_str(&pad_center(col, widths[i]));
        out.push('|');
    }
    out.push('\n');
    out.push_str(&hrule);
    out.push('\n');
    for rcells in &formatted_rows {
        let lines_per_col: Vec<Vec<&str>> = rcells
            .iter()
            .map(|c| {
                let ls: Vec<&str> = c.lines().collect();
                if ls.is_empty() { vec![""] } else { ls }
            })
            .collect();
        let row_h = lines_per_col.iter().map(|ls| ls.len()).max().unwrap_or(1);
        for li in 0..row_h {
            out.push('|');
            for (i, ls) in lines_per_col.iter().enumerate() {
                let text = ls.get(li).copied().unwrap_or("");
                let right_align = col_types.get(i).is_some_and(|t| t != "STRING");
                out.push_str(&pad_cell(text, widths[i], right_align));
                out.push('|');
            }
            out.push('\n');
        }
    }
    if !formatted_rows.is_empty() {
        out.push_str(&hrule);
        out.push('\n');
    }
    out
}

fn decode_bq_cell(v: &Value, field_schema: Option<&Value>) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    let mode = field_schema
        .and_then(|fs| fs.get("mode"))
        .and_then(|m| m.as_str())
        .unwrap_or("");
    let ftype = field_schema
        .and_then(|fs| fs.get("type"))
        .and_then(|t| t.as_str())
        .unwrap_or("");
    let sub_fields = field_schema
        .and_then(|fs| fs.get("fields"))
        .and_then(|f| f.as_array());

    if mode.eq_ignore_ascii_case("REPEATED")
        && let Some(arr) = v.as_array()
    {
        let mut elem_schema = field_schema.cloned().unwrap_or(Value::Null);
        if let Some(obj) = elem_schema.as_object_mut() {
            obj.insert("mode".into(), json!("NULLABLE"));
        }
        return Value::Array(
            arr.iter()
                .map(|elem| {
                    let inner = elem.get("v").unwrap_or(elem);
                    decode_bq_cell(inner, Some(&elem_schema))
                })
                .collect(),
        );
    }

    if (ftype.eq_ignore_ascii_case("RECORD") || ftype.eq_ignore_ascii_case("STRUCT"))
        && let Some(cells) = v.get("f").and_then(|f| f.as_array())
    {
        let mut obj = serde_json::Map::new();
        for (idx, cell) in cells.iter().enumerate() {
            let sf = sub_fields.and_then(|sfs| sfs.get(idx));
            let key = sf
                .and_then(|s| s.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("col");
            let cv = cell.get("v").unwrap_or(&Value::Null);
            obj.insert(key.to_string(), decode_bq_cell(cv, sf));
        }
        return Value::Object(obj);
    }

    if ftype.eq_ignore_ascii_case("TIMESTAMP") {
        if let Some(s) = v.as_str() {
            return Value::String(format_bq_timestamp_cell(s));
        }
        if let Some(n) = v.as_f64() {
            return Value::String(format_bq_timestamp_cell(&n.to_string()));
        }
    }

    v.clone()
}

fn parse_bq_rows(val: &Value) -> Vec<Value> {
    let field_schemas: Vec<&Value> = val
        .get("schema")
        .and_then(|s| s.get("fields"))
        .and_then(|f| f.as_array())
        .map(|arr| arr.iter().collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    if let Some(rows) = val.get("rows").and_then(|r| r.as_array()) {
        for r in rows {
            if let Some(cells) = r.get("f").and_then(|f| f.as_array()) {
                let mut obj = serde_json::Map::new();
                for (idx, cell) in cells.iter().enumerate() {
                    let fs = field_schemas.get(idx).copied();
                    let key = fs
                        .and_then(|s| s.get("name"))
                        .and_then(|n| n.as_str())
                        .unwrap_or("col");
                    let cv = cell.get("v").unwrap_or(&Value::Null);
                    obj.insert(key.to_string(), decode_bq_cell(cv, fs));
                }
                out.push(Value::Object(obj));
            }
        }
    }
    out
}
