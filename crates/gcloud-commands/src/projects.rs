use crate::{
    CommandOutput, api_get, api_list_paginated, api_mutate, format_list_with_opts,
    make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::{Value, json};

const CRM_V1: &str = "https://cloudresourcemanager.googleapis.com/";

pub fn dispatch_projects(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(projects_list(ctx)?)),
        ["describe"] => Ok(Some(projects_describe(ctx, args)?)),
        ["create"] => Ok(Some(projects_create(ctx, args)?)),
        ["delete"] => Ok(Some(projects_delete(ctx, args)?)),
        ["undelete"] => Ok(Some(projects_undelete(ctx, args)?)),
        ["get-iam-policy"] => Ok(Some(projects_get_iam_policy(ctx, args)?)),
        _ => Ok(None),
    }
}

pub fn dispatch_organizations(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(orgs_list(ctx)?)),
        ["describe"] => Ok(Some(orgs_describe(ctx, args)?)),
        _ => Ok(None),
    }
}

pub fn dispatch_resource_manager(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["folders", "list"] => Ok(Some(folders_list(ctx, args)?)),
        ["folders", "describe"] => Ok(Some(folders_describe(ctx, args)?)),
        ["liens", "list"] => Ok(Some(liens_list(ctx)?)),
        _ => Ok(None),
    }
}

fn projects_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    // Python gcloud passes limit as pageSize when set (default 500), and pushes simple `=`/`:`
    // filters to CRM v1 while keeping regex (`~`, `!~`), `!=`, and ordering (`<`, `>`) client-side.
    let page_size = ctx.flags.limit.unwrap_or(500).min(500).to_string();
    let push_filter_to_server = ctx.flags.filter.as_deref().is_some_and(|f| {
        !f.contains('~') && !f.contains("!=") && !f.contains('<') && !f.contains('>')
    });
    let server_filter = if push_filter_to_server {
        let f = ctx.flags.filter.as_deref().unwrap();
        let rewritten = f.replace("projectId", "id");
        if rewritten.contains("lifecycleState") {
            rewritten
        } else {
            format!("lifecycleState:ACTIVE AND ({rewritten})")
        }
    } else {
        "lifecycleState:ACTIVE".to_string()
    };
    let query = [
        ("alt", "json"),
        ("filter", server_filter.as_str()),
        ("pageSize", page_size.as_str()),
    ];
    let items = api_list_paginated(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        "v1/projects",
        &query,
        "projects",
        "pageToken",
    )?;
    let mut opts = make_display_options(
        ctx,
        "table(projectId:sort=1, name, projectNumber, tags.environment:label=ENVIRONMENT)",
    );
    if push_filter_to_server {
        opts.filter = None;
    }
    if !ctx.flags.sort_by.is_empty() {
        // When --sort-by is specified, remove default :sort=1 so --sort-by controls ordering
        opts.default_format =
            "table(projectId, name, projectNumber, tags.environment:label=ENVIRONMENT)".to_string();
    }
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn projects_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "PROJECT_ID_OR_NUMBER".into(),
            usage: "Usage: gcloud projects describe PROJECT_ID_OR_NUMBER [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud projects describe --help".into(),
        })?;
    let val = api_get(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}"),
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn projects_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let name = args.flag("name").unwrap_or(project_id.as_str());
    let mut body = serde_json::Map::new();
    body.insert("name".into(), json!(name));
    body.insert("projectId".into(), json!(project_id));
    if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        body.insert(
            "parent".into(),
            json!({"id": org_id, "type": "organization"}),
        );
    } else if let Some(folder) = args.flag("folder") {
        let folder_id = folder.trim_start_matches("folders/");
        body.insert("parent".into(), json!({"id": folder_id, "type": "folder"}));
    }
    if let Some(raw_labels) = args.flag("labels") {
        let mut lmap = serde_json::Map::new();
        for pair in raw_labels.split(',') {
            if let Some((k, v)) = pair.split_once('=') {
                lmap.insert(k.trim().to_string(), json!(v.trim()));
            }
        }
        if !lmap.is_empty() {
            body.insert("labels".into(), Value::Object(lmap));
        }
    }
    let val = api_mutate(
        ctx,
        "POST",
        "cloudresourcemanager",
        CRM_V1,
        "v1/projects",
        &[("alt", "json")],
        Some(&Value::Object(body)),
    )?;
    if args.bool_flag("set-as-default") {
        let _ = ctx.config.set_property("core", "project", project_id);
    }
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn projects_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let _ = api_mutate(
        ctx,
        "DELETE",
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}"),
        &[("alt", "json")],
        None,
    )?;
    let stderr = if ctx.user_output_enabled() {
        format!(
            "Deleted [https://cloudresourcemanager.googleapis.com/v1/projects/{project_id}].\n\nYou can undo this operation for a limited period by running the command below.\n    $ gcloud projects undelete {project_id}\n\nSee https://cloud.google.com/resource-manager/docs/creating-managing-projects for information on shutting down projects.\n"
        )
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn projects_undelete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let _ = api_mutate(
        ctx,
        "POST",
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:undelete"),
        &[("alt", "json")],
        Some(&json!({})),
    )?;
    let stderr = if ctx.user_output_enabled() {
        format!(
            "Restored project [https://cloudresourcemanager.googleapis.com/v1/projects/{project_id}].\n"
        )
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn projects_get_iam_policy(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let mut val = api_mutate(
        ctx,
        "POST",
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:getIamPolicy"),
        &[("alt", "json")],
        Some(&json!({"options": {"requestedPolicyVersion": 3}})),
    )?;
    // Python gcloud (apitools) encodes protobuf bytes fields like `etag` as URL-safe base64.
    if let Some(etag) = val.get("etag").and_then(|v| v.as_str()) {
        let url_safe = etag.replace('+', "-").replace('/', "_");
        val["etag"] = json!(url_safe);
    }
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn orgs_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let mut items = Vec::new();
    let mut page_token: Option<String> = None;
    loop {
        let mut body = serde_json::Map::new();
        if let Some(ref pt) = page_token {
            body.insert("pageToken".into(), json!(pt));
        }
        let val = api_mutate(
            ctx,
            "POST",
            "cloudresourcemanager",
            CRM_V1,
            "v1/organizations:search",
            &[("alt", "json")],
            Some(&Value::Object(body)),
        )?;
        if let Some(arr) = val.get("organizations").and_then(|v| v.as_array()) {
            items.extend(arr.iter().cloned());
        }
        if let Some(next) = val
            .get("nextPageToken")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            page_token = Some(next.to_string());
        } else {
            break;
        }
    }
    let opts = make_display_options(
        ctx,
        "table(displayName:sort=1, name.segment():label=ID:align=right, owner.directoryCustomerId:label=DIRECTORY_CUSTOMER_ID:align=right)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn orgs_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let org_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "ID".into(),
            message: "Must be specified.".into(),
        })?;
    let path = if org_id.starts_with("organizations/") {
        format!("v1/{org_id}")
    } else {
        format!("v1/organizations/{org_id}")
    };
    let val = api_get(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &path,
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn folders_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let parent = if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        format!("organizations/{org_id}")
    } else if let Some(f) = args.flag("folder") {
        let f_id = f.trim_start_matches("folders/");
        format!("folders/{f_id}")
    } else {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--organization / --folder".into(),
            message: "Exactly one of (--folder | --organization) must be specified.".into(),
        });
    };
    let items = api_list_paginated(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        "v2/folders",
        &[("alt", "json"), ("parent", parent.as_str())],
        "folders",
        "pageToken",
    )?;
    let opts = make_display_options(
        ctx,
        "table(displayName:sort=1, parent:label=PARENT_NAME, name.segment():label=ID:align=right)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn folders_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "FOLDER_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let path = if id.starts_with("folders/") {
        format!("v2/{id}")
    } else {
        format!("v2/folders/{id}")
    };
    let val = api_get(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &path,
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn liens_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let parent = format!("projects/{project}");
    let items = api_list_paginated(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        "v1/liens",
        &[("alt", "json"), ("parent", parent.as_str())],
        "liens",
        "pageToken",
    )?;
    let opts = make_display_options(ctx, "table(name.segment():label=NAME, origin, reason)");
    Ok(format_list_with_opts(ctx, items, &opts))
}
