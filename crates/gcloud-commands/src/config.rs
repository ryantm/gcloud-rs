use crate::{CommandOutput, format_list_with_opts, make_display_options};
use gcloud_core::{GcloudError, PropertyRegistry, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::json;

pub fn dispatch(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(cmd_list(ctx, args)?)),
        ["get"] | ["get-value"] => Ok(Some(cmd_get(ctx, args)?)),
        ["set"] => Ok(Some(cmd_set(ctx, args)?)),
        ["unset"] => Ok(Some(cmd_unset(ctx, args)?)),
        ["configurations", "list"] => Ok(Some(cmd_configs_list(ctx)?)),
        ["configurations", "create"] => Ok(Some(cmd_configs_create(ctx, args)?)),
        ["configurations", "activate"] => Ok(Some(cmd_configs_activate(ctx, args)?)),
        ["configurations", "describe"] => Ok(Some(cmd_configs_describe(ctx, args)?)),
        ["configurations", "delete"] => Ok(Some(cmd_configs_delete(ctx, args)?)),
        ["configurations", "rename"] => Ok(Some(cmd_configs_rename(ctx, args)?)),
        _ => Ok(None),
    }
}

fn cmd_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let include_all = args.bool_flag("all");
    let props = ctx
        .config
        .list_effective_properties(&ctx.flags, include_all);

    let filter_section = args.positionals.first().map(|s| s.as_str());
    let mut filtered = props;
    if let Some(sec) = filter_section {
        filtered.retain(|k, _| k == sec);
    }

    let stderr = if ctx.user_output_enabled() && ctx.flags.format.is_none() {
        format!(
            "\nYour active configuration is: [{}]\n",
            ctx.config.active_config_name
        )
    } else {
        String::new()
    };

    if let Some(ref fmt) = ctx.flags.format {
        let val = serde_json::to_value(&filtered).unwrap_or_else(|_| json!({}));
        let opts = make_display_options(ctx, fmt);
        return Ok(CommandOutput::with_stderr(
            format_single(&val, &opts),
            stderr,
        ));
    }

    let mut stdout = String::new();
    for (sec, map) in &filtered {
        stdout.push_str(&format!("[{sec}]\n"));
        for (k, v) in map {
            stdout.push_str(&format!("{k} = {v}\n"));
        }
    }
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_get(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SECTION/PROPERTY".into(),
            message: "Must be specified.".into(),
        })?;
    let (sec, prop) = PropertyRegistry::parse_property_name(raw);
    let reg = PropertyRegistry::new();
    let is_dynamic_section = matches!(sec, "api_endpoint_overrides" | "api_client_overrides");
    if !is_dynamic_section && reg.get(sec, prop).is_none() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section [{sec}] has no property [{prop}]."),
        });
    }
    let val = ctx.config.get_property(sec, prop, &ctx.flags);

    let mut stderr = String::new();
    let stdout = match val {
        Some(v) => format!("{v}\n"),
        None => {
            stderr.push_str("(unset)\n");
            String::new()
        }
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_set(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.len() < 2 {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SECTION/PROPERTY VALUE".into(),
            message: "Must specify property and value.".into(),
        });
    }
    let (sec, prop) = PropertyRegistry::parse_property_name(&args.positionals[0]);
    let val = &args.positionals[1];
    ctx.config.set_property(sec, prop, val)?;
    let stderr = if ctx.user_output_enabled() {
        format!("Updated property [{sec}/{prop}].\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_unset(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SECTION/PROPERTY".into(),
            message: "Must be specified.".into(),
        })?;
    let (sec, prop) = PropertyRegistry::parse_property_name(raw);
    let _ = ctx.config.unset_property(sec, prop)?;
    let stderr = if ctx.user_output_enabled() {
        format!("Unset property [{sec}/{prop}].\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_configs_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let configs = ctx.config.list_configurations();
    let items: Vec<serde_json::Value> = configs
        .into_iter()
        .map(|c| {
            let mut m = serde_json::Map::new();
            m.insert("name".into(), json!(c.name));
            m.insert("is_active".into(), json!(c.is_active));
            m.insert(
                "properties".into(),
                serde_json::to_value(&c.properties).unwrap_or(json!({})),
            );
            serde_json::Value::Object(m)
        })
        .collect();
    let opts = make_display_options(
        ctx,
        "table(name, is_active, properties.core.account, properties.core.project, properties.compute.zone:label=COMPUTE_DEFAULT_ZONE, properties.compute.region:label=COMPUTE_DEFAULT_REGION)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn cmd_configs_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "CONFIGURATION_NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let activate = !args.bool_flag("no-activate");
    ctx.config.create_configuration(name, activate)?;
    let mut stderr = String::new();
    if ctx.user_output_enabled() {
        stderr.push_str(&format!("Created [{name}].\n"));
        if activate {
            stderr.push_str(&format!("Activated [{name}].\n"));
        } else {
            stderr.push_str(&format!(
                "To use this configuration, activate it by running:\n  $ gcloud config configurations activate {name}\n\n\n"
            ));
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_configs_activate(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "CONFIGURATION_NAME".into(),
            message: "Must be specified.".into(),
        })?;
    ctx.config.activate_configuration(name)?;
    let stderr = if ctx.user_output_enabled() {
        format!("Activated [{name}].\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_configs_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "CONFIGURATION_NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let configs = ctx.config.list_configurations();
    let found = configs
        .into_iter()
        .find(|c| &c.name == name)
        .ok_or_else(|| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Configuration [{name}] does not exist."),
        })?;
    let val = serde_json::to_value(&found).unwrap();
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn cmd_configs_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let mut stderr = String::new();
    for name in &args.positionals {
        ctx.config.delete_configuration(name)?;
        if ctx.user_output_enabled() {
            stderr.push_str(&format!("Deleted [{name}].\n"));
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn cmd_configs_rename(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let old_name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "CONFIGURATION_NAME".into(),
            message: "Must be specified.".into(),
        })?;
    let new_name = args
        .flag("new-name")
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--new-name".into(),
            message: "Must be specified.".into(),
        })?;
    ctx.config.rename_configuration(old_name, new_name)?;
    let stderr = if ctx.user_output_enabled() {
        format!("Renamed [{old_name}] to be [{new_name}].\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}
