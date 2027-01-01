use crate::{
    CommandOutput, api_get, api_list_paginated, api_mutate, format_list_with_opts,
    make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::json;

const SPANNER_V1: &str = "https://spanner.googleapis.com/";
const BIGTABLE_V2: &str = "https://bigtableadmin.googleapis.com/";
const FIRESTORE_V1: &str = "https://firestore.googleapis.com/";
const DATASTORE_V1: &str = "https://datastore.googleapis.com/";
const ALLOYDB_V1: &str = "https://alloydb.googleapis.com/";
const DATAPROC_V1: &str = "https://dataproc.googleapis.com/";
const DATAFLOW_V1B3: &str = "https://dataflow.googleapis.com/";
const COMPOSER_V1: &str = "https://composer.googleapis.com/";

pub fn dispatch_spanner(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["instances", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let deadline = (chrono::Utc::now() + chrono::Duration::seconds(30))
                .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                .to_string();
            let items = api_list_paginated(
                ctx,
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances"),
                &[
                    ("alt", "json"),
                    ("instanceDeadline", deadline.as_str()),
                    ("pageSize", "100"),
                ],
                "instances",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename(), displayName, config.basename(), nodeCount, processingUnits, state, instanceType)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["instances", "create"] => {
            crate::reject_mutex_flags(
                ctx,
                &[
                    (
                        "--processing-units",
                        args.flag("processing-units").is_some(),
                    ),
                    ("--nodes", args.flag("nodes").is_some()),
                ],
            )?;
            let edition = if let Some(raw_ed) = args.flag("edition") {
                if !matches!(
                    raw_ed,
                    "STANDARD" | "ENTERPRISE" | "ENTERPRISE_PLUS" | "EDITION_UNSPECIFIED"
                ) {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--edition".into(),
                        message: format!(
                            "Invalid choice: '{raw_ed}'. Expected one of: STANDARD, ENTERPRISE, ENTERPRISE_PLUS, EDITION_UNSPECIFIED."
                        ),
                    });
                }
                Some(raw_ed.to_string())
            } else {
                None
            };
            let inst = req_pos(ctx, args, "INSTANCE")?;
            let config_raw = req_flag(ctx, args, "config")?;
            let desc = req_flag(ctx, args, "description")?;
            let parsed_pu = if let Some(raw_pu) = args.flag("processing-units") {
                Some(
                    raw_pu
                        .parse::<i64>()
                        .map_err(|_| GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "--processing-units".into(),
                            message: format!("Invalid integer value: '{raw_pu}'."),
                        })?,
                )
            } else {
                None
            };
            let parsed_nodes = if let Some(raw_n) = args.flag("nodes") {
                Some(
                    raw_n
                        .parse::<i64>()
                        .map_err(|_| GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "--nodes".into(),
                            message: format!("Invalid integer value: '{raw_n}'."),
                        })?,
                )
            } else {
                None
            };
            let project = ctx.require_project()?;
            let full_cfg = if config_raw.starts_with("projects/") {
                config_raw.to_string()
            } else {
                format!("projects/{project}/instanceConfigs/{config_raw}")
            };
            let mut instance_obj = serde_json::Map::new();
            instance_obj.insert("config".into(), json!(full_cfg));
            instance_obj.insert("displayName".into(), json!(desc));
            if let Some(ed) = edition {
                instance_obj.insert("edition".into(), json!(ed));
            }
            if let Some(pu) = parsed_pu {
                instance_obj.insert("processingUnits".into(), json!(pu));
            } else if let Some(n) = parsed_nodes {
                instance_obj.insert("nodeCount".into(), json!(n));
            }
            gcloud_http::validate_path_segment(&project, "project")?;
            let mut val = api_mutate(
                ctx,
                "POST",
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances"),
                &[("alt", "json")],
                Some(&json!({
                    "instanceId": inst,
                    "instance": serde_json::Value::Object(instance_obj),
                })),
            )?;
            if !args.bool_flag("async") {
                val = poll_spanner_lro(ctx, val)?;
            }
            let stderr = if ctx.user_output_enabled() && !args.bool_flag("async") {
                "Creating instance...done.\n".to_string()
            } else {
                String::new()
            };
            let stdout = if ctx.flags.format.is_some() {
                let opts = make_display_options(ctx, "yaml");
                format_single(&val, &opts)
            } else {
                String::new()
            };
            Ok(Some(CommandOutput::with_stderr(stdout, stderr)))
        }
        ["instances", "delete"] => {
            let inst = req_pos(ctx, args, "INSTANCE")?;
            crate::validate_resource_id(inst, "INSTANCE")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let msg = format!("Delete instance [{inst}]. Are you sure?");
            if !crate::prompt_continue_bool(ctx, Some(&msg), "Do you want to continue", true, true)?
            {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Aborted by user.".into(),
                });
            }
            let _ = api_mutate(
                ctx,
                "DELETE",
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances/{inst}"),
                &[("alt", "json")],
                None,
            )?;
            Ok(Some(CommandOutput::ok(String::new())))
        }
        ["instances", "describe"] => {
            let inst = req_pos(ctx, args, "INSTANCE")?;
            crate::validate_resource_id(inst, "INSTANCE")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances/{inst}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["databases", "list"] => {
            let inst = resolve_spanner_instance(ctx, args)?;
            crate::validate_resource_id(&inst, "--instance")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances/{inst}/databases"),
                &[("alt", "json"), ("pageSize", "100")],
                "databases",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename(), state, versionRetentionPeriod, earliestVersionTime, kmsKeyName, enableDropProtection)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["databases", "create"] => {
            let validated_dialect = if let Some(raw_d) = args.flag("database-dialect") {
                if !matches!(raw_d, "GOOGLE_STANDARD_SQL" | "POSTGRESQL") {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--database-dialect".into(),
                        message: format!(
                            "Invalid choice: '{raw_d}'. Expected one of: GOOGLE_STANDARD_SQL, POSTGRESQL."
                        ),
                    });
                }
                Some(raw_d.to_string())
            } else {
                None
            };
            let db = req_pos(ctx, args, "DATABASE")?;
            let inst = resolve_spanner_instance(ctx, args)?;
            crate::validate_resource_id(&inst, "--instance")?;
            crate::validate_resource_id(db, "DATABASE")?;
            if db.contains(['`', '"', '\'', ';']) {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "DATABASE".into(),
                    message: format!("Invalid Spanner database name [{db}]."),
                });
            }
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let mut body = serde_json::Map::new();
            let is_postgres = validated_dialect.as_deref() == Some("POSTGRESQL");
            let create_stmt = if is_postgres {
                format!("CREATE DATABASE \"{db}\"")
            } else {
                format!("CREATE DATABASE `{db}`")
            };
            body.insert("createStatement".into(), json!(create_stmt));
            let mut ddls = Vec::new();
            if let Some(ddl_file) = args.flag("ddl-file") {
                let raw =
                    std::fs::read_to_string(ddl_file).map_err(|e| GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!("Unable to read file [{ddl_file}]: {e}"),
                    })?;
                for stmt in split_sql_ddl_statements(&raw, is_postgres) {
                    ddls.push(stmt);
                }
            } else {
                for raw_ddl in args.flag_values("ddl") {
                    for stmt in split_sql_ddl_statements(&raw_ddl, is_postgres) {
                        ddls.push(stmt);
                    }
                }
            }
            if !ddls.is_empty() {
                body.insert("extraStatements".into(), json!(ddls));
            }
            if let Some(dialect) = validated_dialect {
                body.insert("databaseDialect".into(), json!(dialect));
            }
            let mut val = api_mutate(
                ctx,
                "POST",
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances/{inst}/databases"),
                &[("alt", "json")],
                Some(&serde_json::Value::Object(body)),
            )?;
            if !args.bool_flag("async") {
                val = poll_spanner_lro(ctx, val)?;
            }
            let stderr = if ctx.user_output_enabled() && !args.bool_flag("async") {
                "Creating database...done.\n".to_string()
            } else {
                String::new()
            };
            let stdout = if ctx.flags.format.is_some() {
                let opts = make_display_options(ctx, "yaml");
                format_single(&val, &opts)
            } else {
                String::new()
            };
            Ok(Some(CommandOutput::with_stderr(stdout, stderr)))
        }
        ["databases", "delete"] => {
            let db = req_pos(ctx, args, "DATABASE")?;
            let inst = resolve_spanner_instance(ctx, args)?;
            crate::validate_resource_id(&inst, "--instance")?;
            crate::validate_resource_id(db, "DATABASE")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let msg = format!("Delete database [{db}]. Are you sure?");
            if !crate::prompt_continue_bool(ctx, Some(&msg), "Do you want to continue", true, true)?
            {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Aborted by user.".into(),
                });
            }
            // Upstream `surface/spanner/databases/delete.py:69-76`: check database existence via
            // GET before DELETE because Spanner's DELETE endpoint returns HTTP 200 on missing DBs.
            let db_path = format!("v1/projects/{project}/instances/{inst}/databases/{db}");
            let _ = api_get(ctx, "spanner", SPANNER_V1, &db_path, &[("alt", "json")])?;
            let _ = api_mutate(
                ctx,
                "DELETE",
                "spanner",
                SPANNER_V1,
                &db_path,
                &[("alt", "json")],
                None,
            )?;
            Ok(Some(CommandOutput::ok(String::new())))
        }
        ["databases", "describe"] => {
            let db = req_pos(ctx, args, "DATABASE")?;
            let inst = resolve_spanner_instance(ctx, args)?;
            crate::validate_resource_id(&inst, "--instance")?;
            crate::validate_resource_id(db, "DATABASE")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instances/{inst}/databases/{db}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["instance-configs", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "spanner",
                SPANNER_V1,
                &format!("v1/projects/{project}/instanceConfigs"),
                &[("alt", "json")],
                "instanceConfigs",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename(), displayName, freeInstanceAvailability:label=FREE_INSTANCE_AVAILABILITY)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_bigtable(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["instances", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "bigtableadmin",
                BIGTABLE_V2,
                &format!("v2/projects/{project}/instances"),
                &[("alt", "json")],
                "instances",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name.basename():sort=1, displayName, state)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["instances", "describe"] => {
            let inst = req_pos(ctx, args, "INSTANCE")?;
            crate::validate_resource_id(inst, "INSTANCE")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "bigtableadmin",
                BIGTABLE_V2,
                &format!("v2/projects/{project}/instances/{inst}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["clusters", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let inst_raw = args
                .flag("instances")
                .or_else(|| args.flag("instance"))
                .unwrap_or("-");
            let mut items = Vec::new();
            for inst in inst_raw
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                if inst != "-" {
                    crate::validate_resource_id(inst, "instance")?;
                }
                items.extend(api_list_paginated(
                    ctx,
                    "bigtableadmin",
                    BIGTABLE_V2,
                    &format!("v2/projects/{project}/instances/{inst}/clusters"),
                    &[("alt", "json")],
                    "clusters",
                    "pageToken",
                )?);
            }
            let opts = make_display_options(
                ctx,
                "table(name.segment(3):label=INSTANCE, name.basename():label=NAME, location.basename():label=ZONE, serveNodes:label=NODES, defaultStorageType:label=STORAGE, state)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_firestore(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["databases", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "firestore",
                FIRESTORE_V1,
                &format!("v1/projects/{project}/databases"),
                &[("alt", "json")],
            )?;
            let items = val
                .get("databases")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["databases", "describe"] => {
            let db_raw = args
                .flag("database")
                .or_else(|| args.positionals.first().map(|s| s.as_str()))
                .unwrap_or("(default)");
            let path = if db_raw.starts_with("projects/") {
                let parts: Vec<&str> = db_raw.split('/').collect();
                if parts.len() != 4 || parts[0] != "projects" || parts[2] != "databases" {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "DATABASE".into(),
                        message: format!(
                            "Invalid Firestore database resource [{db_raw}]: expected projects/<project>/databases/<database>."
                        ),
                    });
                }
                gcloud_http::validate_path_segment(parts[1], "project")?;
                crate::validate_resource_id(parts[3], "database")?;
                format!("v1/projects/{}/databases/{}", parts[1], parts[3])
            } else {
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                crate::validate_resource_id(db_raw, "database")?;
                format!("v1/projects/{project}/databases/{db_raw}")
            };
            let val = api_get(ctx, "firestore", FIRESTORE_V1, &path, &[("alt", "json")])?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["operations", "list"] => {
            let project = ctx.require_project()?;
            let db = args.flag("database").unwrap_or("(default)");
            gcloud_http::validate_path_segment(&project, "project")?;
            crate::validate_resource_id(db, "database")?;
            let items = api_list_paginated(
                ctx,
                "firestore",
                FIRESTORE_V1,
                &format!("v1/projects/{project}/databases/{db}/operations"),
                &[("alt", "json")],
                "operations",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_datastore(
    ctx: &RuntimeContext,
    sub: &[&str],
    _args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["indexes", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "datastore",
                DATASTORE_V1,
                &format!("v1/projects/{project}/indexes"),
                &[("alt", "json")],
                "indexes",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["operations", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "datastore",
                DATASTORE_V1,
                &format!("v1/projects/{project}/operations"),
                &[("alt", "json")],
                "operations",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_alloydb(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v1", "v1beta", "v1alpha");
    match sub {
        ["clusters", "list"] => {
            let project = ctx.require_project()?;
            let region = args.flag("region").unwrap_or("-");
            gcloud_http::validate_path_segment(&project, "project")?;
            if region != "-" {
                crate::validate_resource_id(region, "region")?;
            }
            let items = api_list_paginated(
                ctx,
                "alloydb",
                ALLOYDB_V1,
                &format!("{api_ver}/projects/{project}/locations/{region}/clusters"),
                &[("alt", "json")],
                "clusters",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name, state, clusterType:label=CLUSTER_TYPE)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["clusters", "describe"] => {
            let cluster_raw = req_pos(ctx, args, "CLUSTER")?;
            let (project, region, cluster) = crate::parse_regional_resource(
                ctx,
                args,
                cluster_raw,
                "clusters",
                "locations",
                "--region",
                None,
            )?;
            let val = api_get(
                ctx,
                "alloydb",
                ALLOYDB_V1,
                &format!("{api_ver}/projects/{project}/locations/{region}/clusters/{cluster}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["instances", "list"] => {
            let project = ctx.require_project()?;
            let region = args.flag("region").unwrap_or("-");
            let cluster = args.flag("cluster").unwrap_or("-");
            gcloud_http::validate_path_segment(&project, "project")?;
            if region != "-" {
                crate::validate_resource_id(region, "region")?;
            }
            if cluster != "-" {
                crate::validate_resource_id(cluster, "cluster")?;
            }
            let items = api_list_paginated(
                ctx,
                "alloydb",
                ALLOYDB_V1,
                &format!(
                    "{api_ver}/projects/{project}/locations/{region}/clusters/{cluster}/instances"
                ),
                &[("alt", "json")],
                "instances",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "table(name, instanceType, state)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_dataproc(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let require_dataproc_region = || -> Result<String> {
        let r = args
            .flag("region")
            .map(|s| s.to_string())
            .or_else(|| ctx.config.get_property("dataproc", "region", &ctx.flags))
            .ok_or_else(|| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "The required property [region] is not currently set. Specify `--region` or set `dataproc/region`.".into(),
            })?;
        crate::validate_resource_id(&r, "region")?;
        Ok(r)
    };
    match sub {
        ["clusters", "list"] => {
            let region = require_dataproc_region()?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let page_size = ctx.flags.page_size.unwrap_or(100).to_string();
            let items = api_list_paginated(
                ctx,
                "dataproc",
                DATAPROC_V1,
                &format!("v1/projects/{project}/regions/{region}/clusters"),
                &[("alt", "json"), ("pageSize", page_size.as_str())],
                "clusters",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(clusterName:label=NAME, config.gceClusterConfig.yesno(yes=GCE, no=GKE):label=PLATFORM, config.workerConfig.numInstances:label=PRIMARY_WORKER_COUNT, config.secondaryWorkerConfig.numInstances:label=SECONDARY_WORKER_COUNT, status.state:label=STATUS, config.firstof(gkeClusterConfig.namespacedGkeDeploymentTarget.targetGkeCluster, gceClusterConfig.zoneUri).basename():label=ZONE, config.lifecycleConfig.autoDeleteTime.yesno(yes=enabled, no=''):label=SCHEDULED_DELETE, config.lifecycleConfig.autoStopTime.yesno(yes=enabled, no=''):label=SCHEDULED_STOP)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["clusters", "describe"] => {
            let cluster_raw = req_pos(ctx, args, "CLUSTER")?;
            let (project, region, cluster) = if cluster_raw.starts_with("projects/") {
                crate::parse_regional_resource(
                    ctx,
                    args,
                    cluster_raw,
                    "clusters",
                    "regions",
                    "--region",
                    Some(("dataproc", "region")),
                )?
            } else {
                let region = require_dataproc_region()?;
                crate::validate_resource_id(cluster_raw, "CLUSTER")?;
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                (project, region, cluster_raw.to_string())
            };
            let val = api_get(
                ctx,
                "dataproc",
                DATAPROC_V1,
                &format!("v1/projects/{project}/regions/{region}/clusters/{cluster}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["jobs", "list"] => {
            let region = require_dataproc_region()?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let page_size = ctx.flags.page_size.unwrap_or(100).to_string();
            let mut q = vec![("alt", "json"), ("pageSize", page_size.as_str())];
            if let Some(cluster) = args.flag("cluster") {
                q.push(("clusterName", cluster));
            }
            if let Some(sf) = args.flag("state-filter") {
                let matcher = match sf.to_ascii_lowercase().as_str() {
                    "active" => "ACTIVE",
                    "inactive" => "NON_ACTIVE",
                    _ => {
                        return Err(GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "--state-filter".into(),
                            message: format!(
                                "Invalid choice: '{sf}'. Expected one of: active, inactive."
                            ),
                        });
                    }
                };
                q.push(("jobStateMatcher", matcher));
            }
            let mut items = api_list_paginated(
                ctx,
                "dataproc",
                DATAPROC_V1,
                &format!("v1/projects/{project}/regions/{region}/jobs"),
                &q,
                "jobs",
                "pageToken",
            )?;
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let jtype = [
                        ("hadoopJob", "hadoop"),
                        ("sparkJob", "spark"),
                        ("pysparkJob", "pyspark"),
                        ("hiveJob", "hive"),
                        ("pigJob", "pig"),
                        ("sparkRJob", "spark-r"),
                        ("sparkSqlJob", "spark-sql"),
                        ("prestoJob", "presto"),
                        ("trinoJob", "trino"),
                    ]
                    .iter()
                    .find_map(|&(k, lbl)| item.get(k).map(|_| lbl))
                    .unwrap_or("-");
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__job_type".into(), serde_json::json!(jtype));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(reference.jobId:label=JOB_ID, __job_type:label=TYPE, status.state:label=STATUS)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_dataflow(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["jobs", "list"] => {
            let status_filter = match args.flag("status").unwrap_or("all") {
                "active" => "ACTIVE",
                "terminated" => "TERMINATED",
                "all" => "ALL",
                other => {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--status".into(),
                        message: format!(
                            "Invalid choice: '{other}'. Expected one of: all, active, terminated."
                        ),
                    });
                }
            };
            if let Some(region) = args.flag("region") {
                crate::validate_resource_id(region, "region")?;
            }
            let created_after = if let Some(raw) = args.flag("created-after") {
                Some(crate::parse_gcloud_datetime(ctx, "--created-after", raw)?)
            } else {
                None
            };
            let created_before = if let Some(raw) = args.flag("created-before") {
                Some(crate::parse_gcloud_datetime(ctx, "--created-before", raw)?)
            } else {
                None
            };
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let mut warn_stderr = String::new();
            let path = if let Some(region) = args.flag("region") {
                format!("v1b3/projects/{project}/locations/{region}/jobs")
            } else {
                if ctx.user_output_enabled() {
                    warn_stderr.push_str(
                        "`--region` not set; getting jobs from all available regions. Some jobs may be missing in the event of an outage. https://cloud.google.com/dataflow/docs/concepts/regional-endpoints\n",
                    );
                }
                format!("v1b3/projects/{project}/jobs:aggregated")
            };
            let page_size = ctx.flags.page_size.unwrap_or(20).to_string();
            let mut items = if created_after.is_some() || created_before.is_some() {
                crate::api_list_paginated_all(
                    ctx,
                    "dataflow",
                    DATAFLOW_V1B3,
                    &path,
                    &[
                        ("alt", "json"),
                        ("filter", status_filter),
                        ("pageSize", page_size.as_str()),
                    ],
                    "jobs",
                    "pageToken",
                )?
            } else {
                api_list_paginated(
                    ctx,
                    "dataflow",
                    DATAFLOW_V1B3,
                    &path,
                    &[
                        ("alt", "json"),
                        ("filter", status_filter),
                        ("pageSize", page_size.as_str()),
                    ],
                    "jobs",
                    "pageToken",
                )?
            };
            if created_after.is_some() || created_before.is_some() {
                items.retain(|item| {
                    let Some(ts) = item
                        .get("createTime")
                        .and_then(|v| v.as_str())
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| dt.with_timezone(&chrono::Utc))
                    else {
                        return false;
                    };
                    if let Some(after) = created_after
                        && ts <= after
                    {
                        return false;
                    }
                    if let Some(before) = created_before
                        && ts >= before
                    {
                        return false;
                    }
                    true
                });
            }
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let jtype = match item.get("type").and_then(|v| v.as_str()) {
                        Some("JOB_TYPE_BATCH") => "Batch".to_string(),
                        Some("JOB_TYPE_STREAMING") => "Streaming".to_string(),
                        Some(other) => other.to_string(),
                        None => String::new(),
                    };
                    let state = match item.get("currentState").and_then(|v| v.as_str()) {
                        Some("JOB_STATE_STOPPED") => "Stopped".to_string(),
                        Some("JOB_STATE_RUNNING") => "Running".to_string(),
                        Some("JOB_STATE_DONE") => "Done".to_string(),
                        Some("JOB_STATE_FAILED") => "Failed".to_string(),
                        Some("JOB_STATE_CANCELLED") => "Cancelled".to_string(),
                        Some("JOB_STATE_UPDATED") => "Updated".to_string(),
                        Some("JOB_STATE_DRAINING") => "Draining".to_string(),
                        Some("JOB_STATE_DRAINED") => "Drained".to_string(),
                        Some("JOB_STATE_PENDING") => "Pending".to_string(),
                        Some("JOB_STATE_CANCELLING") => "Cancelling".to_string(),
                        Some("JOB_STATE_QUEUED") => "Queued".to_string(),
                        Some("JOB_STATE_RESOURCE_CLEANING_UP") => {
                            "Resource Cleaning Up".to_string()
                        }
                        Some(other) => other.to_string(),
                        None => String::new(),
                    };
                    let created = item
                        .get("createTime")
                        .and_then(|v| v.as_str())
                        .map(|s| {
                            chrono::DateTime::parse_from_rfc3339(s)
                                .map(|dt| {
                                    dt.with_timezone(&chrono::Utc)
                                        .format("%Y-%m-%d %H:%M:%S")
                                        .to_string()
                                })
                                .unwrap_or_else(|_| s.to_string())
                        })
                        .unwrap_or_default();
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__type".into(), serde_json::json!(jtype));
                        obj.insert("__state".into(), serde_json::json!(state));
                        obj.insert("__created".into(), serde_json::json!(created));
                    }
                }
            }
            if ctx.flags.uri {
                let df_base = ctx.try_resolve_api_base_url("dataflow", DATAFLOW_V1B3)?;
                let df_trim = df_base.trim_end_matches('/');
                let req_region = args.flag("region");
                for item in &mut items {
                    let jid = item
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !jid.is_empty() {
                        let loc = item
                            .get("location")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .or(req_region)
                            .unwrap_or("us-central1")
                            .to_string();
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert(
                                "uri".into(),
                                serde_json::json!(format!(
                                    "{df_trim}/v1b3/projects/{project}/locations/{loc}/jobs/{jid}"
                                )),
                            );
                        }
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(id:label=JOB_ID, name, __type:label=TYPE, __created:label=CREATION_TIME, __state:label=STATE, location:label=REGION)",
            );
            let mut out = format_list_with_opts(ctx, items, &opts);
            out.stderr = format!("{warn_stderr}{}", out.stderr);
            Ok(Some(out))
        }
        ["jobs", "show"] => {
            let job = req_pos(ctx, args, "JOB_ID")?;
            let region = args.flag("region").unwrap_or("us-central1");
            crate::validate_resource_id(region, "region")?;
            crate::validate_resource_id(job, "JOB_ID")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let q = vec![("alt", "json"), ("view", "JOB_VIEW_ALL")];
            let val = api_get(
                ctx,
                "dataflow",
                DATAFLOW_V1B3,
                &format!("v1b3/projects/{project}/locations/{region}/jobs/{job}"),
                &q,
            )?;
            // Upstream `surface/dataflow/jobs/show.py:41-74` (`job_display.DisplayInfo(job)`):
            // project into summary fields and include `environment` / prettified `steps` only
            // when `--environment` / `--steps` are requested.
            let fmt_ts = |s: &str| -> String {
                chrono::DateTime::parse_from_rfc3339(s)
                    .map(|dt| {
                        dt.with_timezone(&chrono::Utc)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_else(|_| s.to_string())
            };
            let jtype = match val.get("type").and_then(|v| v.as_str()) {
                Some("JOB_TYPE_BATCH") => Some("Batch"),
                Some("JOB_TYPE_STREAMING") => Some("Streaming"),
                Some(other) => Some(other),
                None => None,
            };
            let state = match val.get("currentState").and_then(|v| v.as_str()) {
                Some("JOB_STATE_STOPPED") => Some("Stopped"),
                Some("JOB_STATE_RUNNING") => Some("Running"),
                Some("JOB_STATE_DONE") => Some("Done"),
                Some("JOB_STATE_FAILED") => Some("Failed"),
                Some("JOB_STATE_CANCELLED") => Some("Cancelled"),
                Some("JOB_STATE_UPDATED") => Some("Updated"),
                Some("JOB_STATE_DRAINING") => Some("Draining"),
                Some("JOB_STATE_DRAINED") => Some("Drained"),
                Some("JOB_STATE_PENDING") => Some("Pending"),
                Some("JOB_STATE_CANCELLING") => Some("Cancelling"),
                Some("JOB_STATE_QUEUED") => Some("Queued"),
                Some("JOB_STATE_RESOURCE_CLEANING_UP") => Some("Resource Cleaning Up"),
                Some(other) => Some(other),
                None => None,
            };
            let mut disp = serde_json::Map::new();
            if let Some(s) = val.get("createTime").and_then(|v| v.as_str()) {
                disp.insert("creationTime".into(), json!(fmt_ts(s)));
            }
            if let Some(s) = val.get("id").and_then(|v| v.as_str()) {
                disp.insert("id".into(), json!(s));
            }
            if let Some(s) = val.get("location").and_then(|v| v.as_str()) {
                disp.insert("location".into(), json!(s));
            }
            if let Some(s) = val.get("name").and_then(|v| v.as_str()) {
                disp.insert("name".into(), json!(s));
            }
            if let Some(st) = state {
                disp.insert("state".into(), json!(st));
            }
            if let Some(s) = val.get("currentStateTime").and_then(|v| v.as_str()) {
                disp.insert("stateTime".into(), json!(fmt_ts(s)));
            }
            if let Some(jt) = jtype {
                disp.insert("type".into(), json!(jt));
            }
            if args.bool_flag("environment")
                && let Some(env) = val.get("environment")
            {
                disp.insert("environment".into(), env.clone());
            }
            if args.bool_flag("steps")
                && let Some(steps) = val.get("steps").and_then(|v| v.as_array())
            {
                let pretty_steps: Vec<serde_json::Value> = steps
                    .iter()
                    .map(|st| {
                        let mut m = serde_json::Map::new();
                        if let Some(id) = st.get("name").and_then(|v| v.as_str()) {
                            m.insert("id".into(), json!(id));
                        }
                        if let Some(un) = st
                            .get("properties")
                            .and_then(|p| p.get("user_name"))
                            .and_then(|v| v.as_str())
                        {
                            m.insert("user_name".into(), json!(un));
                        }
                        serde_json::Value::Object(m)
                    })
                    .collect();
                disp.insert("steps".into(), serde_json::Value::Array(pretty_steps));
            }
            let out_val = serde_json::Value::Object(disp);
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&out_val, &opts))))
        }
        ["jobs", "describe"] => {
            let job = req_pos(ctx, args, "JOB_ID")?;
            let region = args.flag("region").unwrap_or("us-central1");
            crate::validate_resource_id(region, "region")?;
            crate::validate_resource_id(job, "JOB_ID")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let view = if args.bool_flag("full") {
                "JOB_VIEW_ALL"
            } else {
                "JOB_VIEW_SUMMARY"
            };
            let q = vec![("alt", "json"), ("view", view)];
            let val = api_get(
                ctx,
                "dataflow",
                DATAFLOW_V1B3,
                &format!("v1b3/projects/{project}/locations/{region}/jobs/{job}"),
                &q,
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_composer(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v1", "v1beta1", "v1alpha2");
    match sub {
        ["environments", "list"] => {
            let locs_raw = args
                .flag("locations")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("composer", "location", &ctx.flags))
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--locations".into(),
                    message: "Must be specified.".into(),
                })?;
            let locs: Vec<&str> = locs_raw
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            if locs.is_empty() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Missing required argument [--locations]: Must specify at least one location.".into(),
                });
            }
            for &loc in &locs {
                crate::validate_resource_id(loc, "location")?;
            }
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let mut items = Vec::new();
            for loc in locs {
                items.extend(api_list_paginated(
                    ctx,
                    "composer",
                    COMPOSER_V1,
                    &format!("{api_ver}/projects/{project}/locations/{loc}/environments"),
                    &[("alt", "json"), ("pageSize", "30")],
                    "environments",
                    "pageToken",
                )?);
            }
            let opts = make_display_options(
                ctx,
                "table[box](name.basename():label=NAME, name.segment(3):label=LOCATION, state, createTime)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["environments", "describe"] => {
            let env_raw = req_pos(ctx, args, "ENVIRONMENT")?;
            let (project, loc, env) = crate::parse_regional_resource(
                ctx,
                args,
                env_raw,
                "environments",
                "locations",
                "--location",
                Some(("composer", "location")),
            )?;
            let val = api_get(
                ctx,
                "composer",
                COMPOSER_V1,
                &format!("{api_ver}/projects/{project}/locations/{loc}/environments/{env}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_scheduler(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    const SCHED_V1: &str = "https://cloudscheduler.googleapis.com/";
    match sub {
        ["jobs", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let loc = if let Some(l) = args.flag("location") {
                crate::validate_resource_id(l, "location")?;
                l.to_string()
            } else {
                let locs_resp = api_get(
                    ctx,
                    "cloudscheduler",
                    SCHED_V1,
                    &format!("v1/projects/{project}/locations"),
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
                        message: "Please use the location flag to manually specify a location."
                            .into(),
                    });
                }
            };
            let mut items = api_list_paginated(
                ctx,
                "cloudscheduler",
                SCHED_V1,
                &format!("v1/projects/{project}/locations/{loc}/jobs"),
                &[("alt", "json")],
                "jobs",
                "pageToken",
            )?;
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let sched = item.get("schedule").and_then(|v| v.as_str()).unwrap_or("");
                    let tz = item.get("timeZone").and_then(|v| v.as_str()).unwrap_or("");
                    let sched_tz = if !tz.is_empty() {
                        format!("{sched} ({tz})")
                    } else {
                        sched.to_string()
                    };
                    let target_type = if item.get("httpTarget").is_some() {
                        "HTTP"
                    } else if item.get("pubsubTarget").is_some() {
                        "Pub/Sub"
                    } else if item.get("appEngineHttpTarget").is_some() {
                        "App Engine"
                    } else {
                        ""
                    };
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__schedule_tz".into(), serde_json::json!(sched_tz));
                        obj.insert("__target_type".into(), serde_json::json!(target_type));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=ID, name.segment(3):label=LOCATION, __schedule_tz:label='SCHEDULE (TZ)', __target_type:label=TARGET_TYPE, state)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["jobs", "describe"] => {
            let job_raw = req_pos(ctx, args, "JOB")?;
            let (project, loc, job) = crate::parse_regional_resource(
                ctx,
                args,
                job_raw,
                "jobs",
                "locations",
                "--location",
                None,
            )?;
            let val = api_get(
                ctx,
                "cloudscheduler",
                SCHED_V1,
                &format!("v1/projects/{project}/locations/{loc}/jobs/{job}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["jobs", "pause"] | ["jobs", "resume"] => {
            let job_raw = req_pos(ctx, args, "JOB")?;
            let (project, loc, job) = crate::parse_regional_resource(
                ctx,
                args,
                job_raw,
                "jobs",
                "locations",
                "--location",
                None,
            )?;
            let action = sub[1];
            let val = api_mutate(
                ctx,
                "POST",
                "cloudscheduler",
                SCHED_V1,
                &format!("v1/projects/{project}/locations/{loc}/jobs/{job}:{action}"),
                &[("alt", "json")],
                Some(&json!({})),
            )?;
            let opts = make_display_options(ctx, "none");
            let stdout = format_single(&val, &opts);
            let stderr = if ctx.user_output_enabled() {
                if action == "pause" {
                    "Job has been paused.\n".to_string()
                } else {
                    "Job has been resumed.\n".to_string()
                }
            } else {
                String::new()
            };
            Ok(Some(CommandOutput::with_stderr(stdout, stderr)))
        }
        _ => Ok(None),
    }
}

fn resolve_spanner_instance(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<String> {
    args.flag("instance")
        .map(|s| s.to_string())
        .or_else(|| ctx.config.get_property("spanner", "instance", &ctx.flags))
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--instance".into(),
            message: "Must be specified.".into(),
        })
}

fn poll_spanner_lro(ctx: &RuntimeContext, mut op: serde_json::Value) -> Result<serde_json::Value> {
    let mut polls = 0usize;
    while op.get("done").and_then(|v| v.as_bool()) != Some(true) && polls < 180 {
        let Some(op_name) = op
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
        else {
            break;
        };
        std::thread::sleep(std::time::Duration::from_millis(250));
        op = api_get(
            ctx,
            "spanner",
            SPANNER_V1,
            &format!("v1/{}", op_name.trim_start_matches('/')),
            &[("alt", "json")],
        )?;
        polls += 1;
    }
    if let Some(err) = op.get("error").filter(|v| !v.is_null()) {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Long-running Spanner operation failed");
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: msg.to_string(),
        });
    }
    if op.get("name").is_some() && op.get("done").and_then(|v| v.as_bool()) != Some(true) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Timed out waiting for Spanner operation to complete.".into(),
        });
    }
    Ok(op)
}

fn has_non_comment_sql(stmt: &str, is_postgres: bool) -> bool {
    let chars: Vec<char> = stmt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if !is_postgres && c == '#' {
            i += 1;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        return true;
    }
    false
}

fn split_sql_ddl_statements(raw: &str, is_postgres: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    let mut in_quote: Option<char> = None;
    let mut in_triple_quote: Option<char> = None;
    let mut in_dollar_tag: Option<String> = None;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    while i < chars.len() {
        let c = chars[i];
        if in_line_comment {
            cur.push(c);
            if c == '\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            cur.push(c);
            if c == '*' && i + 1 < chars.len() && chars[i + 1] == '/' {
                cur.push('/');
                in_block_comment = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(ref tag) = in_dollar_tag {
            let tag_chars: Vec<char> = tag.chars().collect();
            if i + tag_chars.len() <= chars.len() && chars[i..i + tag_chars.len()] == tag_chars[..]
            {
                for tc in &tag_chars {
                    cur.push(*tc);
                }
                i += tag_chars.len();
                in_dollar_tag = None;
                continue;
            }
            cur.push(c);
            i += 1;
            continue;
        }
        if let Some(tq) = in_triple_quote {
            if !is_postgres && c == '\\' && i + 1 < chars.len() {
                cur.push(c);
                cur.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == tq && i + 2 < chars.len() && chars[i + 1] == tq && chars[i + 2] == tq {
                cur.push(tq);
                cur.push(tq);
                cur.push(tq);
                in_triple_quote = None;
                i += 3;
                continue;
            }
            cur.push(c);
            i += 1;
            continue;
        }
        if let Some(q) = in_quote {
            cur.push(c);
            // GoogleSQL uses backslash escapes inside string literals; standard PostgreSQL `'...'` does not
            if !is_postgres && c == '\\' && i + 1 < chars.len() {
                cur.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                if i + 1 < chars.len() && chars[i + 1] == q {
                    cur.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if c == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
            cur.push(c);
            cur.push('-');
            in_line_comment = true;
            i += 2;
            continue;
        }
        if !is_postgres && c == '#' {
            cur.push(c);
            in_line_comment = true;
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            cur.push(c);
            cur.push('*');
            in_block_comment = true;
            i += 2;
            continue;
        }
        // PostgreSQL dollar-quoted strings (`$$...$$` or `$tag$...$tag$`)
        if is_postgres && c == '$' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j < chars.len() && chars[j] == '$' {
                let tag: String = chars[i..=j].iter().collect();
                cur.push_str(&tag);
                in_dollar_tag = Some(tag);
                i = j + 1;
                continue;
            }
        }
        // GoogleSQL triple-quoted strings (`'''...'''` or `"""..."""`)
        if !is_postgres
            && matches!(c, '\'' | '"')
            && i + 2 < chars.len()
            && chars[i + 1] == c
            && chars[i + 2] == c
        {
            in_triple_quote = Some(c);
            cur.push(c);
            cur.push(c);
            cur.push(c);
            i += 3;
            continue;
        }
        if matches!(c, '\'' | '"' | '`') {
            in_quote = Some(c);
            cur.push(c);
            i += 1;
            continue;
        }
        if c == ';' {
            let trimmed = cur.trim();
            if !trimmed.is_empty() && has_non_comment_sql(trimmed, is_postgres) {
                out.push(trimmed.to_string());
            }
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() && has_non_comment_sql(trimmed, is_postgres) {
        out.push(trimmed.to_string());
    }
    out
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

fn req_flag<'a>(ctx: &RuntimeContext, args: &'a ParsedCmdArgs, flag: &str) -> Result<&'a str> {
    args.flag(flag).ok_or_else(|| GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: format!("--{flag}"),
        message: "Must be specified.".into(),
    })
}
