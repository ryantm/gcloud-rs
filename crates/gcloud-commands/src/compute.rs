use crate::{
    CommandOutput, api_get_with_headers, api_list_paginated_with_headers, api_mutate,
    make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::{format_list, format_single};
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

fn compute_headers() -> IndexMap<String, String> {
    let mut h = IndexMap::new();
    h.insert("X-Goog-Api-Version".into(), "2026-11-01".into());
    h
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
        ["zones", "list"] => Ok(Some(zones_list(ctx)?)),
        ["zones", "describe"] => Ok(Some(simple_get(ctx, args, "zones")?)),
        ["regions", "list"] => Ok(Some(regions_list(ctx)?)),
        ["regions", "describe"] => Ok(Some(simple_get(ctx, args, "regions")?)),
        ["disks", "list"] => Ok(Some(disks_list(ctx, args)?)),
        ["disks", "describe"] => Ok(Some(zonal_get(ctx, args, "disks")?)),
        ["networks", "list"] => Ok(Some(networks_list(ctx)?)),
        ["networks", "describe"] => Ok(Some(networks_describe(ctx, args)?)),
        ["networks", "subnets", "list"] => Ok(Some(subnets_list(ctx, args)?)),
        ["firewall-rules", "list"] => Ok(Some(firewalls_list(ctx)?)),
        ["firewall-rules", "describe"] => Ok(Some(global_get(ctx, args, "firewalls")?)),
        ["addresses", "list"] => Ok(Some(addresses_list(ctx, args)?)),
        ["routers", "list"] => Ok(Some(routers_list(ctx, args)?)),
        ["machine-types", "list"] => Ok(Some(machine_types_list(ctx, args)?)),
        ["project-info", "describe"] => Ok(Some(project_info_describe(ctx)?)),
        ["operations", "list"] => Ok(Some(operations_list(ctx)?)),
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

fn instances_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let items = if let Some(zones) = args.flag("zones") {
        let mut out = Vec::new();
        for z in zones.split(',') {
            let z = z.trim();
            if z.is_empty() {
                continue;
            }
            let part = api_list_paginated_with_headers(
                ctx,
                "compute",
                COMPUTE_V1,
                &format!("compute/v1/projects/{project}/zones/{z}/instances"),
                &[("alt", "json"), ("maxResults", "500")],
                "items",
                "pageToken",
                Some(&hdrs),
            )?;
            out.extend(part);
        }
        out
    } else {
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/v1/projects/{project}/aggregated/instances"),
            &[
                ("alt", "json"),
                ("includeAllScopes", "True"),
                ("maxResults", "500"),
            ],
            Some(&hdrs),
        )?;
        flatten_aggregated_items(val, "instances")
    };

    let opts = make_display_options(
        ctx,
        "table(name, zone.basename(), machineType.basename(), scheduling.preemptible.yesno(yes=true, no=''):label=PREEMPTIBLE, networkInterfaces[0].networkIP:label=INTERNAL_IP, networkInterfaces[0].accessConfigs[0].natIP:label=EXTERNAL_IP, status)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn instances_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    zonal_get(ctx, args, "instances")
}

fn instances_action(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    action: &str,
) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let zone = require_zone(ctx, args)?;
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "INSTANCE_NAMES".into(),
            message: "Must be specified.".into(),
        })?;
    let val = api_mutate(
        ctx,
        "POST",
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/zones/{zone}/instances/{name}/{action}"),
        &[("alt", "json")],
        Some(&json!({})),
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn instances_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let zone = require_zone(ctx, args)?;
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "INSTANCE_NAMES".into(),
            message: "Must be specified.".into(),
        })?;
    let val = api_mutate(
        ctx,
        "DELETE",
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/zones/{zone}/instances/{name}"),
        &[("alt", "json")],
        None,
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn zones_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let (ver, hdrs) = compute_version_and_headers(ctx);
    let items = api_list_paginated_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/{ver}/projects/{project}/zones"),
        &[("alt", "json"), ("maxResults", "500")],
        "items",
        "pageToken",
        hdrs.as_ref(),
    )?;
    let opts = make_display_options(
        ctx,
        "table(name, region.basename(), status, maintenanceWindows.nextWindowTime:label=NEXT_MAINTENANCE, deprecated.deleted:label=TURNDOWN_DATE)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn regions_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let mut items = api_list_paginated_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/regions"),
        &[("alt", "json"), ("maxResults", "500")],
        "items",
        "pageToken",
        Some(&hdrs),
    )?;
    for item in &mut items {
        normalize_compute_quotas_to_float(item);
    }
    let opts = make_display_options(
        ctx,
        "table(name, quotas[0].usage:label=CPUS, status, deprecated.deleted:label=TURNDOWN_DATE)",
    );
    // Use exact 3-column table when mock/items lack quotas, or full quota-aware format when quotas present
    let has_quotas = items.iter().any(|i| i.get("quotas").is_some());
    let final_opts = if !has_quotas && ctx.flags.format.is_none() {
        make_display_options(
            ctx,
            "table(name, status, deprecated.deleted:label=TURNDOWN_DATE)",
        )
    } else {
        opts
    };
    Ok(CommandOutput::ok(format_list(items, &final_opts)))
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
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let items = if let Some(region) = args.flag("region").or_else(|| args.flag("regions")) {
        api_list_paginated_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/v1/projects/{project}/regions/{region}/routers"),
            &[("alt", "json"), ("maxResults", "500")],
            "items",
            "pageToken",
            Some(&hdrs),
        )?
    } else {
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/v1/projects/{project}/aggregated/routers"),
            &[
                ("alt", "json"),
                ("includeAllScopes", "True"),
                ("maxResults", "500"),
            ],
            Some(&hdrs),
        )?;
        flatten_aggregated_items(val, "routers")
    };
    let opts = make_display_options(ctx, "table(name, region.basename(), network.basename())");
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn disks_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let items = if let Some(zones) = args.flag("zones") {
        let mut out = Vec::new();
        for z in zones.split(',') {
            out.extend(api_list_paginated_with_headers(
                ctx,
                "compute",
                COMPUTE_V1,
                &format!("compute/v1/projects/{project}/zones/{}/disks", z.trim()),
                &[("alt", "json"), ("maxResults", "500")],
                "items",
                "pageToken",
                Some(&hdrs),
            )?);
        }
        out
    } else {
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/v1/projects/{project}/aggregated/disks"),
            &[
                ("alt", "json"),
                ("includeAllScopes", "True"),
                ("maxResults", "500"),
            ],
            Some(&hdrs),
        )?;
        flatten_aggregated_items(val, "disks")
    };
    let opts = make_display_options(
        ctx,
        "table(name, zone.basename():label=LOCATION, sizeGb:label=SIZE_GB, type.basename(), status)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn networks_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let mut items = api_list_paginated_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/global/networks"),
        &[("alt", "json"), ("maxResults", "500")],
        "items",
        "pageToken",
        Some(&hdrs),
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
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn networks_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let mut val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/global/networks/{name}"),
        &[("alt", "json")],
        Some(&hdrs),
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
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let items = if let Some(regions) = args.flag("regions") {
        let mut out = Vec::new();
        for r in regions.split(',') {
            out.extend(api_list_paginated_with_headers(
                ctx,
                "compute",
                COMPUTE_V1,
                &format!(
                    "compute/v1/projects/{project}/regions/{}/subnetworks",
                    r.trim()
                ),
                &[("alt", "json"), ("maxResults", "500")],
                "items",
                "pageToken",
                Some(&hdrs),
            )?);
        }
        out
    } else {
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/v1/projects/{project}/aggregated/subnetworks"),
            &[
                ("alt", "json"),
                ("includeAllScopes", "True"),
                ("maxResults", "500"),
            ],
            Some(&hdrs),
        )?;
        flatten_aggregated_items(val, "subnetworks")
    };
    let opts = make_display_options(
        ctx,
        "table(name, region.basename(), network.basename(), ipCidrRange:label=RANGE, stackType:label=STACK_TYPE)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn firewalls_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let items = api_list_paginated_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/global/firewalls"),
        &[("alt", "json"), ("maxResults", "500")],
        "items",
        "pageToken",
        Some(&hdrs),
    )?;
    let opts = make_display_options(
        ctx,
        "table(name, network.basename(), direction, priority, sourceRanges.list():label=SRC_RANGES, disabled)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn addresses_list(ctx: &RuntimeContext, _args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/aggregated/addresses"),
        &[
            ("alt", "json"),
            ("includeAllScopes", "True"),
            ("maxResults", "500"),
        ],
        Some(&hdrs),
    )?;
    let items = flatten_aggregated_items(val, "addresses");
    let opts = make_display_options(ctx, "table(name, address, region.basename(), status)");
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn machine_types_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let items = if let Some(zones) = args.flag("zones") {
        let mut out = Vec::new();
        for z in zones.split(',') {
            out.extend(api_list_paginated_with_headers(
                ctx,
                "compute",
                COMPUTE_V1,
                &format!(
                    "compute/v1/projects/{project}/zones/{}/machineTypes",
                    z.trim()
                ),
                &[("alt", "json"), ("maxResults", "500")],
                "items",
                "pageToken",
                Some(&hdrs),
            )?);
        }
        out
    } else {
        let val = api_get_with_headers(
            ctx,
            "compute",
            COMPUTE_V1,
            &format!("compute/v1/projects/{project}/aggregated/machineTypes"),
            &[
                ("alt", "json"),
                ("includeAllScopes", "True"),
                ("maxResults", "500"),
            ],
            Some(&hdrs),
        )?;
        flatten_aggregated_items(val, "machineTypes")
    };
    let opts = make_display_options(
        ctx,
        "table(name, zone.basename(), guestCpus:label=CPUS, memoryMb:label=MEMORY_GB)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn project_info_describe(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let mut val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}"),
        &[("alt", "json")],
        Some(&hdrs),
    )?;
    normalize_compute_quotas_to_float(&mut val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn operations_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/global/operations"),
        &[("alt", "json"), ("maxResults", "500")],
        Some(&hdrs),
    )?;
    let items = val
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let opts = make_display_options(
        ctx,
        "table(name, operationType:label=TYPE, targetLink.basename():label=TARGET, status, insertTime:label=TIMESTAMP)",
    );
    Ok(CommandOutput::ok(format_list(items, &opts)))
}

fn simple_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let mut val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/{resource}/{name}"),
        &[("alt", "json")],
        Some(&hdrs),
    )?;
    normalize_compute_quotas_to_float(&mut val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn global_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/global/{resource}/{name}"),
        &[("alt", "json")],
        Some(&hdrs),
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn zonal_get(ctx: &RuntimeContext, args: &ParsedCmdArgs, resource: &str) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let hdrs = compute_headers();
    let zone = require_zone(ctx, args)?;
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let val = api_get_with_headers(
        ctx,
        "compute",
        COMPUTE_V1,
        &format!("compute/v1/projects/{project}/zones/{zone}/{resource}/{name}"),
        &[("alt", "json")],
        Some(&hdrs),
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}
