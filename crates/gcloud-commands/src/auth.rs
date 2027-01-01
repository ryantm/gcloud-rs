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
            if has_universe && let Some(u) = a.universe_domain {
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
        let parsed_raw = gcloud_core::parse_duration_seconds(lt.trim(), "s")
            .ok()
            .filter(|s| s.is_finite() && *s >= 0.0 && *s <= 43_200.0);
        match parsed_raw {
            Some(raw_secs) => {
                // Upstream `print_access_token.py`: check `raw_secs > 0.0` BEFORE truncating
                // to integer seconds so sub-second positive durations like `--lifetime=0.5s`
                // still require `--impersonate-service-account`.
                if require_cli_impersonation_for_lifetime && raw_secs > 0.0 {
                    let has_cli_imp = ctx
                        .flags
                        .impersonate_service_account
                        .as_deref()
                        .is_some_and(|s| !s.is_empty());
                    if !has_cli_imp {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: "Invalid value for [--lifetime]: Lifetime flag is for service account impersonation only. It must be used together with the --impersonate-service-account flag."
                                .into(),
                        });
                    }
                }
                let secs = raw_secs.trunc() as u64;
                if secs == 0 { None } else { Some(secs) }
            }
            None => {
                // Upstream `arg_parsers.Duration(lower_bound='0s', upper_bound='43200s')`
                let msg = match gcloud_core::parse_duration_seconds(lt.trim(), "s") {
                    Ok(d_secs) if d_secs < 0.0 => {
                        format!("value must be greater than or equal to 0; received: {lt}")
                    }
                    Ok(d_secs) if d_secs > 43200.0 => {
                        format!("value must be less than or equal to 43200s; received: {lt}")
                    }
                    Err(e) => format!("Failed to parse duration: {}", e.trim_end_matches('.')),
                    _ => format!("Failed to parse duration: [{lt}]."),
                };
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--lifetime".into(),
                    message: msg,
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
            // Upstream `arg_parsers.ArgList(min_length=1)`: only empty raw value (`--scopes=`)
            // triggers `not enough args`; `--scopes=,` splits to `["", ""]` (len 2 >= 1).
            if raw_vals.iter().all(|v| v.is_empty()) {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--scopes".into(),
                    message: "not enough args".into(),
                });
            }
            let list: Vec<String> = raw_vals
                .iter()
                .flat_map(|v| v.split(','))
                .map(|s| s.trim().to_string())
                .collect();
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
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "--key-file".into(),
            usage: "Usage: gcloud auth activate-service-account [ACCOUNT_NAME] --key-file=KEY_FILE [optional flags]\n  optional flags may be  --help | --password-file | --prompt-for-password\n\nFor detailed information on this command and its flags, run:\n  gcloud auth activate-service-account --help".into(),
        })?;
    let has_pw_file = args.flag("password-file").is_some();
    let has_prompt_pw = args.bool_flag("prompt-for-password");
    if has_pw_file && has_prompt_pw {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--password-file".into(),
            message: "At most one of --password-file | --prompt-for-password can be specified."
                .into(),
        });
    }
    if has_pw_file || has_prompt_pw {
        // Upstream `activate_service_account.py:100-113, 145-154`: read & parse JSON key FIRST
        // (supporting `--key-file=-`), and always report `[--password-file]` even when
        // `--prompt-for-password` was passed.
        let key_content = if key_file == "-" {
            use std::io::Read;
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Could not read json file {key_file}: {e}"),
                })?;
            buf
        } else {
            std::fs::read_to_string(key_file).map_err(|e| {
                let detail = if e.kind() == std::io::ErrorKind::NotFound {
                    format!("[Errno 2] No such file or directory: '{key_file}'")
                } else {
                    e.to_string()
                };
                GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Unable to read file [{key_file}]: {detail}"),
                }
            })?
        };
        let is_json_ext = Path::new(key_file)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let parsed_json: std::result::Result<serde_json::Value, _> =
            serde_json::from_str(&key_content);
        match parsed_json {
            Ok(v) if v.is_object() => {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Invalid value for [--password-file]: A .json service account key does not require a password."
                        .into(),
                });
            }
            Err(e) if is_json_ext || key_content.trim_start().starts_with('{') => {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Could not read json file {key_file}: {e}"),
                });
            }
            _ => {}
        }
    }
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
    let mut stderr = String::new();
    for acc in &removed {
        if acc.ends_with(".gserviceaccount.com") {
            stderr.push_str(&format!(
                "WARNING: [{acc}] appears to be a service account. Service account tokens cannot be revoked, but they will expire automatically. To prevent use of the service account token earlier than the expiration, delete or disable the parent service account. To explicitly delete the key associated with the service account use `gcloud iam service-accounts keys delete` instead`.\n"
            ));
        }
    }
    let items: Vec<serde_json::Value> =
        removed.into_iter().map(serde_json::Value::String).collect();
    let opts = make_display_options(ctx, "list[title='Revoked credentials:']");
    let stdout = format_list(items, &opts);
    if ctx.user_output_enabled() && ctx.flags.format.is_none() {
        let remaining = AuthManager::list_accounts(ctx).unwrap_or_default();
        if !remaining.is_empty() {
            let has_universe = remaining.iter().any(|a| {
                a.universe_domain
                    .as_deref()
                    .is_some_and(|u| !u.is_empty() && u != "googleapis.com")
            });
            let rem_items: Vec<serde_json::Value> = remaining
                .into_iter()
                .map(|a| {
                    let mut m = serde_json::Map::new();
                    m.insert("account".into(), json!(a.account));
                    m.insert("status".into(), json!(a.status));
                    if has_universe && let Some(u) = a.universe_domain {
                        m.insert("universe_domain".into(), json!(u));
                    }
                    serde_json::Value::Object(m)
                })
                .collect();
            let rem_fmt = if has_universe {
                "table[title='Credentialed Accounts'](status.yesno(yes='*', no=''):label=ACTIVE, account:label=ACCOUNT, universe_domain:label=UNIVERSE_DOMAIN)"
            } else {
                "table[title='Credentialed Accounts'](status.yesno(yes='*', no=''):label=ACTIVE, account:label=ACCOUNT)"
            };
            let rem_opts = gcloud_format::DisplayOptions {
                format: None,
                default_format: rem_fmt.to_string(),
                ..Default::default()
            };
            stderr.push_str(&format_list(rem_items, &rem_opts));
        }
    }
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let account = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "ACCOUNT_NAME".into(),
            usage: "Usage: gcloud auth describe ACCOUNT_NAME [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud auth describe --help".into(),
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
        let val = json!({ "id_token": tok });
        let opts = make_display_options(ctx, "value(id_token)");
        return Ok(CommandOutput::ok(gcloud_format::format_single(&val, &opts)));
    }
    Ok(CommandOutput::ok(format!("{tok}\n")))
}

fn cmd_adc_revoke(ctx: &RuntimeContext) -> Result<CommandOutput> {
    // CRITICAL: Upstream `auth application-default revoke` ONLY operates on the well-known
    // ADC file under `<CLOUDSDK_CONFIG>`, NEVER `$GOOGLE_APPLICATION_CREDENTIALS`!
    let adc_path = AuthManager::well_known_adc_path(ctx);
    if !adc_path.exists() {
        let stderr = if ctx.user_output_enabled() {
            "Application Default Credentials have not been set up, nothing to revoke.\n".to_string()
        } else {
            String::new()
        };
        return Ok(CommandOutput::with_stderr(String::new(), stderr));
    }
    let raw = std::fs::read_to_string(&adc_path).map_err(|e| GcloudError::CommandError {
        command: ctx.command_dot_path.clone(),
        message: format!("Failed to read ADC file [{}]: {e}", adc_path.display()),
    })?;
    let doc: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!(
                "The Application Default Credentials file [{}] is not valid JSON: {e}",
                adc_path.display()
            ),
        })?;
    let Some(obj) = doc.as_object() else {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!(
                "The Application Default Credentials file [{}] does not contain a valid credential object.",
                adc_path.display()
            ),
        });
    };
    let cred_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if cred_type == "service_account" {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message:
                "The given credential file is a service account credential, and cannot be revoked."
                    .into(),
        });
    }
    if !matches!(
        cred_type,
        "authorized_user"
            | "external_account"
            | "external_account_authorized_user"
            | "impersonated_service_account"
    ) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!(
                "The Application Default Credentials file [{}] has an unrecognized credential type [{cred_type}].",
                adc_path.display()
            ),
        });
    }
    // Upstream `auth/application_default/revoke.py`: PromptContinue(throw_if_unattended=True, cancel_on_no=True).
    if !ctx.flags.quiet && !ctx.config.get_bool("core", "disable_prompts", &ctx.flags) {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "You are about to revoke the credentials stored in: [{}]",
            adc_path.display()
        );
    }
    crate::prompt_continue(ctx, "\nDo you want to continue", true, true)?;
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
    // CRITICAL: Upstream `set-quota-project` ONLY operates on the well-known ADC file,
    // NEVER `$GOOGLE_APPLICATION_CREDENTIALS`!
    let adc_path = AuthManager::well_known_adc_path(ctx);
    if !adc_path.exists() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Application default credentials have not been set up. Run $ gcloud auth application-default login to set it up first."
                .into(),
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

fn cmd_configure_docker(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    // Upstream `auth/configure_docker.py`: PromptContinue(default=True, cancel_on_no=True)
    // unless `--quiet` or `core/disable_prompts` is set.
    crate::prompt_continue(ctx, "\nDo you want to continue", true, false)?;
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
