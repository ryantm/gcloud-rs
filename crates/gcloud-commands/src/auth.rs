use crate::{CommandOutput, make_display_options};
use gcloud_auth::AuthManager;
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_list;
use gcloud_http::HttpClient;
use serde_json::json;
use std::path::Path;

pub fn dispatch(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(cmd_list(ctx, args)?)),
        ["describe"] => Ok(Some(cmd_describe(ctx, args)?)),
        ["print-access-token"] => Ok(Some(cmd_print_access_token(ctx, args)?)),
        ["print-identity-token"] => Ok(Some(cmd_print_identity_token(ctx, args)?)),
        ["activate-service-account"] => Ok(Some(cmd_activate_sa(ctx, args)?)),
        ["revoke"] => Ok(Some(cmd_revoke(ctx, args)?)),
        ["configure-docker"] => Ok(Some(cmd_configure_docker(ctx, args)?)),
        ["application-default", "print-access-token"] => Ok(Some(cmd_adc_print_token(ctx, args)?)),
        ["application-default", "revoke"] => Ok(Some(cmd_adc_revoke(ctx)?)),
        ["application-default", "set-quota-project"] => {
            Ok(Some(cmd_adc_set_quota_project(ctx, args)?))
        }
        _ => Ok(None),
    }
}

fn cmd_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let mut accounts = AuthManager::list_accounts(ctx)?;
    if let Some(filter_acc) = args.flag("filter-account") {
        accounts.retain(|a| a.account == filter_acc);
    }
    let has_universe = accounts.iter().any(|a| {
        a.universe_domain
            .as_deref()
            .is_some_and(|u| !u.is_empty() && u != "googleapis.com")
    });
    let items: Vec<serde_json::Value> = accounts
        .into_iter()
        .map(|a| {
            let mut m = serde_json::Map::new();
            m.insert("account".into(), json!(a.account));
            m.insert("status".into(), json!(a.status));
            if let Some(u) = a.universe_domain {
                m.insert("universe_domain".into(), json!(u));
            }
            serde_json::Value::Object(m)
        })
        .collect();
    let default_fmt = if has_universe {
        "table[title='Credentialed Accounts'](status.yesno(yes='*', no=''):label=ACTIVE, account:label=ACCOUNT, universe_domain:label=UNIVERSE_DOMAIN)"
    } else {
        "table[title='Credentialed Accounts'](status.yesno(yes='*', no=''):label=ACTIVE, account:label=ACCOUNT)"
    };
    let opts = make_display_options(ctx, default_fmt);
    let stdout = format_list(items, &opts);
    let stderr = if ctx.flags.format.is_none() && ctx.user_output_enabled() {
        if stdout.is_empty() {
            "\nNo credentialed accounts.\n\nTo login, run:\n  $ gcloud auth login `ACCOUNT`\n\n"
                .to_string()
        } else {
            "\nTo set the active account, run:\n    $ gcloud config set account `ACCOUNT`\n\n"
                .to_string()
        }
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn parse_token_lifetime_and_scopes(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
    require_cli_impersonation_for_lifetime: bool,
) -> Result<(Option<u64>, Option<Vec<String>>)> {
    let lifetime_secs: Option<u64> = if let Some(lt) = args.flag("lifetime") {
        if require_cli_impersonation_for_lifetime {
            let has_cli_imp = ctx
                .flags
                .impersonate_service_account
                .as_deref()
                .is_some_and(|s| !s.is_empty());
            if !has_cli_imp {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Invalid value for [--lifetime]: Lifetime can only be specified when using --impersonate-service-account."
                        .into(),
                });
            }
        }
        let parsed_secs = parse_duration_secs(lt.trim());
        match parsed_secs {
            Some(secs) if secs <= 43_200 => Some(secs),
            _ => {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--lifetime".into(),
                    message: format!(
                        "Invalid lifetime duration [{lt}]: must be between 0s and 43200s (12h)."
                    ),
                });
            }
        }
    } else {
        None
    };
    let custom_scopes: Option<Vec<String>> = {
        let raw_vals = args.flag_values("scopes");
        if raw_vals.is_empty() {
            None
        } else {
            let list: Vec<String> = raw_vals
                .iter()
                .flat_map(|v| v.split(','))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if list.is_empty() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Invalid value for [--scopes]: Must specify at least one valid scope."
                        .into(),
                });
            }
            Some(list)
        }
    };
    Ok((lifetime_secs, custom_scopes))
}

fn cmd_print_access_token(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let (lifetime_secs, custom_scopes) = parse_token_lifetime_and_scopes(ctx, args, true)?;
    let mut effective_flags = ctx.flags.clone();
    if let Some(pos_account) = args.positionals.first() {
        effective_flags.account = Some(pos_account.clone());
    }
    let effective_ctx = RuntimeContext::new(effective_flags, ctx.command_dot_path.clone());
    let http = HttpClient::from_context(&effective_ctx)?;
    let (tok, _) = AuthManager::get_access_token_with_options(
        &effective_ctx,
        &http,
        lifetime_secs,
        custom_scopes.as_deref(),
    )?;
    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let val = json!({ "token": tok });
        let opts = make_display_options(ctx, "value(token)");
        return Ok(CommandOutput::ok(gcloud_format::format_single(&val, &opts)));
    }
    Ok(CommandOutput::ok(format!("{tok}\n")))
}

fn cmd_adc_print_token(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    // Upstream `application-default print-access-token` loads ADC first so
    // `impersonated_service_account` ADC JSON files can honor `--lifetime` without CLI impersonation.
    let (lifetime_secs, custom_scopes) = parse_token_lifetime_and_scopes(ctx, args, false)?;
    let http = HttpClient::from_context(ctx)?;
    let (tok, _) = AuthManager::get_adc_access_token_with_options(
        ctx,
        &http,
        lifetime_secs,
        custom_scopes.as_deref(),
    )?;
    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let val = json!({ "token": tok });
        let opts = make_display_options(ctx, "value(token)");
        return Ok(CommandOutput::ok(gcloud_format::format_single(&val, &opts)));
    }
    Ok(CommandOutput::ok(format!("{tok}\n")))
}

fn cmd_activate_sa(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let key_file = args
        .flag("key-file")
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--key-file".into(),
            message: "Must be specified.".into(),
        })?;
    let account_override = args
        .positionals
        .first()
        .map(|s| s.as_str())
        .or(ctx.flags.account.as_deref());
    let sa = AuthManager::store_service_account_key(ctx, Path::new(key_file), account_override)?;
    if let Some(proj) = ctx.flags.project.as_deref() {
        ctx.config.set_property("core", "project", proj)?;
    }
    let stderr = if ctx.user_output_enabled() {
        format!(
            "Activated service account credentials for: [{}]\n",
            account_override.unwrap_or(&sa.client_email)
        )
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_revoke(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let all = args.bool_flag("all");
    if !args.positionals.is_empty() {
        let known: std::collections::HashSet<String> = AuthManager::list_accounts(ctx)?
            .into_iter()
            .map(|a| a.account)
            .collect();
        for acc in &args.positionals {
            if !known.contains(acc) {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Unknown value for [accounts]: {acc}"),
                });
            }
        }
    }
    let removed = AuthManager::revoke_accounts(ctx, &args.positionals, all)?;
    if removed.is_empty() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Invalid value for [accounts]: No credentials available to revoke.".into(),
        });
    }
    let items: Vec<serde_json::Value> =
        removed.into_iter().map(serde_json::Value::String).collect();
    let opts = make_display_options(ctx, "list[title='Revoked credentials:']");
    let stdout = format_list(items, &opts);
    Ok(CommandOutput::ok(stdout))
}

fn cmd_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let account = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "ACCOUNT".into(),
            usage: "Usage: gcloud auth describe ACCOUNT [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud auth describe --help".into(),
        })?;
    let val = AuthManager::describe_account_credentials(ctx, account)?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(gcloud_format::format_single(&val, &opts)))
}

fn cmd_print_identity_token(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let mut effective_flags = ctx.flags.clone();
    if let Some(pos_account) = args.positionals.first() {
        effective_flags.account = Some(pos_account.clone());
    }
    let effective_ctx = RuntimeContext::new(effective_flags, ctx.command_dot_path.clone());
    let http = HttpClient::from_context(&effective_ctx)?;
    let audiences = args.flag("audiences");
    let include_email = args.bool_flag("include-email");
    let token_format = args.flag("token-format");
    let include_license = args.bool_flag("include-license");
    let tok = AuthManager::get_identity_token_with_options(
        &effective_ctx,
        &http,
        audiences,
        include_email,
        token_format,
        include_license,
        false,
    )?;
    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let val = json!({ "token": tok });
        let opts = make_display_options(ctx, "value(token)");
        return Ok(CommandOutput::ok(gcloud_format::format_single(&val, &opts)));
    }
    Ok(CommandOutput::ok(format!("{tok}\n")))
}

fn cmd_adc_revoke(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let adc_path = AuthManager::adc_path(ctx);
    if !adc_path.exists() {
        let stderr = if ctx.user_output_enabled() {
            "Application Default Credentials have not been set up, nothing to revoke.\n".to_string()
        } else {
            String::new()
        };
        return Ok(CommandOutput::with_stderr(String::new(), stderr));
    }
    if let Ok(raw) = std::fs::read_to_string(&adc_path)
        && let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw)
        && doc.get("type").and_then(|v| v.as_str()) == Some("service_account")
    {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message:
                "The given credential file is a service account credential, and cannot be revoked."
                    .into(),
        });
    }
    std::fs::remove_file(&adc_path).map_err(|e| GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message: format!(
            "Failed to remove Application Default Credentials file [{}]: {e}",
            adc_path.display()
        ),
    })?;
    let stderr = if ctx.user_output_enabled() {
        "Credentials revoked.\n".to_string()
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_adc_set_quota_project(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let quota_proj = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "QUOTA_PROJECT_ID".into(),
            usage: "Usage: gcloud auth application-default set-quota-project QUOTA_PROJECT_ID [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud auth application-default set-quota-project --help".into(),
        })?;
    let adc_path = AuthManager::adc_path(ctx);
    if !adc_path.exists() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!(
                "Application Default Credentials file [{}] does not exist.",
                adc_path.display()
            ),
        });
    }
    let raw = std::fs::read_to_string(&adc_path).map_err(|e| GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message: format!("Failed to read ADC file [{}]: {e}", adc_path.display()),
    })?;
    let mut doc: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Failed to parse ADC file [{}]: {e}", adc_path.display()),
        })?;
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "ADC file does not contain a JSON object.".into(),
        })?;
    let cred_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if cred_type != "authorized_user" {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "The application default credentials are not user credentials, quota project cannot be added.".into(),
        });
    }
    obj.insert("quota_project_id".to_string(), json!(quota_proj));
    let updated = serde_json::to_string_pretty(&doc).unwrap_or_default();
    std::fs::write(&adc_path, format!("{updated}\n")).map_err(|e| GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message: format!("Failed to write ADC file [{}]: {e}", adc_path.display()),
    })?;
    let stderr = if ctx.user_output_enabled() {
        format!(
            "\nCredentials saved to file: [{}]\n\nThese credentials will be used by any library that requests Application Default Credentials (ADC).\n\nQuota project \"{quota_proj}\" was added to ADC which can be used by Google client libraries for billing and quota. Note that some services may still bill the project owning the resource.\n",
            adc_path.display()
        )
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn parse_duration_secs(raw: &str) -> Option<u64> {
    if raw.is_empty() {
        return None;
    }
    if let Ok(v) = raw.parse::<f64>()
        && v.is_finite()
        && v >= 0.0
        && v <= u64::MAX as f64
    {
        return Some(v.round() as u64);
    }
    let up = raw.to_ascii_uppercase();
    let mut rem = up.as_str();
    let is_iso = if let Some(after_p) = rem.strip_prefix('P') {
        rem = after_p;
        true
    } else {
        false
    };
    let mut in_time = !is_iso;
    let mut total = 0.0f64;
    let mut saw_part = false;
    while !rem.is_empty() {
        if is_iso
            && !in_time
            && let Some(after_t) = rem.strip_prefix('T')
        {
            in_time = true;
            rem = after_t;
            continue;
        }
        let num_end = rem
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rem.len());
        if num_end == 0 || num_end == rem.len() {
            return None;
        }
        let val: f64 = rem[..num_end].parse().ok()?;
        if !val.is_finite() || val < 0.0 {
            return None;
        }
        let unit = rem[num_end..].chars().next()?;
        let mult: f64 = match unit {
            'D' if !is_iso || !in_time => 86_400.0,
            'H' if in_time => 3_600.0,
            'M' if in_time => 60.0,
            'S' if in_time => 1.0,
            _ => return None,
        };
        total += val * mult;
        if !total.is_finite() || total > u64::MAX as f64 {
            return None;
        }
        rem = &rem[num_end + 1..];
        saw_part = true;
    }
    if saw_part {
        Some(total.round() as u64)
    } else {
        None
    }
}

fn cmd_configure_docker(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let msg = gcloud_plugins::docker_cred::configure_docker_config(&args.positionals, "gcloud")
        .map_err(|e| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: e,
        })?;
    let stderr = if ctx.user_output_enabled() {
        format!("{msg}\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}
