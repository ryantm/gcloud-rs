use crate::{
    CommandOutput, api_get, api_list_paginated, format_list_with_opts, make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;

const TASKS_V2: &str = "https://cloudtasks.googleapis.com/";
const MONITORING_V3: &str = "https://monitoring.googleapis.com/";
const DEPLOY_V1: &str = "https://clouddeploy.googleapis.com/";
const EVENTARC_V1: &str = "https://eventarc.googleapis.com/";
const REDIS_V1: &str = "https://redis.googleapis.com/";
const MEMCACHE_V1: &str = "https://memcache.googleapis.com/";
const FILE_V1: &str = "https://file.googleapis.com/";
const APPENGINE_V1: &str = "https://appengine.googleapis.com/";
const AIPLATFORM_V1: &str = "https://aiplatform.googleapis.com/";
const ASSET_V1: &str = "https://cloudasset.googleapis.com/";
const ORGPOLICY_V2: &str = "https://orgpolicy.googleapis.com/";
const PRIVATECA_V1: &str = "https://privateca.googleapis.com/";
const ENDPOINTS_V1: &str = "https://servicemanagement.googleapis.com/";
const APIGATEWAY_V1: &str = "https://apigateway.googleapis.com/";

pub fn dispatch_tasks(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v2", "v2beta3", "v2beta2");
    match sub {
        ["queues", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let loc = if let Some(l) = args.flag("location") {
                crate::validate_resource_id(l, "location")?;
                l.to_string()
            } else {
                // Upstream `tasks queues list` resolves location via `projects/{project}/locations?pageSize=100`
                let locs_resp = api_get(
                    ctx,
                    "cloudtasks",
                    TASKS_V2,
                    &format!("{api_ver}/projects/{project}/locations"),
                    &[("alt", "json"), ("pageSize", "100")],
                )?;
                let locs = locs_resp
                    .get("locations")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if locs.len() == 1
                    && let Some(id) = locs[0]
                        .get("locationId")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                {
                    id.to_string()
                } else {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "Please specify --location.".into(),
                    });
                }
            };
            let ps_str = ctx.flags.page_size.map(|n| n.to_string());
            let mut q = vec![("alt", "json")];
            if let Some(ref ps) = ps_str {
                q.push(("pageSize", ps.as_str()));
            }
            let items = api_list_paginated(
                ctx,
                "cloudtasks",
                TASKS_V2,
                &format!("{api_ver}/projects/{project}/locations/{loc}/queues"),
                &q,
                "queues",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=QUEUE_NAME, state, rateLimits.maxConcurrentDispatches:label=MAX_NUM_OF_TASKS, rateLimits.maxDispatchesPerSecond:label='MAX_RATE (/sec)', retryConfig.maxAttempts:label=MAX_ATTEMPTS)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["queues", "describe"] => {
            let q_raw = req_pos(ctx, args, "QUEUE")?;
            let (project, loc, q) =
                if q_raw.starts_with("projects/") || args.flag("location").is_some() {
                    crate::parse_regional_resource(
                        ctx,
                        args,
                        q_raw,
                        "queues",
                        "locations",
                        "--location",
                        None,
                    )?
                } else {
                    let project = ctx.require_project()?;
                    gcloud_http::validate_path_segment(&project, "project")?;
                    crate::validate_resource_id(q_raw, "QUEUE")?;
                    let locs_resp = api_get(
                        ctx,
                        "cloudtasks",
                        TASKS_V2,
                        &format!("{api_ver}/projects/{project}/locations"),
                        &[("alt", "json"), ("pageSize", "100")],
                    )?;
                    let locs = locs_resp
                        .get("locations")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if locs.len() == 1
                        && let Some(id) = locs[0]
                            .get("locationId")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                    {
                        (project, id.to_string(), q_raw.to_string())
                    } else {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Please specify --location.".into(),
                        });
                    }
                };
            let val = api_get(
                ctx,
                "cloudtasks",
                TASKS_V2,
                &format!("{api_ver}/projects/{project}/locations/{loc}/queues/{q}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_monitoring(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["policies", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "monitoring",
                MONITORING_V3,
                &format!("v3/projects/{project}/alertPolicies"),
                &[("alt", "json")],
                "alertPolicies",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["channels", "list"] => {
            if !ctx.command_dot_path.starts_with("gcloud.alpha.")
                && !ctx.command_dot_path.starts_with("gcloud.beta.")
            {
                return Err(GcloudError::InvalidChoice {
                    command: "gcloud.monitoring".into(),
                    choice: "channels".into(),
                    detail: "\nThis command is available in one or more alternate release tracks.  Try:\n  gcloud alpha monitoring channels\n  gcloud beta monitoring channels".into(),
                });
            }
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "monitoring",
                MONITORING_V3,
                &format!("v3/projects/{project}/notificationChannels"),
                &[("alt", "json")],
                "notificationChannels",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["dashboards", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "monitoring",
                MONITORING_V3,
                &format!("v1/projects/{project}/dashboards"),
                &[("alt", "json")],
                "dashboards",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["uptime", "list-configs"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let _ = args;
            let items = api_list_paginated(
                ctx,
                "monitoring",
                MONITORING_V3,
                &format!("v3/projects/{project}/uptimeCheckConfigs"),
                &[("alt", "json")],
                "uptimeCheckConfigs",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_deploy(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let require_deploy_region = || -> Result<String> {
        let r = args
            .flag("region")
            .map(|s| s.to_string())
            .or_else(|| ctx.config.get_property("deploy", "region", &ctx.flags))
            .ok_or_else(|| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "The required property [region] is not currently set. Specify `--region` or set `deploy/region`.".into(),
            })?;
        if r != "-" {
            crate::validate_resource_id(&r, "region")?;
        }
        Ok(r)
    };
    match sub {
        ["delivery-pipelines", "list"] => {
            let region = require_deploy_region()?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "clouddeploy",
                DEPLOY_V1,
                &format!("v1/projects/{project}/locations/{region}/deliveryPipelines"),
                &[("alt", "json")],
                "deliveryPipelines",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["targets", "list"] => {
            let region = require_deploy_region()?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "clouddeploy",
                DEPLOY_V1,
                &format!("v1/projects/{project}/locations/{region}/targets"),
                &[("alt", "json")],
                "targets",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_eventarc(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["triggers", "list"] => {
            let project = ctx.require_project()?;
            let loc = args
                .flag("location")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("eventarc", "location", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            gcloud_http::validate_path_segment(&project, "project")?;
            if loc != "-" {
                crate::validate_resource_id(&loc, "location")?;
            }
            let mut items = api_list_paginated(
                ctx,
                "eventarc",
                EVENTARC_V1,
                &format!("v1/projects/{project}/locations/{loc}/triggers"),
                &[("alt", "json")],
                "triggers",
                "pageToken",
            )?;
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let ev_type = item
                        .get("eventFilters")
                        .and_then(|v| v.as_array())
                        .and_then(|arr| {
                            arr.iter().find_map(|f| {
                                if f.get("attribute").and_then(|a| a.as_str()) == Some("type") {
                                    f.get("value").and_then(|v| v.as_str()).map(str::to_string)
                                } else {
                                    None
                                }
                            })
                        })
                        .unwrap_or_default();
                    let dest = if let Some(cr) = item.pointer("/destination/cloudRun") {
                        let svc = cr.get("service").and_then(|v| v.as_str()).unwrap_or("");
                        format!("Cloud Run service: {svc}")
                    } else if let Some(cf) = item
                        .pointer("/destination/cloudFunction")
                        .and_then(|v| v.as_str())
                    {
                        format!("Cloud Function: {}", cf.rsplit('/').next().unwrap_or(cf))
                    } else if let Some(wf) = item
                        .pointer("/destination/workflow")
                        .and_then(|v| v.as_str())
                    {
                        format!("Workflow: {}", wf.rsplit('/').next().unwrap_or(wf))
                    } else if let Some(gke) = item.pointer("/destination/gke") {
                        let svc = gke.get("service").and_then(|v| v.as_str()).unwrap_or("");
                        format!("GKE service: {svc}")
                    } else if let Some(uri) = item
                        .pointer("/destination/httpEndpoint/uri")
                        .and_then(|v| v.as_str())
                    {
                        format!("HTTP endpoint: {uri}")
                    } else {
                        String::new()
                    };
                    let active = if item
                        .get("conditions")
                        .and_then(|v| v.as_object())
                        .is_none_or(|m| m.is_empty())
                    {
                        "Yes"
                    } else {
                        "No"
                    };
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__type".into(), serde_json::json!(ev_type));
                        obj.insert("__destination".into(), serde_json::json!(dest));
                        obj.insert("__active".into(), serde_json::json!(active));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, __type:label=TYPE, __destination:label=DESTINATION, __active:label=ACTIVE, name.segment(3):label=LOCATION)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["channels", "list"] => {
            let project = ctx.require_project()?;
            let loc = args
                .flag("location")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("eventarc", "location", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            gcloud_http::validate_path_segment(&project, "project")?;
            if loc != "-" {
                crate::validate_resource_id(&loc, "location")?;
            }
            let items = api_list_paginated(
                ctx,
                "eventarc",
                EVENTARC_V1,
                &format!("v1/projects/{project}/locations/{loc}/channels"),
                &[("alt", "json")],
                "channels",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, provider:label=PROVIDER, state:label=STATE, pubsubTopic:label=PUBSUB_TOPIC)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_redis(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["instances", "list"] => {
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("redis", "region", &ctx.flags))
                .ok_or_else(|| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "The required property [region] is not currently set. Specify `--region` or set `redis/region`.".into(),
                })?;
            if region != "-" {
                crate::validate_resource_id(&region, "region")?;
            }
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "redis",
                REDIS_V1,
                &format!("v1/projects/{project}/locations/{region}/instances"),
                &[("alt", "json")],
                "instances",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=INSTANCE_NAME, redisVersion:label=VERSION, name.segment(3):label=REGION, tier, memorySizeGb:label=SIZE_GB, host, port, authorizedNetwork.basename():label=NETWORK, reservedIpRange:label=RESERVED_IP, state:label=STATUS, createTime.date():label=CREATE_TIME)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["instances", "describe"] => {
            let name_raw = req_pos(ctx, args, "INSTANCE")?;
            let (project, region, name) = crate::parse_regional_resource(
                ctx,
                args,
                name_raw,
                "instances",
                "locations",
                "--region",
                Some(("redis", "region")),
            )?;
            let val = api_get(
                ctx,
                "redis",
                REDIS_V1,
                &format!("v1/projects/{project}/locations/{region}/instances/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_memcache(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["instances", "list"] => {
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("memcache", "region", &ctx.flags))
                .ok_or_else(|| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "The required property [region] is not currently set. Specify `--region` or set `memcache/region`.".into(),
                })?;
            if region != "-" {
                crate::validate_resource_id(&region, "region")?;
            }
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let api_ver = if ctx.command_dot_path.starts_with("gcloud.alpha.")
                || ctx.command_dot_path.starts_with("gcloud.beta.")
            {
                "v1beta2"
            } else {
                "v1"
            };
            let items = api_list_paginated(
                ctx,
                "memcache",
                MEMCACHE_V1,
                &format!("{api_ver}/projects/{project}/locations/{region}/instances"),
                &[("alt", "json")],
                "instances",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=INSTANCE_NAME:sort=2, name.segment(3):label=REGION, authorizedNetwork.basename():label=NETWORK, nodeCount:label=NODE_COUNT, nodeConfig.cpuCount:label=NODE_CPU, nodeConfig.memorySizeMb:label=NODE_MB, memcacheVersion:label=MEMCACHED_VERSION, state:label=STATUS, createTime.date(), updateTime.date())",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_filestore(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v1", "v1beta1", "v1p1alpha1");
    match sub {
        ["instances", "list"] => {
            let project = ctx.require_project()?;
            let loc = args
                .flag("zone")
                .or_else(|| args.flag("location"))
                .or_else(|| args.flag("region"))
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("filestore", "zone", &ctx.flags))
                .or_else(|| ctx.config.get_property("filestore", "location", &ctx.flags))
                .or_else(|| ctx.config.get_property("filestore", "region", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            gcloud_http::validate_path_segment(&project, "project")?;
            if loc != "-" {
                crate::validate_resource_id(&loc, "location")?;
            }
            let items = api_list_paginated(
                ctx,
                "file",
                FILE_V1,
                &format!("{api_ver}/projects/{project}/locations/{loc}/instances"),
                &[("alt", "json"), ("pageSize", "100")],
                "instances",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=INSTANCE_NAME, name.segment(3):label=LOCATION, tier, fileShares[0].capacityGb:label=CAPACITY_GB, fileShares[0].name:label=FILE_SHARE_NAME, networks[0].ipAddresses[0]:label=IP_ADDRESS, state, createTime.date():label=CREATE_TIME)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["instances", "describe"] => {
            let name_raw = req_pos(ctx, args, "INSTANCE")?;
            let (project, loc, name) = if name_raw.starts_with("projects/") {
                crate::parse_regional_resource(
                    ctx,
                    args,
                    name_raw,
                    "instances",
                    "locations",
                    "--location",
                    None,
                )?
            } else {
                let loc = args
                    .flag("zone")
                    .or_else(|| args.flag("location"))
                    .or_else(|| args.flag("region"))
                    .map(|s| s.to_string())
                    .or_else(|| ctx.config.get_property("filestore", "zone", &ctx.flags))
                    .or_else(|| ctx.config.get_property("filestore", "location", &ctx.flags))
                    .or_else(|| ctx.config.get_property("filestore", "region", &ctx.flags))
                    .ok_or_else(|| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--location / --zone / --region".into(),
                        message: "Must be specified.".into(),
                    })?;
                crate::validate_resource_id(&loc, "location")?;
                crate::validate_resource_id(name_raw, "INSTANCE")?;
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                (project, loc, name_raw.to_string())
            };
            let val = api_get(
                ctx,
                "file",
                FILE_V1,
                &format!("{api_ver}/projects/{project}/locations/{loc}/instances/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_app(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v1", "v1beta", "v1alpha");
    match sub {
        ["describe"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "appengine",
                APPENGINE_V1,
                &format!("{api_ver}/apps/{project}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["services", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let raw_services = crate::api_list_paginated_all(
                ctx,
                "appengine",
                APPENGINE_V1,
                &format!("{api_ver}/apps/{project}/services"),
                &[("alt", "json"), ("pageSize", "100")],
                "services",
                "pageToken",
            )?;
            let mut projected: Vec<serde_json::Value> = Vec::with_capacity(raw_services.len());
            for svc in raw_services {
                if let Some(sid) = svc.get("id").and_then(|v| v.as_str()).map(str::to_string) {
                    let vers = crate::api_list_paginated_all(
                        ctx,
                        "appengine",
                        APPENGINE_V1,
                        &format!("{api_ver}/apps/{project}/services/{sid}/versions"),
                        &[("alt", "json"), ("pageSize", "100")],
                        "versions",
                        "pageToken",
                    )
                    .unwrap_or_default();
                    projected.push(serde_json::json!({
                        "id": sid,
                        "versions": vers,
                    }));
                }
            }
            projected.sort_by(|a, b| {
                a.get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .cmp(b.get("id").and_then(|v| v.as_str()).unwrap_or(""))
            });
            let opts = make_display_options(
                ctx,
                "table(id:label=SERVICE:sort=1, versions.len():label=NUM_VERSIONS)",
            );
            Ok(Some(format_list_with_opts(ctx, projected, &opts)))
        }
        ["versions", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let services_info: Vec<(String, serde_json::Value)> =
                if let Some(svc) = args.flag("service") {
                    crate::validate_resource_id(svc, "service")?;
                    let s_obj = api_get(
                        ctx,
                        "appengine",
                        APPENGINE_V1,
                        &format!("{api_ver}/apps/{project}/services/{svc}"),
                        &[("alt", "json")],
                    )
                    .unwrap_or_else(|_| serde_json::json!({"id": svc}));
                    vec![(svc.to_string(), s_obj)]
                } else {
                    let svcs = crate::api_list_paginated_all(
                        ctx,
                        "appengine",
                        APPENGINE_V1,
                        &format!("{api_ver}/apps/{project}/services"),
                        &[("alt", "json"), ("pageSize", "100")],
                        "services",
                        "pageToken",
                    )?;
                    svcs.into_iter()
                        .filter_map(|s| {
                            let id = s.get("id").and_then(|v| v.as_str())?.to_string();
                            Some((id, s))
                        })
                        .collect()
                };
            let hide_no_traffic = args.bool_flag("hide-no-traffic");
            let mut items = Vec::new();
            for (sid, svc_obj) in services_info {
                let allocs = svc_obj
                    .pointer("/split/allocations")
                    .and_then(|v| v.as_object());
                let vers = if hide_no_traffic {
                    crate::api_list_paginated_all(
                        ctx,
                        "appengine",
                        APPENGINE_V1,
                        &format!("{api_ver}/apps/{project}/services/{sid}/versions"),
                        &[("alt", "json"), ("pageSize", "100")],
                        "versions",
                        "pageToken",
                    )?
                } else {
                    api_list_paginated(
                        ctx,
                        "appengine",
                        APPENGINE_V1,
                        &format!("{api_ver}/apps/{project}/services/{sid}/versions"),
                        &[("alt", "json"), ("pageSize", "100")],
                        "versions",
                        "pageToken",
                    )?
                };
                for v in vers {
                    let vid = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
                    let split = allocs
                        .and_then(|m| m.get(vid))
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0);
                    if hide_no_traffic && split == 0.0 {
                        continue;
                    }
                    let deployed = v
                        .get("createTime")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let deployed_local = deployed
                        .as_str()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| {
                            dt.with_timezone(&chrono::Local)
                                .format("%Y-%m-%dT%H:%M:%S%:z")
                                .to_string()
                        })
                        .unwrap_or_else(|| "-".to_string());
                    let mut entry = serde_json::json!({
                        "service": sid,
                        "id": vid,
                        "traffic_split": split,
                        "last_deployed_time": deployed,
                        "version": v,
                    });
                    if crate::uses_default_table_format(ctx)
                        && let Some(obj) = entry.as_object_mut()
                    {
                        obj.insert(
                            "__traffic_split".into(),
                            serde_json::json!(format!("{split:.2}")),
                        );
                        obj.insert("__last_deployed".into(), serde_json::json!(deployed_local));
                    }
                    items.push(entry);
                }
            }
            let opts = make_display_options(
                ctx,
                "table(service, version.id:label=VERSION.ID, __traffic_split:label=TRAFFIC_SPLIT, __last_deployed:label=LAST_DEPLOYED, version.servingStatus:label=SERVING_STATUS)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_ai(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    if !matches!(
        sub,
        ["models", "list"] | ["endpoints", "list"] | ["datasets", "list"] | ["custom-jobs", "list"]
    ) {
        return Ok(None);
    }
    let region = args
        .flag("region")
        .map(|s| s.to_string())
        .or_else(|| ctx.config.get_property("ai", "region", &ctx.flags))
        .ok_or_else(|| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "The required property [region] is not currently set. Specify `--region` or set `ai/region`.".into(),
        })?;
    let regional_base = if region == "global" {
        AIPLATFORM_V1.to_string()
    } else {
        crate::validate_region_label(&ctx.command_dot_path, "--region", &region)?;
        format!("https://{region}-aiplatform.googleapis.com/")
    };
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let resolved_endpoint = ctx.try_resolve_api_base_url("aiplatform", &regional_base)?;
    let endpoint_stderr = if ctx.user_output_enabled() {
        format!("Using endpoint [{resolved_endpoint}]\n")
    } else {
        String::new()
    };
    let ai_ver = crate::api_version_for_track(ctx, "v1", "v1beta1", "v1beta1");
    match sub {
        ["models", "list"] => {
            let items = api_list_paginated(
                ctx,
                "aiplatform",
                &regional_base,
                &format!("{ai_ver}/projects/{project}/locations/{region}/models"),
                &[("alt", "json"), ("pageSize", "100")],
                "models",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name.basename():label=MODEL_ID, displayName)");
            let mut out = format_list_with_opts(ctx, items, &opts);
            out.stderr = format!("{endpoint_stderr}{}", out.stderr);
            Ok(Some(out))
        }
        ["endpoints", "list"] => {
            let items = api_list_paginated(
                ctx,
                "aiplatform",
                &regional_base,
                &format!("{ai_ver}/projects/{project}/locations/{region}/endpoints"),
                &[("alt", "json"), ("pageSize", "100")],
                "endpoints",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name.basename():label=ENDPOINT_ID, displayName)");
            let mut out = format_list_with_opts(ctx, items, &opts);
            out.stderr = format!("{endpoint_stderr}{}", out.stderr);
            Ok(Some(out))
        }
        ["datasets", "list"] => {
            let items = api_list_paginated(
                ctx,
                "aiplatform",
                &regional_base,
                &format!("{ai_ver}/projects/{project}/locations/{region}/datasets"),
                &[("alt", "json"), ("pageSize", "100")],
                "datasets",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name.basename():label=DATASET_ID, displayName)");
            let mut out = format_list_with_opts(ctx, items, &opts);
            out.stderr = format!("{endpoint_stderr}{}", out.stderr);
            Ok(Some(out))
        }
        ["custom-jobs", "list"] => {
            let items = api_list_paginated(
                ctx,
                "aiplatform",
                &regional_base,
                &format!("{ai_ver}/projects/{project}/locations/{region}/customJobs"),
                &[("alt", "json"), ("pageSize", "100")],
                "customJobs",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=JOB_ID, displayName, state)",
            );
            let mut out = format_list_with_opts(ctx, items, &opts);
            out.stderr = format!("{endpoint_stderr}{}", out.stderr);
            Ok(Some(out))
        }
        _ => {
            let _ = AIPLATFORM_V1;
            Ok(None)
        }
    }
}

pub fn dispatch_security_and_apis(
    ctx: &RuntimeContext,
    group: &str,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match (group, sub) {
        ("asset", ["search-all-resources"]) => {
            let scope = if let Some(s) = args.flag("scope") {
                let parts: Vec<&str> = s.split('/').collect();
                if parts.len() != 2 || !matches!(parts[0], "projects" | "folders" | "organizations")
                {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--scope".into(),
                        message: format!(
                            "Invalid scope [{s}]: expected projects/<id>, folders/<id>, or organizations/<id>."
                        ),
                    });
                }
                if parts[0] == "projects" {
                    gcloud_http::validate_path_segment(parts[1], "scope")?;
                } else {
                    crate::validate_resource_id(parts[1], "scope")?;
                }
                s.to_string()
            } else {
                let p = ctx.require_project()?;
                gcloud_http::validate_path_segment(&p, "project")?;
                format!("projects/{p}")
            };
            let mut q = vec![("alt", "json")];
            if let Some(query) = args.flag("query") {
                q.push(("query", query));
            }
            if let Some(order_by) = args.flag("order-by") {
                q.push(("orderBy", order_by));
            }
            if let Some(read_mask) = args.flag("read-mask") {
                q.push(("readMask", read_mask));
            }
            let asset_types = args.flag_values("asset-types");
            let mut at_entries: Vec<&str> = Vec::new();
            for raw in &asset_types {
                for t in raw.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    at_entries.push(t);
                }
            }
            for t in &at_entries {
                q.push(("assetTypes", t));
            }
            let items = api_list_paginated(
                ctx,
                "cloudasset",
                ASSET_V1,
                &format!("v1/{scope}:searchAllResources"),
                &q,
                "results",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ("org-policies", ["list"]) => {
            let p_flag = args.flag("project").or(ctx.flags.project.as_deref());
            let o_flag = args.flag("organization");
            let f_flag = args.flag("folder");
            let scope_count = usize::from(p_flag.is_some())
                + usize::from(o_flag.is_some())
                + usize::from(f_flag.is_some());
            let parent = if scope_count != 1 {
                return Err(GcloudError::UsageError(
                    "\
ERROR: (gcloud.org-policies.list) Exactly one of (--folder | --organization | --project) must be specified.
Usage: gcloud org-policies list (--folder=FOLDER_ID | --organization=ORGANIZATION_ID | --project=PROJECT_ID) [optional flags]
  optional flags may be  --filter | --folder | --help | --limit |
                         --organization | --page-size | --project |
                         --show-unset | --sort-by | --uri

For detailed information on this command and its flags, run:
  gcloud org-policies list --help"
                        .to_string(),
                ));
            } else if let Some(p) = p_flag {
                let id = p.strip_prefix("projects/").unwrap_or(p);
                gcloud_http::validate_path_segment(id, "project")?;
                format!("projects/{id}")
            } else if let Some(o) = o_flag {
                let id = o.strip_prefix("organizations/").unwrap_or(o);
                crate::validate_resource_id(id, "organization")?;
                format!("organizations/{id}")
            } else if let Some(f) = f_flag {
                let id = f.strip_prefix("folders/").unwrap_or(f);
                crate::validate_resource_id(id, "folder")?;
                format!("folders/{id}")
            } else {
                unreachable!()
            };
            let show_unset = args.bool_flag("show-unset");
            let raw_items = if show_unset {
                crate::api_list_paginated_all(
                    ctx,
                    "orgpolicy",
                    ORGPOLICY_V2,
                    &format!("v2/{parent}/policies"),
                    &[("alt", "json")],
                    "policies",
                    "pageToken",
                )?
            } else {
                api_list_paginated(
                    ctx,
                    "orgpolicy",
                    ORGPOLICY_V2,
                    &format!("v2/{parent}/policies"),
                    &[("alt", "json")],
                    "policies",
                    "pageToken",
                )?
            };
            let mut items: Vec<serde_json::Value> = raw_items
                .into_iter()
                .map(|p| {
                    let cname = p
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .rsplit('/')
                        .next()
                        .unwrap_or("");
                    // Upstream `surface/org_policies/list.py:115`: strictly top-level `policy.etag`.
                    let etag = p.get("etag").cloned();
                    // Upstream `surface/org_policies/list.py`: distinguish live `spec` vs `dryRunSpec`.
                    let has_spec_policy = |spec_key: &str| -> (bool, bool) {
                        let mut has_bool = false;
                        let mut has_list = false;
                        if let Some(rules_arr) = p
                            .get(spec_key)
                            .and_then(|s| s.get("rules"))
                            .and_then(|r| r.as_array())
                        {
                            for rule in rules_arr {
                                if rule.get("enforce").is_some_and(|v| !v.is_null()) {
                                    has_bool = true;
                                }
                                if rule.get("values").is_some_and(|v| !v.is_null())
                                    || rule.get("allowAll").is_some_and(|v| !v.is_null())
                                    || rule.get("denyAll").is_some_and(|v| !v.is_null())
                                {
                                    has_list = true;
                                }
                            }
                        }
                        (has_bool, has_list)
                    };
                    let (live_bool, live_list) = has_spec_policy("spec");
                    let (dry_bool, dry_list) = has_spec_policy("dryRunSpec");
                    let status_str = |live: bool, dry: bool| -> &'static str {
                        match (live, dry) {
                            (true, true) => "LIVE_AND_DRY_RUN_SET",
                            (true, false) => "SET",
                            (false, true) => "DRY_RUN_SET",
                            (false, false) => "-",
                        }
                    };
                    let bool_policy = status_str(live_bool, dry_bool);
                    let list_policy = status_str(live_list, dry_list);
                    let mut obj = serde_json::Map::new();
                    obj.insert("booleanPolicy".into(), serde_json::json!(bool_policy));
                    obj.insert("constraint".into(), serde_json::json!(cname));
                    obj.insert("etag".into(), etag.unwrap_or(serde_json::Value::Null));
                    obj.insert("listPolicy".into(), serde_json::json!(list_policy));
                    serde_json::Value::Object(obj)
                })
                .collect();
            if show_unset {
                let existing: std::collections::HashSet<String> = items
                    .iter()
                    .filter_map(|it| it.get("constraint").and_then(|v| v.as_str()))
                    .map(str::to_string)
                    .collect();
                let constraints = crate::api_list_paginated_all(
                    ctx,
                    "orgpolicy",
                    ORGPOLICY_V2,
                    &format!("v2/{parent}/constraints"),
                    &[("alt", "json")],
                    "constraints",
                    "pageToken",
                )?;
                for c in constraints {
                    let cname = c
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .rsplit('/')
                        .next()
                        .unwrap_or("");
                    if !cname.is_empty() && !existing.contains(cname) {
                        items.push(serde_json::json!({
                            "booleanPolicy": "-",
                            "constraint": cname,
                            "listPolicy": "-"
                        }));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(constraint:label=CONSTRAINT, listPolicy:label=LIST_POLICY, booleanPolicy:label=BOOLEAN_POLICY, etag:label=ETAG)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ("privateca", ["pools", "list"]) => {
            let project = ctx.require_project()?;
            let loc = args.flag("location").unwrap_or("-");
            gcloud_http::validate_path_segment(&project, "project")?;
            if loc != "-" {
                crate::validate_resource_id(loc, "location")?;
            }
            let items = api_list_paginated(
                ctx,
                "privateca",
                PRIVATECA_V1,
                &format!("v1/projects/{project}/locations/{loc}/caPools"),
                &[("alt", "json"), ("pageSize", "100")],
                "caPools",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, name.segment(3):label=LOCATION, tier)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ("endpoints", ["services", "list"]) => {
            let project = ctx.require_project()?;
            let items = api_list_paginated(
                ctx,
                "servicemanagement",
                ENDPOINTS_V1,
                "v1/services",
                &[
                    ("alt", "json"),
                    ("pageSize", "2000"),
                    ("producerProjectId", project.as_str()),
                ],
                "services",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(serviceName:label=NAME, serviceConfig.title:label=TITLE)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ("api-gateway", ["apis", "list"]) => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "apigateway",
                APIGATEWAY_V1,
                &format!("v1/projects/{project}/locations/global/apis"),
                &[("alt", "json")],
                "apis",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=API_ID, displayName, managedService, state, createTime.date():label=CREATE_TIME)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

fn req_pos<'a>(ctx: &RuntimeContext, args: &'a ParsedCmdArgs, label: &str) -> Result<&'a str> {
    args.positionals
        .first()
        .map(|s| s.as_str())
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: label.into(),
            message: "Must be specified.".into(),
        })
}
