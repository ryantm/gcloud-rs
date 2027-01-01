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
        ["service-accounts", "get-iam-policy"] => Ok(Some(sa_get_iam_policy(ctx, args)?)),
        ["service-accounts", "set-iam-policy"] => Ok(Some(sa_set_iam_policy(ctx, args)?)),
        ["service-accounts", "add-iam-policy-binding"] => {
            Ok(Some(sa_add_iam_policy_binding(ctx, args)?))
        }
        ["service-accounts", "remove-iam-policy-binding"] => {
            Ok(Some(sa_remove_iam_policy_binding(ctx, args)?))
        }
        ["service-accounts", "keys", "list"] => Ok(Some(sa_keys_list(ctx, args)?)),
        ["service-accounts", "keys", "create"] => Ok(Some(sa_keys_create(ctx, args)?)),
        ["service-accounts", "keys", "delete"] => Ok(Some(sa_keys_delete(ctx, args)?)),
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
    gcloud_http::validate_path_segment(&project, "project")?;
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
    // Python gcloud hydrates proto3 default `disabled: false` when omitted by live IAM API,
    // and synthesizes `--uri` from `uniqueId` (`iam_util.py:ServiceAccountsUriFunc`).
    let iam_uri_base = if ctx.flags.uri {
        Some(
            ctx.resolve_api_base_url("iam", IAM_V1)
                .trim_end_matches('/')
                .to_string(),
        )
    } else {
        None
    };
    for item in &mut items {
        if let Some(obj) = item.as_object_mut() {
            obj.entry("disabled").or_insert(json!(false));
            if let Some(ref base_trim) = iam_uri_base
                && let Some(uid) = obj
                    .get("uniqueId")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            {
                let pid = obj
                    .get("projectId")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&project);
                obj.insert(
                    "uri".into(),
                    json!(format!(
                        "{base_trim}/v1/projects/{pid}/serviceAccounts/{uid}"
                    )),
                );
            }
        }
    }
    let opts = make_display_options(
        ctx,
        "table(displayName:label=DISPLAY NAME, email, disabled)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn sa_resource_path(ctx: &RuntimeContext, email_or_name: &str) -> Result<String> {
    if email_or_name.starts_with("projects/") {
        let parts: Vec<&str> = email_or_name.split('/').collect();
        if parts.len() != 4 || parts[0] != "projects" || parts[2] != "serviceAccounts" {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "SERVICE_ACCOUNT".into(),
                message: format!(
                    "Invalid service account resource name [{email_or_name}]: expected projects/<project>/serviceAccounts/<email>."
                ),
            });
        }
        gcloud_http::validate_path_segment(parts[1], "project")?;
        crate::validate_resource_id(parts[3], "service account email")?;
        Ok(format!(
            "v1/projects/{}/serviceAccounts/{}",
            parts[1], parts[3]
        ))
    } else {
        crate::validate_resource_id(email_or_name, "service account email")?;
        Ok(format!("v1/projects/-/serviceAccounts/{email_or_name}"))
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
        &sa_resource_path(ctx, email)?,
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn sa_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let project = ctx.require_project()?;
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
    gcloud_http::validate_path_segment(&project, "project")?;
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
    let sa_path = sa_resource_path(ctx, email)?;
    let msg = format!("You are about to delete service account [{email}].\n");
    if !crate::prompt_continue_bool(ctx, Some(&msg), "Do you want to continue", true, true)? {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Aborted by user.".into(),
        });
    }
    let _ = api_mutate(
        ctx,
        "DELETE",
        "iam",
        IAM_V1,
        &sa_path,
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
    let mut query: Vec<(&str, &str)> = vec![("alt", "json")];
    if let Some(mb) = args.flag("managed-by") {
        match mb {
            "user" => query.push(("keyTypes", "USER_MANAGED")),
            "system" => query.push(("keyTypes", "SYSTEM_MANAGED")),
            "any" => {}
            other => {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--managed-by".into(),
                    message: format!(
                        "Invalid choice: '{other}'. Expected one of: user, system, any."
                    ),
                });
            }
        }
    }
    let created_before_cutoff = if let Some(cb_raw) = args.flag("created-before") {
        Some(crate::parse_gcloud_datetime(
            ctx,
            "--created-before",
            cb_raw,
        )?)
    } else {
        None
    };
    let val = api_get(
        ctx,
        "iam",
        IAM_V1,
        &format!("{}/keys", sa_resource_path(ctx, email)?),
        &query,
    )?;
    let mut items = val
        .get("keys")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if let Some(cutoff) = created_before_cutoff {
        items.retain(|k| {
            k.get("validAfterTime")
                .and_then(|v| v.as_str())
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|ts| ts.with_timezone(&chrono::Utc) < cutoff)
        });
    }
    let opts = make_display_options(
        ctx,
        "table(name.scope(keys):label=KEY_ID, validAfterTime:label=CREATED_AT, validBeforeTime:label=EXPIRES_AT, disabled:label=DISABLED, disableReason:label=DISABLE_REASON, extendedStatus:label=EXTENDED_STATUS)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn sa_keys_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    use base64::Engine;
    let output_file = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "OUTPUT-FILE".into(),
            message: "Must be specified.".into(),
        })?;
    let email = args
        .flag("iam-account")
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--iam-account".into(),
            message: "Must be specified.".into(),
        })?;
    let key_file_type = args.flag("key-file-type").unwrap_or("json");
    let (proto_key_type, short_type) = match key_file_type {
        "json" => ("TYPE_GOOGLE_CREDENTIALS_FILE", "json"),
        "p12" => ("TYPE_PKCS12_FILE", "p12"),
        other => {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--key-file-type".into(),
                message: format!("Invalid choice: '{other}'. Expected one of: json, p12."),
            });
        }
    };
    // Verify output file target is a valid non-directory file path in an existing parent directory BEFORE creating a server-side key
    if output_file != "-" {
        let out_path = std::path::Path::new(output_file);
        if output_file.ends_with('/')
            || out_path.file_name().is_none()
            || out_path.is_dir()
            || matches!(
                out_path.file_name().and_then(|n| n.to_str()),
                Some("." | "..")
            )
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Output path [{output_file}] is a directory or invalid file path."
                ),
            });
        }
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty())
            && !parent.is_dir()
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Parent directory does not exist for [{output_file}]."),
            });
        }
    }
    let val = api_mutate(
        ctx,
        "POST",
        "iam",
        IAM_V1,
        &format!("{}/keys", sa_resource_path(ctx, email)?),
        &[("alt", "json")],
        Some(&json!({
            "privateKeyType": proto_key_type
        })),
    )?;
    let b64 = val
        .get("privateKeyData")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "IAM API response missing privateKeyData.".into(),
        })?;
    let raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(b64))
        .map_err(|e| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Failed to decode privateKeyData: {e}"),
        })?;
    let key_id = val
        .get("name")
        .and_then(|v| v.as_str())
        .and_then(|n| n.rsplit('/').next())
        .unwrap_or("");
    let stderr = if ctx.user_output_enabled() {
        format!("created key [{key_id}] of type [{short_type}] as [{output_file}] for [{email}]\n")
    } else {
        String::new()
    };
    if output_file == "-" {
        return Ok(CommandOutput {
            stdout: String::new(),
            stdout_bytes: Some(raw_bytes),
            stderr,
            exit_code: 0,
        });
    }
    let out_path = std::path::Path::new(output_file);
    let fname = out_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sa-key");
    let tmp_path = out_path.with_file_name(format!(
        ".{fname}.tmp.{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let write_res: Result<()> = (|| {
        use std::io::Write;
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&tmp_path)?
        };
        #[cfg(not(unix))]
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)?;
        f.write_all(&raw_bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp_path, out_path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res?;
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn sa_keys_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let key_raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "KEY-ID".into(),
            message: "Must be specified.".into(),
        })?;
    let email = args
        .flag("iam-account")
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--iam-account".into(),
            message: "Must be specified.".into(),
        })?;
    let key_id = if key_raw.contains('/') {
        let parts: Vec<&str> = key_raw.split('/').collect();
        if parts.len() != 6
            || parts[0] != "projects"
            || parts[2] != "serviceAccounts"
            || parts[4] != "keys"
        {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "KEY-ID".into(),
                message: format!(
                    "Invalid service account key resource: '{key_raw}'. Expected KEY-ID or projects/<project>/serviceAccounts/<email>/keys/<key-id>."
                ),
            });
        }
        gcloud_http::validate_path_segment(parts[1], "project")?;
        crate::validate_resource_id(parts[3], "service account email")?;
        crate::validate_resource_id(parts[5], "KEY-ID")?;
        let target_email = email.rsplit('/').next().unwrap_or(email);
        if parts[3] != target_email {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "KEY-ID".into(),
                message: format!(
                    "Key resource service account [{}] does not match --iam-account [{email}].",
                    parts[3]
                ),
            });
        }
        parts[5]
    } else {
        crate::validate_resource_id(key_raw, "KEY-ID").map_err(|_| {
            GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "KEY-ID".into(),
                message: format!("Invalid service account key ID: '{key_raw}'."),
            }
        })?;
        key_raw.as_str()
    };
    let sa_path = sa_resource_path(ctx, email)?;
    let msg = format!("You are about to delete key [{key_id}] for service account [{email}].\n");
    if !crate::prompt_continue_bool(ctx, Some(&msg), "Do you want to continue", true, true)? {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Aborted by user.".into(),
        });
    }
    let _ = api_mutate(
        ctx,
        "DELETE",
        "iam",
        IAM_V1,
        &format!("{sa_path}/keys/{key_id}"),
        &[("alt", "json")],
        None,
    )?;
    let stderr = if ctx.user_output_enabled() {
        format!("deleted key [{key_id}] for service account [{email}]\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn sa_get_iam_policy(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let email = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE_ACCOUNT".into(),
            message: "Must be specified.".into(),
        })?;
    let mut val = api_mutate(
        ctx,
        "POST",
        "iam",
        IAM_V1,
        &format!("{}:getIamPolicy", sa_resource_path(ctx, email)?),
        &[("alt", "json"), ("options.requestedPolicyVersion", "3")],
        Some(&json!({})),
    )?;
    crate::projects::normalize_policy_etag(&mut val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn sa_set_iam_policy(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let email = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE_ACCOUNT".into(),
            message: "Must be specified.".into(),
        })?;
    let policy_file = args
        .positionals
        .get(1)
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "POLICY_FILE".into(),
            message: "Must be specified.".into(),
        })?;
    crate::projects::iam_set_policy_from_file(
        ctx,
        "iam",
        IAM_V1,
        &format!("{}:setIamPolicy", sa_resource_path(ctx, email)?),
        "service account",
        email,
        policy_file,
    )
}

fn sa_add_iam_policy_binding(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let email = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE_ACCOUNT".into(),
            message: "Must be specified.".into(),
        })?;
    let base_path = sa_resource_path(ctx, email)?;
    crate::projects::iam_modify_policy_binding(
        ctx,
        "iam",
        IAM_V1,
        &format!("{base_path}:getIamPolicy"),
        &format!("{base_path}:setIamPolicy"),
        "service account",
        email,
        args,
        true,
    )
}

fn sa_remove_iam_policy_binding(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<CommandOutput> {
    let email = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE_ACCOUNT".into(),
            message: "Must be specified.".into(),
        })?;
    let base_path = sa_resource_path(ctx, email)?;
    crate::projects::iam_modify_policy_binding(
        ctx,
        "iam",
        IAM_V1,
        &format!("{base_path}:getIamPolicy"),
        &format!("{base_path}:setIamPolicy"),
        "service account",
        email,
        args,
        false,
    )
}

fn roles_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--organization", args.flag("organization").is_some()),
            (
                "--project",
                args.flag("project").is_some() || ctx.flags.project.is_some(),
            ),
        ],
    )?;
    let path = if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        crate::validate_resource_id(org_id, "organization")?;
        format!("v1/organizations/{org_id}/roles")
    } else if let Some(proj) = args.flag("project").or(ctx.flags.project.as_deref()) {
        gcloud_http::validate_path_segment(proj, "project")?;
        format!("v1/projects/{proj}/roles")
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
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--organization", args.flag("organization").is_some()),
            (
                "--project",
                args.flag("project").is_some() || ctx.flags.project.is_some(),
            ),
        ],
    )?;
    let role = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "ROLE_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let path = if role.starts_with("projects/") || role.starts_with("organizations/") {
        // Upstream `command_lib/iam/iam_util.py:1338-1341` (`GetRoleName`) rejects `projects/`
        // and `organizations/` prefixes pre-HTTP with exit code 1.
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Invalid value for [ROLE_ID]: The role id should not include any 'projects/' or 'organizations/' prefix.".into(),
        });
    } else if role.starts_with("roles/") {
        if args.flag("organization").is_some()
            || args.flag("project").is_some()
            || ctx.flags.project.is_some()
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "The role id that starts with 'roles/' only stands for predefined role. Should not specify the project or organization for predefined roles.".into(),
            });
        }
        let parts: Vec<&str> = role.split('/').collect();
        if parts.len() != 2 {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "ROLE_ID".into(),
                message: format!("Invalid IAM role resource [{role}]."),
            });
        }
        crate::validate_resource_id(parts[1], "ROLE_ID")?;
        format!("v1/roles/{}", parts[1])
    } else if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        crate::validate_resource_id(org_id, "--organization")?;
        crate::validate_resource_id(role, "ROLE_ID")?;
        format!("v1/organizations/{org_id}/roles/{role}")
    } else if let Some(proj) = args.flag("project").or(ctx.flags.project.as_deref()) {
        gcloud_http::validate_path_segment(proj, "--project")?;
        crate::validate_resource_id(role, "ROLE_ID")?;
        format!("v1/projects/{proj}/roles/{role}")
    } else {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Missing required argument [--organization or --project]: Should specify the project or organization name for custom roles.".into(),
        });
    };
    let val = api_get(ctx, "iam", IAM_V1, &path, &[("alt", "json")])?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn services_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--available", args.bool_flag("available")),
            ("--enabled", args.bool_flag("enabled")),
        ],
    )?;
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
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
    if args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SERVICE".into(),
            message: "Must be specified.".into(),
        });
    }
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    let is_async = args.bool_flag("async");
    let poll_su_op = |op: serde_json::Value| -> Result<serde_json::Value> {
        if is_async {
            return Ok(op);
        }
        crate::poll_lro(ctx, "serviceusage", SU_V1, op, |v| {
            let name = v.get("name")?.as_str()?.trim_start_matches('/');
            if name.starts_with("operations/") {
                Some(format!("v1/{name}"))
            } else {
                None
            }
        })
    };
    if action == "enable" && args.positionals.len() > 1 {
        for svc in &args.positionals {
            crate::validate_resource_id(svc, "SERVICE")?;
        }
        let op = api_mutate(
            ctx,
            "POST",
            "serviceusage",
            SU_V1,
            &format!("v1/projects/{project}/services:batchEnable"),
            &[("alt", "json")],
            Some(&json!({"serviceIds": args.positionals})),
        )?;
        let initial_done = op.get("done").and_then(|d| d.as_bool()).unwrap_or(false);
        let val = if initial_done { op } else { poll_su_op(op)? };
        let op_name = val.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let stderr = if ctx.user_output_enabled() && !initial_done && !op_name.is_empty() {
            if is_async {
                format!(
                    "Asynchronous operation is in progress... Use the following command to wait for its completion:\n gcloud beta services operations wait {op_name}\n"
                )
            } else {
                format!("Operation \"{op_name}\" finished successfully.\n")
            }
        } else {
            String::new()
        };
        let stdout = if ctx.flags.format.is_some() {
            let opts = make_display_options(ctx, "none");
            gcloud_format::format_list(Vec::new(), &opts)
        } else {
            String::new()
        };
        return Ok(CommandOutput::with_stderr(stdout, stderr));
    }
    let mut ops_status: Vec<(serde_json::Value, bool)> = Vec::new();
    for svc in &args.positionals {
        crate::validate_resource_id(svc, "SERVICE")?;
        let req_body = if action == "disable" {
            let force = args.bool_flag("force");
            json!({
                "checkIfServiceHasUsage": if force { "SKIP" } else { "CHECK" },
                "disableDependentServices": force,
            })
        } else {
            json!({})
        };
        let op = api_mutate(
            ctx,
            "POST",
            "serviceusage",
            SU_V1,
            &format!("v1/projects/{project}/services/{svc}:{action}"),
            &[("alt", "json")],
            Some(&req_body),
        )?;
        let initial_done = op.get("done").and_then(|d| d.as_bool()).unwrap_or(false);
        let final_op = if initial_done { op } else { poll_su_op(op)? };
        ops_status.push((final_op, initial_done));
    }
    let mut stderr = String::new();
    if ctx.user_output_enabled() {
        for (v, initial_done) in &ops_status {
            if !initial_done
                && let Some(op_name) = v.get("name").and_then(|n| n.as_str())
                && !op_name.is_empty()
            {
                if is_async {
                    stderr.push_str(&format!(
                        "Asynchronous operation is in progress... Use the following command to wait for its completion:\n gcloud beta services operations wait {op_name}\n"
                    ));
                } else {
                    stderr.push_str(&format!("Operation \"{op_name}\" finished successfully.\n"));
                }
            }
        }
    }
    let stdout = if ctx.flags.format.is_some() {
        let opts = make_display_options(ctx, "none");
        gcloud_format::format_list(Vec::new(), &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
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
    let raw_id = if let Some(rest) = id.strip_prefix("billingAccounts/") {
        rest
    } else {
        id.as_str()
    };
    crate::validate_resource_id(raw_id, "ACCOUNT_ID")?;
    let path = format!("v1/billingAccounts/{raw_id}");
    let val = api_get(ctx, "cloudbilling", BILLING_V1, &path, &[("alt", "json")])?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn billing_projects_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let proj = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "PROJECT_ID".into(),
            usage: "Usage: gcloud billing projects describe PROJECT_ID [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud billing projects describe --help".into(),
        })?;
    gcloud_http::validate_path_segment(proj, "PROJECT_ID")?;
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
    let clean_acct = account.strip_prefix("billingAccounts/").unwrap_or(account);
    crate::validate_resource_id(clean_acct, "billing-account")?;
    let account_path = format!("v1/billingAccounts/{clean_acct}/projects");
    let items = api_list_paginated(
        ctx,
        "cloudbilling",
        BILLING_V1,
        &account_path,
        &[("alt", "json"), ("pageSize", "100")],
        "projectBillingInfo",
        "pageToken",
    )?;
    let opts = make_display_options(
        ctx,
        "table(projectId, billingAccountName.basename():label=BILLING_ACCOUNT_ID, billingEnabled)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}
