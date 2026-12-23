use crate::{
    CommandOutput, api_get_with_headers, api_list_paginated_with_headers, api_mutate,
    format_list_with_opts, make_display_options,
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
    path: &str,
    field: &str,
    hdrs: Option<&IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    const MAX_LIST_PAGES: usize = 10_000;
    let mut all = Vec::new();
    let mut page_token: Option<String> = None;
    let mut seen_tokens: std::collections::HashSet<String> = std::collections::HashSet::new();
    for _page in 0..MAX_LIST_PAGES {
        let mut q = vec![
            ("alt", "json"),
            ("includeAllScopes", "True"),
            ("maxResults", "500"),
        ];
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
    fetch_all: bool,
    path: &str,
    hdrs: Option<&IndexMap<String, String>>,
) -> Result<Vec<Value>> {
    if fetch_all {
        crate::api_list_paginated_with_headers_all(
            ctx,
            "compute",
            COMPUTE_V1,
            path,
            &[("alt", "json"), ("maxResults", "500")],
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
            &[("alt", "json"), ("maxResults", "500")],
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
            &format!("compute/{ver}/projects/{project}/aggregated/instances"),
            "instances",
            hdrs.as_ref(),
        )?
    };

    let opts = make_display_options(
        ctx,
        "table(name, zone.basename(), machineType.basename(), scheduling.preemptible.yesno(yes=true, no=''):label=PREEMPTIBLE, networkInterfaces[0].networkIP:label=INTERNAL_IP, networkInterfaces[0].accessConfigs[0].natIP:label=EXTERNAL_IP, status)",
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
    let zone = require_zone(ctx, args)?;
    let project = ctx.require_project()?;
    let (ver, _) = compute_version_and_headers(ctx);
    gcloud_http::validate_path_segment(&project, "project")?;
    crate::validate_resource_id(&zone, "zone")?;
    let is_async = args.bool_flag("async");
    let mut vals = Vec::new();
    for name in &args.positionals {
        crate::validate_resource_id(name, "INSTANCE_NAME")?;
        let op = api_mutate(
            ctx,
            "POST",
            "compute",
            COMPUTE_V1,
            &format!("compute/{ver}/projects/{project}/zones/{zone}/instances/{name}/{action}"),
            &[("alt", "json")],
            Some(&json!({})),
        )?;
        let val = if is_async {
            op
        } else {
            crate::poll_lro(ctx, "compute", COMPUTE_V1, op, |v| {
                let op_name = v.get("name")?.as_str()?;
                crate::validate_resource_id(op_name, "operation").ok()?;
                Some(format!(
                    "compute/{ver}/projects/{project}/zones/{zone}/operations/{op_name}"
                ))
            })?
        };
        vals.push(val);
    }
    let opts = make_display_options(ctx, "yaml");
    if vals.len() == 1 {
        Ok(CommandOutput::ok(format_single(&vals[0], &opts)))
    } else {
        Ok(format_list_with_opts(ctx, vals, &opts))
    }
}

fn instances_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "INSTANCE_NAMES".into(),
            message: "Must be specified.".into(),
        });
    }
    let zone = require_zone(ctx, args)?;
    let project = ctx.require_project()?;
    let (ver, _) = compute_version_and_headers(ctx);
    gcloud_http::validate_path_segment(&project, "project")?;
    crate::validate_resource_id(&zone, "zone")?;
    let is_async = args.bool_flag("async");
    let mut vals = Vec::new();
    for name in &args.positionals {
        crate::validate_resource_id(name, "INSTANCE_NAME")?;
        let op = api_mutate(
            ctx,
            "DELETE",
            "compute",
            COMPUTE_V1,
            &format!("compute/{ver}/projects/{project}/zones/{zone}/instances/{name}"),
            &[("alt", "json")],
            None,
        )?;
        let val = if is_async {
            op
        } else {
            crate::poll_lro(ctx, "compute", COMPUTE_V1, op, |v| {
                let op_name = v.get("name")?.as_str()?;
                crate::validate_resource_id(op_name, "operation").ok()?;
                Some(format!(
                    "compute/{ver}/projects/{project}/zones/{zone}/operations/{op_name}"
                ))
            })?
        };
        vals.push(val);
    }
    let opts = make_display_options(ctx, "yaml");
    if vals.len() == 1 {
        Ok(CommandOutput::ok(format_single(&vals[0], &opts)))
    } else {
        Ok(format_list_with_opts(ctx, vals, &opts))
    }
}

fn zones_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = compute_list_page(
        ctx,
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
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/routers"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            &format!("compute/{ver}/projects/{project}/aggregated/routers"),
            "routers",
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
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/disks"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            &format!("compute/{ver}/projects/{project}/aggregated/disks"),
            "disks",
            hdrs.as_ref(),
        )?
    };
    let opts = make_display_options(
        ctx,
        "table(name, firstof(zone, region).basename():label=LOCATION, sizeGb:label=SIZE_GB, type.basename(), status)",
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
        fetch_all,
        &format!("compute/{ver}/projects/{project}/global/networks"),
        hdrs.as_ref(),
    )?;
    for item in &mut items {
        if let Some(obj) = item.as_object_mut() {
            let subnet_mode = if obj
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
        "table(name, autoCreateSubnetworks.yesno(yes=AUTO, no=CUSTOM):label=SUBNET_MODE, routingConfig.routingMode:label=BGP_ROUTING_MODE, IPv4Range:label=IPV4_RANGE, gatewayIPv4:label=GATEWAY_IPV4, internalIpv6Range:label=INTERNAL_IPV6_RANGE)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn networks_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    crate::validate_resource_id(name, "NAME")?;
    let project = ctx.require_project()?;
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
                has_client_filter,
                &path,
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            &format!("compute/{ver}/projects/{project}/aggregated/subnetworks"),
            "subnetworks",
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
        "table(name, region.basename(), network.basename(), ipCidrRange:label=RANGE, stackType:label=STACK_TYPE)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn firewalls_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let re = compile_compute_regexp(ctx, args)?;
    let fetch_all = re.is_some() || !args.positionals.is_empty();
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = compute_list_page(
        ctx,
        fetch_all,
        &format!("compute/{ver}/projects/{project}/global/firewalls"),
        hdrs.as_ref(),
    )?;
    let opts = make_display_options(
        ctx,
        "table(name, network.basename(), direction, priority, sourceRanges.list():label=SRC_RANGES, disabled)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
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
    let items = if args.bool_flag("global") {
        compute_list_page(
            ctx,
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
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/addresses"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            &format!("compute/{ver}/projects/{project}/aggregated/addresses"),
            "addresses",
            hdrs.as_ref(),
        )?
    };
    let opts = make_display_options(ctx, "table(name, address, region.basename(), status)");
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
                fetch_all,
                &format!("compute/{ver}/projects/{project}/zones/{z}/machineTypes"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            &format!("compute/{ver}/projects/{project}/aggregated/machineTypes"),
            "machineTypes",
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
    let items = if args.bool_flag("global") {
        compute_list_page(
            ctx,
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
                fetch_all,
                &format!("compute/{ver}/projects/{project}/regions/{r}/operations"),
                hdrs.as_ref(),
            )?);
        }
        out
    } else {
        api_list_aggregated_with_headers(
            ctx,
            &format!("compute/{ver}/projects/{project}/aggregated/operations"),
            "operations",
            hdrs.as_ref(),
        )?
    };
    let opts = make_display_options(
        ctx,
        "table(name, operationType:label=TYPE, targetLink.basename():label=TARGET, status, insertTime:label=TIMESTAMP)",
    );
    Ok(format_compute_list(ctx, args, re.as_ref(), items, &opts))
}

fn simple_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    crate::validate_resource_id(name, "NAME")?;
    let project = ctx.require_project()?;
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
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    crate::validate_resource_id(name, "NAME")?;
    let project = ctx.require_project()?;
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
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    crate::validate_resource_id(name, "NAME")?;
    let zone = require_zone(ctx, args)?;
    crate::validate_resource_id(&zone, "zone")?;
    let project = ctx.require_project()?;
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
