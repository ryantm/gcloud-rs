use crate::{
    CommandOutput, api_get, api_list_paginated, api_mutate, format_list_with_opts,
    make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::json;

const IAM_V1: &str = "https://iam.googleapis.com/";
const SU_V1: &str = "https://serviceusage.googleapis.com/";
const BILLING_V1: &str = "https://cloudbilling.googleapis.com/";

pub fn dispatch_iam(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["service-accounts", "list"] => Ok(Some(sa_list(ctx)?)),
        ["service-accounts", "describe"] => Ok(Some(sa_describe(ctx, args)?)),
        ["service-accounts", "create"] => Ok(Some(sa_create(ctx, args)?)),
        ["service-accounts", "delete"] => Ok(Some(sa_delete(ctx, args)?)),
        ["service-accounts", "keys", "list"] => Ok(Some(sa_keys_list(ctx, args)?)),
        ["roles", "list"] => Ok(Some(roles_list(ctx, args)?)),
        ["roles", "describe"] => Ok(Some(roles_describe(ctx, args)?)),
        _ => Ok(None),
    }
}

pub fn dispatch_services(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(services_list(ctx, args)?)),
        ["enable"] => Ok(Some(services_toggle(ctx, args, "enable")?)),
        ["disable"] => Ok(Some(services_toggle(ctx, args, "disable")?)),
        _ => Ok(None),
    }
}

pub fn dispatch_billing(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["accounts", "list"] => Ok(Some(billing_accounts_list(ctx)?)),
        ["accounts", "describe"] => Ok(Some(billing_accounts_describe(ctx, args)?)),
        ["projects", "describe"] => Ok(Some(billing_projects_describe(ctx, args)?)),
        ["projects", "list"] => Ok(Some(billing_projects_list(ctx, args)?)),
        _ => Ok(None),
    }
}

fn sa_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let page_size = ctx.flags.page_size.unwrap_or(100).to_string();
    let mut items = api_list_paginated(
        ctx,
        "iam",
        IAM_V1,
        &format!("v1/projects/{project}/serviceAccounts"),
        &[("alt", "json"), ("pageSize", page_size.as_str())],
        "accounts",
        "pageToken",
    )?;
    // Python gcloud hydrates proto3 default `disabled: false` when omitted by live IAM API.
    for item in &mut items {
        if let Some(obj) = item.as_object_mut() {
            obj.entry("disabled").or_insert(json!(false));
        }
    }
    let opts = make_display_options(
        ctx,
        "table(displayName:label=DISPLAY NAME, email, disabled)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn sa_resource_path(email_or_name: &str) -> String {
    if email_or_name.starts_with("projects/") {
        format!("v1/{email_or_name}")
    } else {
        format!("v1/projects/-/serviceAccounts/{email_or_name}")
    }
}

fn sa_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let email = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE_ACCOUNT".into(),
            message: "Must be specified.".into(),
        })?;
    let val = api_get(
        ctx,
        "iam",
        IAM_V1,
        &sa_resource_path(email),
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn sa_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let mut sa_obj = serde_json::Map::new();
    if let Some(dn) = args.flag("display-name") {
        sa_obj.insert("displayName".into(), json!(dn));
    }
    if let Some(desc) = args.flag("description") {
        sa_obj.insert("description".into(), json!(desc));
    }
    let body = json!({
        "accountId": name,
        "serviceAccount": sa_obj
    });
    let val = api_mutate(
        ctx,
        "POST",
        "iam",
        IAM_V1,
        &format!("v1/projects/{project}/serviceAccounts"),
        &[("alt", "json")],
        Some(&body),
    )?;
    let email = val.get("email").and_then(|v| v.as_str()).unwrap_or("");
    let stderr = if ctx.user_output_enabled() {
        format!("Created service account [{name}].\nService account email: {email}\n")
    } else {
        String::new()
    };
    if ctx.flags.format.is_some() {
        let opts = make_display_options(ctx, "yaml");
        return Ok(CommandOutput::with_stderr(
            format_single(&val, &opts),
            stderr,
        ));
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn sa_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let email = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE_ACCOUNT".into(),
            message: "Must be specified.".into(),
        })?;
    let _ = api_mutate(
        ctx,
        "DELETE",
        "iam",
        IAM_V1,
        &sa_resource_path(email),
        &[("alt", "json")],
        None,
    )?;
    let stderr = if ctx.user_output_enabled() {
        format!("deleted service account [{email}]\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn sa_keys_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let email = args
        .flag("iam-account")
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--iam-account".into(),
            message: "Must be specified.".into(),
        })?;
    let val = api_get(
        ctx,
        "iam",
        IAM_V1,
        &format!("{}/keys", sa_resource_path(email)),
        &[("alt", "json")],
    )?;
    let items = val
        .get("keys")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let opts = make_display_options(
        ctx,
        "table(name.scope(keys):label=KEY_ID, validAfterTime:label=CREATED_AT, validBeforeTime:label=EXPIRES_AT, disabled:label=DISABLED, disableReason:label=DISABLE_REASON, extendedStatus:label=EXTENDED_STATUS)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn roles_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let path = if let Some(proj) = args.flag("project").or(ctx.flags.project.as_deref()) {
        format!("v1/projects/{proj}/roles")
    } else if let Some(org) = args.flag("organization") {
        format!("v1/organizations/{org}/roles")
    } else {
        "v1/roles".to_string()
    };
    let show_deleted = if args.bool_flag("show-deleted") {
        "True"
    } else {
        "False"
    };
    let items = api_list_paginated(
        ctx,
        "iam",
        IAM_V1,
        &path,
        &[
            ("alt", "json"),
            ("pageSize", "100"),
            ("showDeleted", show_deleted),
        ],
        "roles",
        "pageToken",
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn roles_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let role = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "ROLE_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let path = if role.starts_with("projects/")
        || role.starts_with("organizations/")
        || role.starts_with("roles/")
    {
        format!("v1/{role}")
    } else if let Some(proj) = args.flag("project").or(ctx.flags.project.as_deref()) {
        format!("v1/projects/{proj}/roles/{role}")
    } else if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        format!("v1/organizations/{org_id}/roles/{role}")
    } else {
        format!("v1/roles/{role}")
    };
    let val = api_get(ctx, "iam", IAM_V1, &path, &[("alt", "json")])?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn services_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let page_size = ctx
        .flags
        .page_size
        .or(ctx.flags.limit)
        .unwrap_or(200)
        .min(200)
        .to_string();
    let mut query = vec![("alt", "json"), ("pageSize", page_size.as_str())];
    if !args.bool_flag("available") {
        query.push(("filter", "state:ENABLED"));
    }
    let items = api_list_paginated(
        ctx,
        "serviceusage",
        SU_V1,
        &format!("v1/projects/{project}/services"),
        &query,
        "services",
        "pageToken",
    )?;
    let opts = make_display_options(
        ctx,
        "table(config.name:label=NAME:sort=1, config.title:label=TITLE)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn services_toggle(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    action: &str,
) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE".into(),
            message: "Must be specified.".into(),
        });
    }
    if action == "enable" && args.positionals.len() > 1 {
        let val = api_mutate(
            ctx,
            "POST",
            "serviceusage",
            SU_V1,
            &format!("v1/projects/{project}/services:batchEnable"),
            &[("alt", "json")],
            Some(&json!({"serviceIds": args.positionals})),
        )?;
        let opts = make_display_options(ctx, "yaml");
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    let mut vals = Vec::new();
    for svc in &args.positionals {
        let req_body = if action == "disable" && args.bool_flag("force") {
            json!({"disableDependentServices": true})
        } else {
            json!({})
        };
        let val = api_mutate(
            ctx,
            "POST",
            "serviceusage",
            SU_V1,
            &format!("v1/projects/{project}/services/{svc}:{action}"),
            &[("alt", "json")],
            Some(&req_body),
        )?;
        vals.push(val);
    }
    let opts = make_display_options(ctx, "yaml");
    if vals.len() == 1 {
        Ok(CommandOutput::ok(format_single(&vals[0], &opts)))
    } else {
        Ok(format_list_with_opts(ctx, vals, &opts))
    }
}

fn billing_accounts_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let items = api_list_paginated(
        ctx,
        "cloudbilling",
        BILLING_V1,
        "v1/billingAccounts",
        &[("alt", "json"), ("pageSize", "100")],
        "billingAccounts",
        "pageToken",
    )?;
    let opts = make_display_options(
        ctx,
        "table(name.basename():label=ACCOUNT_ID, displayName:label=NAME, open, masterBillingAccount.basename():label=MASTER_ACCOUNT_ID)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn billing_accounts_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "ACCOUNT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let path = if id.starts_with("billingAccounts/") {
        format!("v1/{id}")
    } else {
        format!("v1/billingAccounts/{id}")
    };
    let val = api_get(ctx, "cloudbilling", BILLING_V1, &path, &[("alt", "json")])?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn billing_projects_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let proj = args
        .positionals
        .first()
        .cloned()
        .map(Ok)
        .unwrap_or_else(|| ctx.require_project())?;
    let val = api_get(
        ctx,
        "cloudbilling",
        BILLING_V1,
        &format!("v1/projects/{proj}/billingInfo"),
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn billing_projects_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let account = args
        .flag("billing-account")
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--billing-account".into(),
            message: "Must be specified.".into(),
        })?;
    let account_path = if account.starts_with("billingAccounts/") {
        format!("v1/{account}/projects")
    } else {
        format!("v1/billingAccounts/{account}/projects")
    };
    let items = api_list_paginated(
        ctx,
        "cloudbilling",
        BILLING_V1,
        &account_path,
        &[("alt", "json")],
        "projectBillingInfo",
        "pageToken",
    )?;
    let opts = make_display_options(
        ctx,
        "table(projectId, billingAccountName.basename():label=BILLING_ACCOUNT_ID, billingEnabled)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}
