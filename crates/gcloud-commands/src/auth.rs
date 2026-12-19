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
        ["application-default", "print-access-token"] => Ok(Some(cmd_adc_print_token(ctx, args)?)),
        _ => Ok(None),
    }
}

fn cmd_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let mut accounts = AuthManager::list_accounts(ctx)?;
    if let Some(filter_acc) = args.flag("filter-account") {
        accounts.retain(|a| a.account == filter_acc);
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
) -> Result<(Option<u64>, Option<Vec<String>>)> {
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
        let parsed_secs = parse_duration_secs(lt.trim());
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
    Ok((lifetime_secs, custom_scopes))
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
    let (lifetime_secs, custom_scopes) = parse_token_lifetime_and_scopes(ctx, args)?;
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
    let (lifetime_secs, custom_scopes) = parse_token_lifetime_and_scopes(ctx, args)?;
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
    let items: Vec<serde_json::Value> =
        removed.into_iter().map(serde_json::Value::String).collect();
    let opts = make_display_options(ctx, "list[title='Revoked credentials:']");
    let stdout = format_list(items, &opts);
    Ok(CommandOutput::ok(stdout))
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
