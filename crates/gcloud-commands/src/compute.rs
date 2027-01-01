use crate::{
    CommandOutput, api_get_with_headers, api_list_paginated_with_headers, format_list_with_opts,
    make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use indexmap::IndexMap;
use serde_json::{Value, json};

const COMPUTE_V1: &str = "https://compute.googleapis.com/";

fn compute_version_and_headers(
    ctx: &RuntimeContext,
) -> (&'static str, Option<IndexMap<String, String>>) {
    if ctx.command_dot_path.starts_with("gcloud.beta.") {
        ("beta", None)
    } else if ctx.command_dot_path.starts_with("gcloud.alpha.") {
        ("alpha", None)
    } else {
        let mut h = IndexMap::new();
        h.insert("X-Goog-Api-Version".into(), "2026-11-01".into());
        ("v1", Some(h))
    }
}

pub fn dispatch(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["instances", "list"] => Ok(Some(instances_list(ctx, args)?)),
        ["instances", "describe"] => Ok(Some(instances_describe(ctx, args)?)),
        ["instances", "start"] => Ok(Some(instances_action(ctx, args, "start")?)),
        ["instances", "stop"] => Ok(Some(instances_action(ctx, args, "stop")?)),
        ["instances", "reset"] => Ok(Some(instances_action(ctx, args, "reset")?)),
        ["instances", "delete"] => Ok(Some(instances_delete(ctx, args)?)),
        ["zones", "list"] => Ok(Some(zones_list(ctx, args)?)),
        ["zones", "describe"] => Ok(Some(simple_get(ctx, args, "zones")?)),
        ["regions", "list"] => Ok(Some(regions_list(ctx, args)?)),
        ["regions", "describe"] => Ok(Some(simple_get(ctx, args, "regions")?)),
        ["disks", "list"] => Ok(Some(disks_list(ctx, args)?)),
        ["disks", "describe"] => Ok(Some(disks_describe(ctx, args)?)),
        ["networks", "list"] => Ok(Some(networks_list(ctx, args)?)),
        ["networks", "describe"] => Ok(Some(networks_describe(ctx, args)?)),
        ["networks", "subnets", "list"] => Ok(Some(subnets_list(ctx, args)?)),
        ["firewall-rules", "list"] => Ok(Some(firewalls_list(ctx, args)?)),
        ["firewall-rules", "describe"] => Ok(Some(global_get(ctx, args, "firewalls")?)),
        ["addresses", "list"] => Ok(Some(addresses_list(ctx, args)?)),
        ["routers", "list"] => Ok(Some(routers_list(ctx, args)?)),
        ["machine-types", "list"] => Ok(Some(machine_types_list(ctx, args)?)),
        ["project-info", "describe"] => Ok(Some(project_info_describe(ctx)?)),
        ["operations", "list"] => Ok(Some(operations_list(ctx, args)?)),
        _ => Ok(None),
    }
}

fn require_zone(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<String> {
    if let Some(z) = args.flag("zone") {
        return Ok(z.to_string());
    }
    if let Some(z) = ctx.config.get_property("compute", "zone", &ctx.flags) {
        return Ok(z);
    }
    Err(GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: "--zone".into(),
        message: "Zone must be specified via --zone or compute/zone property.".into(),
    })
}

/// Parse a Compute self-link URI (`https://.../compute/<ver>/projects/<p>/{zones/<z>|regions/<r>|global}/<coll>/<name>`
/// or `projects/<p>/...`) into `(project, scope_kind, scope_val, name)`.
#[allow(clippy::type_complexity)]
fn parse_compute_self_link(raw: &str) -> Option<(String, Option<(&'static str, String)>, String)> {
    let rel = if let Some(after_scheme) = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
    {
        let slash = after_scheme.find('/')?;
        let path_part = after_scheme[slash + 1..].split(['?', '#']).next()?;
        let idx = path_part.find("projects/")?;
        &path_part[idx..]
    } else if raw.starts_with("projects/") {
        raw.split(['?', '#']).next()?
    } else {
        return None;
    };
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() == 6 && parts[0] == "projects" && parts[2] == "zones" {
        return Some((
            parts[1].to_string(),
            Some(("zones", parts[3].to_string())),
            parts[5].to_string(),
        ));
    }
    if parts.len() == 6 && parts[0] == "projects" && parts[2] == "regions" {
        return Some((
            parts[1].to_string(),
            Some(("regions", parts[3].to_string())),
            parts[5].to_string(),
        ));
    }
    if parts.len() == 5 && parts[0] == "projects" && parts[2] == "global" {
        return Some((
            parts[1].to_string(),
            Some(("global", String::new())),
            parts[4].to_string(),
        ));
    }
    if parts.len() == 4 && parts[0] == "projects" {
        return Some((parts[1].to_string(), None, parts[3].to_string()));
    }
    None
}

fn flatten_aggregated_items(resp: Value, field: &str) -> Vec<Value> {
    let mut items = Vec::new();
    if let Some(map) = resp.get("items").and_then(|v| v.as_object()) {
        for (_scope, scoped) in map {
            if let Some(arr) = scoped.get(field).and_then(|v| v.as_array()) {
                items.extend(arr.iter().cloned());
            }
        }
    }
    items
}

fn api_list_aggregated_with_headers(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    path: &str,
    field: &str,
    include_all_scopes: bool,
    hdrs: Option<&IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    const MAX_LIST_PAGES: usize = 10_000;
    let max_results = match (ctx.flags.page_size, ctx.flags.limit) {
        (Some(ps), Some(lim)) => ps.min(lim).min(500),
        (Some(ps), None) => ps.min(500),
        (None, Some(lim)) => lim.min(500),
        (None, None) => 500,
    }
    .to_string();
    let allow_partial_error = ctx
        .config
        .get_validated_bool("compute", "allow_partial_error", &ctx.flags, true)
        .unwrap_or(true);
    let can_stop_early = ctx.flags.filter.is_none()
        && ctx.flags.sort_by.is_empty()
        && ctx.flags.flatten.is_empty()
        && args.positionals.is_empty()
        && args.flag("regexp").is_none()
        && args.flag("network").is_none();
    let mut all = Vec::new();
    let mut page_token: Option<String> = None;
    let mut seen_tokens: std::collections::HashSet<String> = std::collections::HashSet::new();
    for _page in 0..MAX_LIST_PAGES {
        let mut q = vec![("alt", "json")];
        if include_all_scopes && allow_partial_error {
            q.push(("includeAllScopes", "True"));
        }
        q.push(("maxResults", max_results.as_str()));
        if let Some(ref pt) = page_token {
            q.push(("pageToken", pt.as_str()));
        }
        let val = match api_get_with_headers(ctx, "compute", COMPUTE_V1, path, &q, hdrs) {
            Ok(v) => v,
            Err(e) => {
                // Python Compute ListCommand yields lazily after opening JsonPrinter, flushing `[]\n` on error.
                if ctx.user_output_enabled()
                    && ctx.flags.format.as_deref() == Some("json")
                    && all.is_empty()
                {
                    use std::io::Write;
                    let _ = std::io::stdout().write_all(b"[]\n");
                }
                return Err(e);
            }
        };
        let next = val
            .get("nextPageToken")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        all.extend(flatten_aggregated_items(val, field));
        if can_stop_early
            && let Some(lim) = ctx.flags.limit
            && all.len() >= lim
        {
            break;
        }
        match next {
            Some(tok) if seen_tokens.insert(tok.clone()) => page_token = Some(tok),
            _ => break,
        }
    }
    Ok(all)
}

fn compile_compute_regexp(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<Option<regex::Regex>> {
    let Some(pat) = args.flag("regexp") else {
        return Ok(None);
    };
    let anchored = format!("^(?:{pat})$");
    let re = regex::Regex::new(&anchored).map_err(|e| GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: "--regexp".into(),
        message: format!("Invalid regular expression '{pat}': {e}"),
    })?;
    Ok(Some(re))
}

fn apply_compute_list_filters(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    re: Option<&regex::Regex>,
    items: &mut Vec<Value>,
) -> String {
    let mut stderr = String::new();
    if !args.positionals.is_empty() {
        if ctx.user_output_enabled() {
            stderr.push_str(
                "WARNING: Filtering by positional NAME arguments is deprecated. Please use `--filter=\"name=( ... )\"` instead.\n",
            );
        }
        items.retain(|item| {
            item.get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|n| args.positionals.iter().any(|p| p == n))
        });
    }
    if let Some(re) = re {
        if ctx.user_output_enabled() {
            stderr.push_str(
                "WARNING: Flag `--regexp` is deprecated. Use `--filter=\"name~'REGEXP'\"` instead.\n",
            );
        }
        items.retain(|item| {
            item.get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|n| re.is_match(n))
        });
    }
    stderr
}

fn parse_nonempty_csv_flag(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    plural: &str,
    singular: &str,
) -> Result<Option<Vec<String>>> {
    let (flag_label, raw_opt) = if let Some(v) = args.flag(plural) {
        (format!("--{plural}"), Some(v))
    } else if let Some(v) = args.flag(singular) {
        (format!("--{singular}"), Some(v))
    } else {
        (format!("--{plural}"), None)
    };
    let Some(raw) = raw_opt else {
        return Ok(None);
    };
    let vals: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if vals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: flag_label,
            message: "not enough args".into(),
        });
    }
    Ok(Some(vals))
}

fn format_compute_list(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    re: Option<&regex::Regex>,
    mut items: Vec<Value>,
    opts: &gcloud_format::DisplayOptions,
) -> CommandOutput {
    let warn = apply_compute_list_filters(ctx, args, re, &mut items);
    let mut out = format_list_with_opts(ctx, items, opts);
    if !warn.is_empty() {
        out.stderr = format!("{warn}{}", out.stderr);
    }
    out
}

fn compute_list_page(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    fetch_all: bool,
    path: &str,
    hdrs: Option<&IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    let max_results = ctx.flags.page_size.unwrap_or(500).min(500).to_string();
    let filter_param = args.flag("regexp").map(|pat| {
        let escaped = pat.replace('\\', "\\\\").replace('"', "\\\"");
        format!("name eq \".*(^{escaped}$).*\"")
    });
    let mut q: Vec<(&str, &str)> = vec![("alt", "json")];
    if let Some(ref f) = filter_param {
        q.push(("filter", f.as_str()));
    }
    q.push(("maxResults", max_results.as_str()));
    if fetch_all {
        crate::api_list_paginated_with_headers_all(
            ctx,
            "compute",
            COMPUTE_V1,
            path,
            &q,
            "items",
            "pageToken",
            hdrs,
        )
    } else {
        api_list_paginated_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            path,
            &q,
            "items",
            "pageToken",
            hdrs,
        )
    }
}

fn instances_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let zones_opt = parse_nonempty_csv_flag(ctx, args, "zones", "zone")?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = if let Some(zones) = zones_opt {
        let mut out = Vec::new();
        for z in zones {
            crate::validate_resource_id(&z, "zone")?;
            let part = compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/zones/{z}/instances"),
                hdrs.as_ref(),
            )?;
            out.extend(part);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/instances"),
            "instances",
            true,
            hdrs.as_ref(),
        )?
    };

    let opts = make_display_options(
        ctx,
        "table(name, zone.basename(), machineType.basename(), scheduling.preemptible.yesno(yes=true, no=''):label=PREEMPTIBLE, networkInterfaces[].networkIP.notnull().list():label=INTERNAL_IP, networkInterfaces[].accessConfigs[0].natIP.notnull().list():label=EXTERNAL_IP, status)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn instances_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    zonal_get(ctx, args, "instances")
}

fn instances_action(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    action: &str,
) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "INSTANCE_NAMES".into(),
            message: "Must be specified.".into(),
        });
    }
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let is_async = args.bool_flag("async");
    let mut query_owned: Vec<(&str, String)> = vec![("alt", "json".to_string())];
    if action == "stop" {
        if let Some(dls) = args.flag("discard-local-ssd") {
            let v = if matches!(dls.to_ascii_lowercase().as_str(), "false" | "0" | "no") {
                "False"
            } else {
                "True"
            };
            query_owned.push(("discardLocalSsd", v.to_string()));
        }
        if args.bool_flag("no-graceful-shutdown") {
            query_owned.push(("noGracefulShutdown", "True".to_string()));
        }
    }
    let query_refs: Vec<(&str, &str)> = query_owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut vals = Vec::new();
    let mut stderr = String::new();
    for raw_name in &args.positionals {
        let (project, zone, name) =
            if let Some((p, Some(("zones", z)), n)) = parse_compute_self_link(raw_name) {
                (p, z, n)
            } else {
                (
                    ctx.require_project()?,
                    require_zone(ctx, args)?,
                    raw_name.clone(),
                )
            };
        gcloud_http::validate_path_segment(&project, "project")?;
        crate::validate_resource_id(&zone, "zone")?;
        crate::validate_resource_id(&name, "INSTANCE_NAME")?;
        let op = crate::api_mutate_with_headers(
            ctx,
            "POST",
            "compute",
            COMPUTE_V1,
            &format!("compute/{ver}/projects/{project}/zones/{zone}/instances/{name}/{action}"),
            &query_refs,
            None,
            hdrs.as_ref(),
        )?;
        let val = if is_async {
            if ctx.user_output_enabled() && matches!(action, "start" | "stop") {
                let verb = if action == "start" { "Start" } else { "Stop" };
                let op_link = op
                    .get("selfLink")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        let op_name = op.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        format!(
                            "https://compute.googleapis.com/compute/{ver}/projects/{project}/zones/{zone}/operations/{op_name}"
                        )
                    });
                stderr.push_str(&format!(
                    "{verb} instance in progress for [{op_link}].\nUse [gcloud compute operations describe URI] command to check the status of the operation(s).\n"
                ));
            } else if ctx.user_output_enabled() {
                let fallback_link = format!(
                    "https://www.googleapis.com/compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"
                );
                let target_link = op
                    .get("targetLink")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&fallback_link);
                stderr.push_str(&format!("Updated [{target_link}].\n"));
            }
            op
        } else {
            let done_op =
                crate::poll_compute_lro(ctx, "compute", COMPUTE_V1, op, hdrs.as_ref(), |v| {
                    let op_name = v.get("name")?.as_str()?;
                    crate::validate_resource_id(op_name, "operation").ok()?;
                    Some(format!(
                        "compute/{ver}/projects/{project}/zones/{zone}/operations/{op_name}"
                    ))
                })?;
            let fallback_link = format!(
                "https://www.googleapis.com/compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"
            );
            let target_link = done_op
                .get("targetLink")
                .and_then(|v| v.as_str())
                .unwrap_or(&fallback_link)
                .to_string();
            if action == "start" {
                let inst = api_get_with_headers(
                    ctx,
                    "compute",
                    COMPUTE_V1,
                    &format!("compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"),
                    &[("alt", "json")],
                    hdrs.as_ref(),
                )
                .unwrap_or(done_op);
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!("Updated [{target_link}].\n"));
                    if let Some(nics) = inst.get("networkInterfaces").and_then(|v| v.as_array()) {
                        for nic in nics {
                            if let Some(ip) = nic.get("networkIP").and_then(|v| v.as_str()) {
                                stderr.push_str(&format!("Instance internal IP is {ip}\n"));
                            }
                            if let Some(acs) = nic.get("accessConfigs").and_then(|v| v.as_array()) {
                                for ac in acs {
                                    if let Some(nat) = ac.get("natIP").and_then(|v| v.as_str()) {
                                        stderr
                                            .push_str(&format!("Instance external IP is {nat}\n"));
                                    }
                                }
                            }
                        }
                    }
                }
                inst
            } else {
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!("Updated [{target_link}].\n"));
                }
                done_op
            }
        };
        vals.push(val);
    }
    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "yaml");
        let stdout = if vals.len() == 1 {
            format_single(&vals[0], &opts)
        } else {
            format_list_with_opts(ctx, vals, &opts).stdout
        };
        return Ok(CommandOutput::with_stderr(stdout, stderr));
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn instances_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "INSTANCE_NAMES".into(),
            message: "Must be specified.".into(),
        });
    }
    let delete_disks = args.flag("delete-disks");
    let keep_disks = args.flag("keep-disks");
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--delete-disks", delete_disks.is_some()),
            ("--keep-disks", keep_disks.is_some()),
        ],
    )?;
    let disk_auto_delete_policy: Option<(bool, &'static str)> = if let Some(v) = delete_disks {
        match v {
            "all" => Some((true, "all")),
            "boot" => Some((true, "boot")),
            "data" => Some((true, "data")),
            other => {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--delete-disks".into(),
                    message: format!(
                        "Invalid choice: '{other}'. Expected one of: all, boot, data."
                    ),
                });
            }
        }
    } else if let Some(v) = keep_disks {
        match v {
            "all" => Some((false, "all")),
            "boot" => Some((false, "boot")),
            "data" => Some((false, "data")),
            other => {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--keep-disks".into(),
                    message: format!(
                        "Invalid choice: '{other}'. Expected one of: all, boot, data."
                    ),
                });
            }
        }
    } else {
        None
    };
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let is_async = args.bool_flag("async");
    let mut del_q: Vec<(&str, &str)> = vec![("alt", "json")];
    if args.bool_flag("no-graceful-shutdown") {
        del_q.push(("noGracefulShutdown", "True"));
    }
    let mut resolved_targets: Vec<(String, String, String)> = Vec::new();
    for raw_name in &args.positionals {
        let (project, zone, name) =
            if let Some((p, Some(("zones", z)), n)) = parse_compute_self_link(raw_name) {
                (p, z, n)
            } else {
                (
                    ctx.require_project()?,
                    require_zone(ctx, args)?,
                    raw_name.clone(),
                )
            };
        gcloud_http::validate_path_segment(&project, "project")?;
        crate::validate_resource_id(&zone, "zone")?;
        crate::validate_resource_id(&name, "INSTANCE_NAME")?;
        resolved_targets.push((project, zone, name));
    }
    let mut prompt_lines = String::from(
        "The following instances will be deleted. Any attached disks configured to be auto-deleted will be deleted unless they are attached to any other instances or the `--keep-disks` flag is given and specifies them for keeping. Deleting a disk is irreversible and any data on the disk will be lost.\n",
    );
    for (_, z, n) in &resolved_targets {
        prompt_lines.push_str(&format!(" - [{n}] in [{z}]\n"));
    }
    if !crate::prompt_continue_bool(
        ctx,
        Some(&prompt_lines),
        "Do you want to continue",
        true,
        true,
    )? {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Deletion aborted by user.".into(),
        });
    }
    let mut vals = Vec::new();
    let mut stderr = String::new();
    for (project, zone, name) in resolved_targets {
        // Upstream `compute instances delete --delete-disks/--keep-disks`: GET instance, then
        // call `POST .../setDiskAutoDelete?alt=json&autoDelete=...&deviceName=...` for each matching disk.
        if let Some((want_auto_delete, scope)) = disk_auto_delete_policy {
            let inst = api_get_with_headers(
                ctx,
                "compute",
                COMPUTE_V1,
                &format!("compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"),
                &[("alt", "json")],
                hdrs.as_ref(),
            )?;
            if let Some(disks) = inst.get("disks").and_then(|d| d.as_array()) {
                for disk in disks {
                    let is_boot = disk.get("boot").and_then(|b| b.as_bool()).unwrap_or(false);
                    let cur_ad = disk
                        .get("autoDelete")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false);
                    let applies = match scope {
                        "all" => true,
                        "boot" => is_boot,
                        "data" => !is_boot,
                        _ => false,
                    };
                    if applies
                        && cur_ad != want_auto_delete
                        && let Some(dev_name) = disk.get("deviceName").and_then(|v| v.as_str())
                    {
                        let ad_str = if want_auto_delete { "True" } else { "False" };
                        let ad_op = crate::api_mutate_with_headers(
                            ctx,
                            "POST",
                            "compute",
                            COMPUTE_V1,
                            &format!(
                                "compute/{ver}/projects/{project}/zones/{zone}/instances/{name}/setDiskAutoDelete"
                            ),
                            &[
                                ("alt", "json"),
                                ("autoDelete", ad_str),
                                ("deviceName", dev_name),
                            ],
                            None,
                            hdrs.as_ref(),
                        )?;
                        let _ = crate::poll_compute_lro(
                            ctx,
                            "compute",
                            COMPUTE_V1,
                            ad_op,
                            hdrs.as_ref(),
                            |v| {
                                let op_name = v.get("name")?.as_str()?;
                                crate::validate_resource_id(op_name, "operation").ok()?;
                                Some(format!(
                                    "compute/{ver}/projects/{project}/zones/{zone}/operations/{op_name}"
                                ))
                            },
                        )?;
                    }
                }
            }
        }
        let op = crate::api_mutate_with_headers(
            ctx,
            "DELETE",
            "compute",
            COMPUTE_V1,
            &format!("compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"),
            &del_q,
            None,
            hdrs.as_ref(),
        )?;
        let val = if is_async {
            op
        } else {
            crate::poll_compute_lro(ctx, "compute", COMPUTE_V1, op, hdrs.as_ref(), |v| {
                let op_name = v.get("name")?.as_str()?;
                crate::validate_resource_id(op_name, "operation").ok()?;
                Some(format!(
                    "compute/{ver}/projects/{project}/zones/{zone}/operations/{op_name}"
                ))
            })?
        };
        if ctx.user_output_enabled() {
            let fallback_link = format!(
                "https://www.googleapis.com/compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"
            );
            let target_link = val
                .get("targetLink")
                .and_then(|v| v.as_str())
                .unwrap_or(&fallback_link);
            stderr.push_str(&format!("Deleted [{target_link}].\n"));
        }
        vals.push(val);
    }
    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "yaml");
        let stdout = if vals.len() == 1 {
            format_single(&vals[0], &opts)
        } else {
            format_list_with_opts(ctx, vals, &opts).stdout
        };
        return Ok(CommandOutput::with_stderr(stdout, stderr));
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn zones_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = compute_list_page(
        ctx,
        args,
        fetch_all,
        &format!("compute/{ver}/projects/{project}/zones"),
        hdrs.as_ref(),
    )?;
    let opts = make_display_options(
        ctx,
        "table(name, region.basename(), status, maintenanceWindows.nextWindowTime:label=NEXT_MAINTENANCE, deprecated.deleted:label=TURNDOWN_DATE)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn regions_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let mut items = compute_list_page(
        ctx,
        args,
        fetch_all,
        &format!("compute/{ver}/projects/{project}/regions"),
        hdrs.as_ref(),
    )?;
    for item in &mut items {
        normalize_compute_quotas_to_float(item);
    }
    let opts = make_display_options(
        ctx,
        "table(name, quotas.metric.CPUS.quota():optional:label=CPUS, quotas.metric.DISKS_TOTAL_GB.quota():optional:label=DISKS_GB, quotas.metric.IN_USE_ADDRESSES.quota():optional:label=ADDRESSES, quotas.metric.STATIC_ADDRESSES.quota():optional:label=RESERVED_ADDRESSES, status:label=STATUS, deprecated.deleted:label=TURNDOWN_DATE)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn normalize_compute_quotas_to_float(val: &mut Value) {
    if let Some(arr) = val.get_mut("quotas").and_then(|q| q.as_array_mut()) {
        for q in arr {
            if let Some(obj) = q.as_object_mut() {
                for field in ["limit", "usage"] {
                    if let Some(n) = obj.get(field).and_then(|v| v.as_f64())
                        && let Some(num) = serde_json::Number::from_f64(n)
                    {
                        obj.insert(field.into(), Value::Number(num));
                    }
                }
            }
        }
    }
}

fn routers_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let regions_opt = parse_nonempty_csv_flag(ctx, args, "regions", "region")?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = if let Some(regions) = regions_opt {
        let mut out = Vec::new();
        for r in regions {
            crate::validate_resource_id(&r, "region")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/routers"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/routers"),
            "routers",
            true,
            hdrs.as_ref(),
        )?
    };
    let opts = make_display_options(ctx, "table(name, region.basename(), network.basename())");
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn disks_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--zone", args.flag("zone").is_some()),
            ("--region", args.flag("region").is_some()),
        ],
    )?;
    if let Some(raw_name) = args.positionals.first()
        && let Some((project, Some((scope_kind, scope_val)), name)) =
            parse_compute_self_link(raw_name)
    {
        gcloud_http::validate_path_segment(&project, "project")?;
        crate::validate_resource_id(&scope_val, scope_kind)?;
        crate::validate_resource_id(&name, "NAME")?;
        let (ver, hdrs) = compute_version_and_headers(ctx);
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/{ver}/projects/{project}/{scope_kind}/{scope_val}/disks/{name}"),
            &[("alt", "json")],
            hdrs.as_ref(),
        )?;
        let opts = make_display_options(ctx, "yaml");
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    // Resolve scope: explicit --region / --zone first, then compute/zone, then compute/region
    let resolved_region = if let Some(r) = args.flag("region") {
        Some(r.to_string())
    } else if args.flag("zone").is_some()
        || ctx
            .config
            .get_property("compute", "zone", &ctx.flags)
            .is_some()
    {
        None
    } else {
        ctx.config.get_property("compute", "region", &ctx.flags)
    };
    if let Some(region) = resolved_region {
        let name = args
            .positionals
            .first()
            .ok_or_else(|| GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "NAME".into(),
                message: "Must be specified.".into(),
            })?;
        crate::validate_resource_id(&region, "region")?;
        crate::validate_resource_id(name, "NAME")?;
        let project = ctx.require_project()?;
        let (ver, hdrs) = compute_version_and_headers(ctx);
        gcloud_http::validate_path_segment(&project, "project")?;
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/{ver}/projects/{project}/regions/{region}/disks/{name}"),
            &[("alt", "json")],
            hdrs.as_ref(),
        )?;
        let opts = make_display_options(ctx, "yaml");
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    zonal_get(ctx, args, "disks")
}

fn disks_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            (
                "--zones",
                args.flag("zones").is_some() || args.flag("zone").is_some(),
            ),
            (
                "--regions",
                args.flag("regions").is_some() || args.flag("region").is_some(),
            ),
        ],
    )?;
    let re = compile_compute_regexp(ctx, args)?;
    let zones_opt = parse_nonempty_csv_flag(ctx, args, "zones", "zone")?;
    let regions_opt = parse_nonempty_csv_flag(ctx, args, "regions", "region")?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = if let Some(zones) = zones_opt {
        let mut out = Vec::new();
        for z in zones {
            crate::validate_resource_id(&z, "zone")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/zones/{z}/disks"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else if let Some(regions) = regions_opt {
        let mut out = Vec::new();
        for r in regions {
            crate::validate_resource_id(&r, "region")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/disks"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/disks"),
            "disks",
            true,
            hdrs.as_ref(),
        )?
    };
    let opts = make_display_options(
        ctx,
        "table(name, firstof(zone, region).basename():label=LOCATION, zone.yesno(yes=zone, no=region):label=LOCATION_SCOPE, sizeGb:label=SIZE_GB, type.basename(), status)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn networks_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let mut items = compute_list_page(
        ctx,
        args,
        fetch_all,
        &format!("compute/{ver}/projects/{project}/global/networks"),
        hdrs.as_ref(),
    )?;
    for item in &mut items {
        if let Some(obj) = item.as_object_mut() {
            let subnet_mode = if obj
                .get("IPv4Range")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty())
            {
                "LEGACY"
            } else if obj
                .get("autoCreateSubnetworks")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                "AUTO"
            } else {
                "CUSTOM"
            };
            obj.insert("x_gcloud_subnet_mode".into(), json!(subnet_mode));
            if let Some(rm) = obj
                .get("routingConfig")
                .and_then(|r| r.get("routingMode"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
            {
                obj.insert("x_gcloud_bgp_routing_mode".into(), json!(rm));
            }
        }
    }
    let opts = make_display_options(
        ctx,
        "table(name, x_gcloud_subnet_mode:label=SUBNET_MODE, routingConfig.routingMode:label=BGP_ROUTING_MODE, IPv4Range:label=IPV4_RANGE, gatewayIPv4:label=GATEWAY_IPV4, internalIpv6Range:label=INTERNAL_IPV6_RANGE)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn networks_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw_name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let (project, name) = if let Some((p, _, n)) = parse_compute_self_link(raw_name) {
        (p, n)
    } else {
        (ctx.require_project()?, raw_name.clone())
    };
    crate::validate_resource_id(&name, "NAME")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    gcloud_http::validate_path_segment(&project, "project")?;
    let mut val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/{ver}/projects/{project}/global/networks/{name}"),
        &[("alt", "json")],
        hdrs.as_ref(),
    )?;
    if let Some(obj) = val.as_object_mut() {
        let subnet_mode = if obj
            .get("IPv4Range")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
        {
            "LEGACY"
        } else if obj
            .get("autoCreateSubnetworks")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            "AUTO"
        } else {
            "CUSTOM"
        };
        obj.insert("x_gcloud_subnet_mode".into(), json!(subnet_mode));
        if let Some(rm) = obj
            .get("routingConfig")
            .and_then(|r| r.get("routingMode"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
        {
            obj.insert("x_gcloud_bgp_routing_mode".into(), json!(rm));
        }
    }
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn subnets_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let regions_opt = parse_nonempty_csv_flag(ctx, args, "regions", "region")?;
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let has_client_filter =
        args.flag("network").is_some() || re.is_some() || !args.positionals.is_empty();
    let mut items = if let Some(regions) = regions_opt {
        let mut out = Vec::new();
        for r in regions {
            crate::validate_resource_id(&r, "region")?;
            let path = format!("compute/{ver}/projects/{project}/regions/{r}/subnetworks");
            out.extend(compute_list_page(
                ctx,
                args,
                has_client_filter,
                &path,
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/subnetworks"),
            "subnetworks",
            true,
            hdrs.as_ref(),
        )?
    };
    if let Some(net) = args.flag("network") {
        let is_qualified = net.contains('/');
        let suffix = format!("/{net}");
        items.retain(|item| {
            item.get("network")
                .and_then(|v| v.as_str())
                .is_some_and(|n| {
                    if is_qualified {
                        n == net || n.ends_with(&suffix)
                    } else {
                        n == net || n.rsplit('/').next() == Some(net)
                    }
                })
        });
    }
    let opts = make_display_options(
        ctx,
        "table(name, region.basename(), network.basename(), ipCidrRange:label=RANGE, stackType:label=STACK_TYPE, ipv6AccessType:label=IPV6_ACCESS_TYPE, internalIpv6Prefix:label=INTERNAL_IPV6_PREFIX, externalIpv6Prefix:label=EXTERNAL_IPV6_PREFIX)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn format_firewall_rule_list(arr: Option<&Vec<Value>>) -> String {
    let Some(rules) = arr else {
        return String::new();
    };
    rules
        .iter()
        .filter_map(|r| {
            let proto = r.get("IPProtocol").and_then(|v| v.as_str())?;
            if let Some(ports) = r.get("ports").and_then(|v| v.as_array())
                && !ports.is_empty()
            {
                let ps: Vec<String> = ports
                    .iter()
                    .filter_map(|p| p.as_str())
                    .map(|p| format!("{proto}:{p}"))
                    .collect();
                Some(ps.join(","))
            } else {
                Some(proto.to_string())
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn firewalls_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let mut items = compute_list_page(
        ctx,
        args,
        fetch_all,
        &format!("compute/{ver}/projects/{project}/global/firewalls"),
        hdrs.as_ref(),
    )?;
    let is_default_table = crate::uses_default_table_format(ctx);
    if is_default_table {
        for item in &mut items {
            let allow_s = format_firewall_rule_list(item.get("allowed").and_then(|v| v.as_array()));
            let deny_s = format_firewall_rule_list(item.get("denied").and_then(|v| v.as_array()));
            if let Some(obj) = item.as_object_mut() {
                obj.insert("__allow".into(), json!(allow_s));
                obj.insert("__deny".into(), json!(deny_s));
            }
        }
    }
    let opts = make_display_options(
        ctx,
        "table(name, network.basename(), direction, priority, __allow:label=ALLOW, __deny:label=DENY, disabled)",
    );
    let mut out = format_compute_list(ctx, args, re.as_ref(), items, &opts);
    if is_default_table && ctx.user_output_enabled() {
        if out.stdout.is_empty() {
            out.stderr = out.stderr.replace("Listed 0 items.\n", "");
        }
        out.stderr.push_str(
            "\nTo show all fields of the firewall, please show in JSON format: --format=json\nTo show all fields in table format, please see the examples in --help.\n",
        );
    }
    Ok(out)
}

fn addresses_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--global", args.bool_flag("global")),
            (
                "--regions",
                args.flag("regions").is_some() || args.flag("region").is_some(),
            ),
        ],
    )?;
    let re = compile_compute_regexp(ctx, args)?;
    let regions_opt = parse_nonempty_csv_flag(ctx, args, "regions", "region")?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let mut items = if args.bool_flag("global") {
        compute_list_page(
            ctx,
            args,
            fetch_all,
            &format!("compute/{ver}/projects/{project}/global/addresses"),
            hdrs.as_ref(),
        )?
    } else if let Some(regions) = regions_opt {
        let mut out = Vec::new();
        for r in regions {
            crate::validate_resource_id(&r, "region")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/addresses"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/addresses"),
            "addresses",
            true,
            hdrs.as_ref(),
        )?
    };
    if crate::uses_default_table_format(ctx) {
        for item in &mut items {
            let addr = item.get("address").and_then(|v| v.as_str()).unwrap_or("");
            let formatted = if let Some(pl) = item.get("prefixLength").and_then(|v| v.as_i64()) {
                format!("{addr}/{pl}")
            } else {
                addr.to_string()
            };
            if let Some(obj) = item.as_object_mut() {
                obj.insert("__addr_range".into(), json!(formatted));
            }
        }
    }
    let opts = make_display_options(
        ctx,
        "table(name, __addr_range:label=ADDRESS/RANGE, addressType:label=TYPE, purpose, network.basename(), region.basename(), subnetwork.basename():label=SUBNET, status)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn machine_types_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let zones_opt = parse_nonempty_csv_flag(ctx, args, "zones", "zone")?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = if let Some(zones) = zones_opt {
        let mut out = Vec::new();
        for z in zones {
            crate::validate_resource_id(&z, "zone")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/zones/{z}/machineTypes"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/machineTypes"),
            "machineTypes",
            true,
            hdrs.as_ref(),
        )?
    };
    let opts = make_display_options(
        ctx,
        "table(name, zone.basename(), guestCpus:label=CPUS, memoryMb.size(units_in=MiB, units_out=GiB, precision=2):label=MEMORY_GB, deprecated.state:label=DEPRECATED)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn project_info_describe(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let mut val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/{ver}/projects/{project}"),
        &[("alt", "json")],
        hdrs.as_ref(),
    )?;
    normalize_compute_quotas_to_float(&mut val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn operations_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let zones_opt = parse_nonempty_csv_flag(ctx, args, "zones", "zone")?;
    let regions_opt = parse_nonempty_csv_flag(ctx, args, "regions", "region")?;
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--global", args.bool_flag("global")),
            ("--zones", zones_opt.is_some()),
            ("--regions", regions_opt.is_some()),
        ],
    )?;
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let mut items = if args.bool_flag("global") {
        compute_list_page(
            ctx,
            args,
            fetch_all,
            &format!("compute/{ver}/projects/{project}/global/operations"),
            hdrs.as_ref(),
        )?
    } else if let Some(zones) = zones_opt {
        let mut out = Vec::new();
        for z in zones {
            crate::validate_resource_id(&z, "zone")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/zones/{z}/operations"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else if let Some(regions) = regions_opt {
        let mut out = Vec::new();
        for r in regions {
            crate::validate_resource_id(&r, "region")?;
            out.extend(compute_list_page(
                ctx,
                args,
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/operations"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            args,
            &format!("compute/{ver}/projects/{project}/aggregated/operations"),
            "operations",
            false,
            hdrs.as_ref(),
        )?
    };
    if crate::uses_default_table_format(ctx) {
        for item in &mut items {
            // Upstream `TransformOperationHttpStatus`: `httpErrorStatusCode` if non-zero,
            // else `200` when `status == "DONE"`, else `""`.
            let http_st = item
                .get("httpErrorStatusCode")
                .and_then(|v| v.as_i64())
                .filter(|&c| c > 0)
                .map(|c| c.to_string())
                .unwrap_or_else(|| {
                    if item.get("status").and_then(|v| v.as_str()) == Some("DONE") {
                        "200".to_string()
                    } else {
                        String::new()
                    }
                });
            if let Some(obj) = item.as_object_mut() {
                obj.insert("__http_status".into(), json!(http_st));
            }
        }
    }
    let opts = make_display_options(
        ctx,
        "table(name, operationType:label=TYPE, targetLink.scope():label=TARGET, __http_status:label=HTTP_STATUS, status, insertTime:label=TIMESTAMP)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn simple_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let raw_name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let (project, name) = if let Some((p, _, n)) = parse_compute_self_link(raw_name) {
        (p, n)
    } else {
        (ctx.require_project()?, raw_name.clone())
    };
    crate::validate_resource_id(&name, "NAME")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    gcloud_http::validate_path_segment(&project, "project")?;
    let mut val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/{ver}/projects/{project}/{resource}/{name}"),
        &[("alt", "json")],
        hdrs.as_ref(),
    )?;
    normalize_compute_quotas_to_float(&mut val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn global_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let raw_name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let (project, name) = if let Some((p, _, n)) = parse_compute_self_link(raw_name) {
        (p, n)
    } else {
        (ctx.require_project()?, raw_name.clone())
    };
    crate::validate_resource_id(&name, "NAME")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    gcloud_http::validate_path_segment(&project, "project")?;
    let val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/{ver}/projects/{project}/global/{resource}/{name}"),
        &[("alt", "json")],
        hdrs.as_ref(),
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn zonal_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let raw_name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let (project, zone, name) =
        if let Some((p, Some(("zones", z)), n)) = parse_compute_self_link(raw_name) {
            (p, z, n)
        } else {
            (
                ctx.require_project()?,
                require_zone(ctx, args)?,
                raw_name.clone(),
            )
        };
    crate::validate_resource_id(&name, "NAME")?;
    crate::validate_resource_id(&zone, "zone")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    gcloud_http::validate_path_segment(&project, "project")?;
    let val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/{ver}/projects/{project}/zones/{zone}/{resource}/{name}"),
        &[("alt", "json")],
        hdrs.as_ref(),
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}
