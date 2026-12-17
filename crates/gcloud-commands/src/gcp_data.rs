use crate::{CommandOutput, api_get, api_list_paginated, api_mutate, make_display_options};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::{format_list, format_single};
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
                "table(name.basename(), displayName, config.basename(), nodeCount, processingUnits, state)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["instances", "describe"] => {
            let project = ctx.require_project()?;
            let inst = req_pos(ctx, args, "INSTANCE")?;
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
            let project = ctx.require_project()?;
            let inst = req_flag(ctx, args, "instance")?;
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
                "table(name.basename(), state, versionRetentionPeriod, earliestVersionTime, kmsKeyName, enableDropProtection, databaseDialect)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["databases", "describe"] => {
            let project = ctx.require_project()?;
            let db = req_pos(ctx, args, "DATABASE")?;
            let inst = req_flag(ctx, args, "instance")?;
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
                "table(name.basename(), displayName, leaderOptions.list():label=FREE_INSTANCE_AVAILABILITY)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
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
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["instances", "describe"] => {
            let project = ctx.require_project()?;
            let inst = req_pos(ctx, args, "INSTANCE")?;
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
            let inst = args.flag("instances").unwrap_or("-");
            let items = api_list_paginated(
                ctx,
                "bigtableadmin",
                BIGTABLE_V2,
                &format!("v2/projects/{project}/instances/{inst}/clusters"),
                &[("alt", "json")],
                "clusters",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.segment(3):label=INSTANCE, name.basename():label=NAME, location.basename():label=ZONE, serveNodes:label=NODES, defaultStorageType:label=STORAGE, state)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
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
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["databases", "describe"] => {
            let project = ctx.require_project()?;
            let db = args
                .flag("database")
                .or_else(|| args.positionals.first().map(|s| s.as_str()))
                .unwrap_or("(default)");
            let val = api_get(
                ctx,
                "firestore",
                FIRESTORE_V1,
                &format!("v1/projects/{project}/databases/{db}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["operations", "list"] => {
            let project = ctx.require_project()?;
            let db = args.flag("database").unwrap_or("(default)");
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
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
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
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["operations", "list"] => {
            let project = ctx.require_project()?;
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
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_alloydb(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["clusters", "list"] => {
            let project = ctx.require_project()?;
            let region = args.flag("region").unwrap_or("-");
            let items = api_list_paginated(
                ctx,
                "alloydb",
                ALLOYDB_V1,
                &format!("v1/projects/{project}/locations/{region}/clusters"),
                &[("alt", "json")],
                "clusters",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name, state, clusterType:label=CLUSTER_TYPE)");
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["clusters", "describe"] => {
            let project = ctx.require_project()?;
            let cluster = req_pos(ctx, args, "CLUSTER")?;
            let region = req_flag(ctx, args, "region")?;
            let val = api_get(
                ctx,
                "alloydb",
                ALLOYDB_V1,
                &format!("v1/projects/{project}/locations/{region}/clusters/{cluster}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["instances", "list"] => {
            let project = ctx.require_project()?;
            let region = args.flag("region").unwrap_or("-");
            let cluster = args.flag("cluster").unwrap_or("-");
            let items = api_list_paginated(
                ctx,
                "alloydb",
                ALLOYDB_V1,
                &format!("v1/projects/{project}/locations/{region}/clusters/{cluster}/instances"),
                &[("alt", "json")],
                "instances",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "table(name, instanceType, state)");
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_dataproc(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["clusters", "list"] => {
            let project = ctx.require_project()?;
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("dataproc", "region", &ctx.flags))
                .unwrap_or_else(|| "global".to_string());
            let items = api_list_paginated(
                ctx,
                "dataproc",
                DATAPROC_V1,
                &format!("v1/projects/{project}/regions/{region}/clusters"),
                &[("alt", "json"), ("pageSize", "100")],
                "clusters",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(clusterName:label=NAME, config.workerConfig.numInstances:label=WORKER_COUNT, status.state:label=STATUS)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["clusters", "describe"] => {
            let project = ctx.require_project()?;
            let cluster = req_pos(ctx, args, "CLUSTER")?;
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("dataproc", "region", &ctx.flags))
                .unwrap_or_else(|| "global".to_string());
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
            let project = ctx.require_project()?;
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("dataproc", "region", &ctx.flags))
                .unwrap_or_else(|| "global".to_string());
            let items = api_list_paginated(
                ctx,
                "dataproc",
                DATAPROC_V1,
                &format!("v1/projects/{project}/regions/{region}/jobs"),
                &[("alt", "json"), ("pageSize", "100")],
                "jobs",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(reference.jobId:label=JOB_ID, status.state:label=STATUS)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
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
            let project = ctx.require_project()?;
            let region = args.flag("region").unwrap_or("us-central1");
            let items = api_list_paginated(
                ctx,
                "dataflow",
                DATAFLOW_V1B3,
                &format!("v1b3/projects/{project}/locations/{region}/jobs"),
                &[("alt", "json")],
                "jobs",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(id:label=JOB_ID, name, type:label=TYPE, createTime:label=CREATION_TIME, currentState:label=STATE, location:label=REGION)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["jobs", "show"] | ["jobs", "describe"] => {
            let project = ctx.require_project()?;
            let job = req_pos(ctx, args, "JOB_ID")?;
            let region = args.flag("region").unwrap_or("us-central1");
            let val = api_get(
                ctx,
                "dataflow",
                DATAFLOW_V1B3,
                &format!("v1b3/projects/{project}/locations/{region}/jobs/{job}"),
                &[("alt", "json")],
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
    match sub {
        ["environments", "list"] => {
            let project = ctx.require_project()?;
            let loc = req_flag(ctx, args, "locations")?;
            let items = api_list_paginated(
                ctx,
                "composer",
                COMPOSER_V1,
                &format!("v1/projects/{project}/locations/{loc}/environments"),
                &[("alt", "json"), ("pageSize", "30")],
                "environments",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, name.segment(3):label=LOCATION, state, createTime)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["environments", "describe"] => {
            let project = ctx.require_project()?;
            let env = req_pos(ctx, args, "ENVIRONMENT")?;
            let loc = req_flag(ctx, args, "location")?;
            let val = api_get(
                ctx,
                "composer",
                COMPOSER_V1,
                &format!("v1/projects/{project}/locations/{loc}/environments/{env}"),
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
            let loc = req_flag(ctx, args, "location")?;
            let items = api_list_paginated(
                ctx,
                "cloudscheduler",
                SCHED_V1,
                &format!("v1/projects/{project}/locations/{loc}/jobs"),
                &[("alt", "json")],
                "jobs",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=ID, name.segment(3):label=LOCATION, schedule, state)",
            );
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["jobs", "describe"] => {
            let project = ctx.require_project()?;
            let job = req_pos(ctx, args, "JOB")?;
            let loc = req_flag(ctx, args, "location")?;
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
            let project = ctx.require_project()?;
            let job = req_pos(ctx, args, "JOB")?;
            let loc = req_flag(ctx, args, "location")?;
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
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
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

fn req_flag<'a>(ctx: &RuntimeContext, args: &'a ParsedCmdArgs, flag: &str) -> Result<&'a str> {
    args.flag(flag).ok_or_else(|| GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: format!("--{flag}"),
        message: "Must be specified.".into(),
    })
}
