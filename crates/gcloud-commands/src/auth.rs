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
        ["print-access-token"] => Ok(Some(cmd_print_access_token(ctx, args)?)),
        ["activate-service-account"] => Ok(Some(cmd_activate_sa(ctx, args)?)),
        ["revoke"] => Ok(Some(cmd_revoke(ctx, args)?)),
        ["configure-docker"] => Ok(Some(cmd_configure_docker(ctx, args)?)),
        ["application-default", "print-access-token"] => Ok(Some(cmd_adc_print_token(ctx)?)),
        _ => Ok(None),
    }
}

fn cmd_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let mut accounts = AuthManager::list_accounts(ctx)?;
    if let Some(filter_acc) = args.flag("filter-account") {
        accounts.retain(|a| a.account == filter_acc);
    }
    if accounts.is_empty() && ctx.flags.format.is_none() {
        let stderr = if ctx.user_output_enabled() {
            "\nNo credentialed accounts.\n\nTo login, run:\n  $ gcloud auth login `ACCOUNT`\n\n"
                .to_string()
        } else {
            String::new()
        };
        return Ok(CommandOutput::with_stderr(String::new(), stderr));
    }
    let items: Vec<serde_json::Value> = accounts
        .into_iter()
        .map(|a| {
            json!({
                "account": a.account,
                "status": a.status
            })
        })
        .collect();
    let opts = make_display_options(
        ctx,
        "table[title='Credentialed Accounts'](status.yesno(yes='*', no=''):label=ACTIVE, account:label=ACCOUNT)",
    );
    let stdout = format_list(items, &opts);
    let stderr = if ctx.flags.format.is_none() && ctx.user_output_enabled() {
        "\nTo set the active account, run:\n    $ gcloud config set account `ACCOUNT`\n\n"
            .to_string()
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_print_access_token(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if ctx
        .config
        .get_bool("auth", "disable_credentials", &ctx.flags)
    {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Credentials are disabled (auth/disable_credentials is set to true).".into(),
        });
    }
    let lifetime_secs: Option<u64> = if let Some(lt) = args.flag("lifetime") {
        let has_imp = ctx
            .config
            .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
            .is_some_and(|s| !s.is_empty());
        if !has_imp {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--lifetime".into(),
                message: "Lifetime flag can only be used when impersonating a service account."
                    .into(),
            });
        }
        let t = lt.trim();
        let parsed_secs = if let Some(h) = t.strip_suffix('h') {
            h.parse::<u64>().ok().and_then(|v| v.checked_mul(3600))
        } else if let Some(m) = t.strip_suffix('m') {
            m.parse::<u64>().ok().and_then(|v| v.checked_mul(60))
        } else if let Some(s) = t.strip_suffix('s') {
            s.parse::<u64>().ok()
        } else {
            t.parse::<u64>().ok()
        };
        match parsed_secs {
            Some(secs) if (1..=43_200).contains(&secs) => Some(secs),
            _ => {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--lifetime".into(),
                    message: format!(
                        "Invalid lifetime duration [{lt}]: must be between 1s and 43200s (12h)."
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
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--scopes".into(),
                    message: "Must specify at least one valid scope.".into(),
                });
            }
            Some(list)
        }
    };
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

fn cmd_adc_print_token(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let http = HttpClient::from_context(ctx)?;
    let tok = AuthManager::get_adc_access_token(ctx, &http)?;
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
    if all && !args.positionals.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--all".into(),
            message: "At most one of --all | ACCOUNTS may be specified.".into(),
        });
    }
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
    let mut stderr = String::new();
    if ctx.user_output_enabled() {
        stderr.push_str("Revoked credentials:\n");
        for acc in &removed {
            stderr.push_str(&format!(" - {acc}\n"));
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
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
