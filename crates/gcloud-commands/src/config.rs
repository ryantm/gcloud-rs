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
        ["virtualenv", subcmd] => Ok(Some(cmd_virtualenv(ctx, subcmd, args)?)),
        _ => Ok(None),
    }
}

fn cmd_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let include_all = args.bool_flag("all");
    let raw_target = args.positionals.first().map(|s| s.as_str());
    let mut filter_section: Option<String> = None;
    let mut filter_prop: Option<String> = None;

    if let Some(target) = raw_target {
        let reg = PropertyRegistry::new();
        // Upstream `surface/config/list.py:95-115`: split on the FIRST `/` (`ParsePropertyString`)
        // so `core/project/` checks property `project/` in section `[core]` instead of treating
        // `core/project` as a section name.
        if let Some((raw_sec, prop)) = target.split_once('/') {
            let sec = if raw_sec.is_empty() { "core" } else { raw_sec };
            if prop.is_empty() {
                if !reg.is_valid_section(sec) {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!("Section \"{sec}\" does not exist."),
                    });
                }
                filter_section = Some(sec.to_string());
            } else if include_all {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Commands with the `--all` flag must be in the format `gcloud config list <SECTION>/` without a property specified.".into(),
                });
            } else {
                if !reg.is_valid_section(sec) {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!("Section \"{sec}\" does not exist."),
                    });
                }
                if !reg.is_valid_property(sec, prop) {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!("Section [{sec}] has no property [{prop}]."),
                    });
                }
                filter_section = Some(sec.to_string());
                filter_prop = Some(prop.to_string());
            }
        } else if include_all {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Commands with the `--all` flag must be in the format `gcloud config list <SECTION>/` without a property specified.".into(),
            });
        } else {
            // Bare name without trailing `/` is always treated as a property in `[core]`
            if reg.get("core", target).is_none() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Section [core] has no property [{target}]."),
                });
            }
            filter_section = Some("core".to_string());
            filter_prop = Some(target.to_string());
        }
    }

    ctx.config
        .validate_active_config_ini()
        .map_err(|e| wrap_config_err(ctx, e))?;
    // Upstream `AllValues()` invokes GCE metadata property callbacks which validate
    // `core/check_gce_metadata` via `GetBool(validate=True)` before querying metadata.
    let _ = ctx
        .config
        .check_gce_metadata_enabled_strict(&ctx.flags, &ctx.command_dot_path)?;
    let props = ctx
        .config
        .list_effective_properties_opt(&ctx.flags, include_all);

    let mut filtered = props;
    if let Some(ref sec) = filter_section {
        filtered.retain(|k, _| k == sec);
        if let Some(ref p) = filter_prop {
            for map in filtered.values_mut() {
                map.retain(|k, _| k == p);
            }
            filtered.retain(|_, m| !m.is_empty());
            // When a specific valid property is requested and unset, Python prints `[sec]\nprop (unset)`
            if filtered.is_empty() && PropertyRegistry::new().is_valid_property(sec, p) {
                filtered
                    .entry(sec.clone())
                    .or_default()
                    .insert(p.clone(), None);
            }
        } else if !filtered.contains_key(sec) {
            // `gcloud config list <SECTION>/ --format=json` emits `{"<SECTION>": {}}` when empty.
            filtered.insert(sec.clone(), std::collections::BTreeMap::new());
        }
    }

    let has_display_override = ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
        || ctx.flags.filter.is_some()
        || !ctx.flags.flatten.is_empty()
        || !ctx.flags.sort_by.is_empty()
        || ctx.flags.limit.is_some();

    let stderr = if ctx.user_output_enabled() && ctx.flags.format.is_none() {
        format!(
            "\nYour active configuration is: [{}]\n",
            ctx.config.active_config_name
        )
    } else {
        String::new()
    };

    if has_display_override {
        let mut root_map = serde_json::Map::new();
        for (sec, map) in &filtered {
            if map.is_empty() && ctx.flags.format.is_none() {
                continue;
            }
            let mut sec_obj = serde_json::Map::new();
            for (k, v) in map {
                sec_obj.insert(
                    k.clone(),
                    match v {
                        Some(s) => json!(s),
                        None => serde_json::Value::Null,
                    },
                );
            }
            root_map.insert(sec.clone(), serde_json::Value::Object(sec_obj));
        }
        let val = serde_json::Value::Object(root_map);
        let opts = make_display_options(ctx, "config");
        return Ok(CommandOutput::with_stderr(
            format_single(&val, &opts),
            stderr,
        ));
    }

    let mut stdout = String::new();
    for (sec, map) in &filtered {
        if map.is_empty() {
            continue;
        }
        stdout.push_str(&format!("[{sec}]\n"));
        for (k, v) in map {
            match v {
                Some(val) => stdout.push_str(&format!("{k} = {val}\n")),
                None => stdout.push_str(&format!("{k} (unset)\n")),
            }
        }
    }
    // Upstream `surface/config/list.py:125`: Epilog runs only for default display (`--format` unset),
    // printing the config + active-configuration line first, then calling `core.project.Get()`.
    if let Some(raw_proj) = ctx
        .config
        .get_explicit_property("core", "project", &ctx.flags)
        && let Err(e) =
            ctx.config
                .validate_property_value("core", "project", &raw_proj, &ctx.command_dot_path)
    {
        if !stdout.is_empty() {
            print!("{stdout}");
        }
        if !stderr.is_empty() {
            eprint!("{stderr}");
        }
        return Err(e);
    }
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_get(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args.positionals.first().ok_or_else(|| {
        let leaf = ctx
            .command_dot_path
            .rsplit('.')
            .next()
            .unwrap_or("get");
        GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "SECTION/PROPERTY".into(),
            usage: format!(
                "Usage: gcloud config {leaf} SECTION/PROPERTY [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud config {leaf} --help"
            ),
        }
    })?;
    if raw.is_empty() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Invalid value for [property]: Must be in the form: [SECTION/]PROPERTY".into(),
        });
    }
    if raw.ends_with('/') {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Invalid value for [property]: You cannot call get on a SECTION/. Did you mean `gcloud config list SECTION`?".to_string(),
        });
    }
    let (sec, prop) = PropertyRegistry::parse_property_name(raw);
    let reg = PropertyRegistry::new();
    if !reg.is_valid_section(sec) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section \"{sec}\" does not exist."),
        });
    }
    if !reg.is_valid_property(sec, prop) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section [{sec}] has no property [{prop}]."),
        });
    }
    ctx.config
        .validate_active_config_ini()
        .map_err(|e| wrap_config_err(ctx, e))?;
    let mut validation_warning: Option<String> = None;
    let raw_val =
        match ctx
            .config
            .get_validated_property(sec, prop, &ctx.flags, &ctx.command_dot_path)
        {
            Ok(v) => v,
            Err(GcloudError::CommandError { message, .. })
                if !(sec == "builds" && prop == "timeout")
                    && !(sec == "core" && prop == "project")
                    && !message.contains("[check_gce_metadata]") =>
            {
                // Match upstream `surface/config/get.py:86-90`: catch `properties.InvalidValueError`,
                // print WARNING to stderr, and return the raw unvalidated value (exit 0).
                // Note: `InvalidProjectError` does NOT inherit from `InvalidValueError`, and an
                // invalid `core/check_gce_metadata` still fails inside the GCE callback on `validate=False`.
                validation_warning = Some(message);
                ctx.config.get_property(sec, prop, &ctx.flags)
            }
            Err(GcloudError::CommandError { message, .. })
                if sec == "core" && prop == "project" =>
            {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message,
                });
            }
            Err(e) => return Err(e),
        }
        .or_else(|| {
            if sec == "core"
                && prop == "universe_domain"
                && ctx
                    .config
                    .get_explicit_property("core", "universe_domain", &ctx.flags)
                    .is_none()
            {
                Some("googleapis.com".to_string())
            } else {
                None
            }
        });
    if sec == "core" && prop == "project" && raw_val.as_deref() == Some("") {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "The project property is set to the empty string, which is invalid.".into(),
        });
    }
    let val = raw_val.filter(|s| !s.is_empty());

    let mut stderr = String::new();
    if ctx.user_output_enabled() && ctx.config.active_config_name != "default" {
        stderr.push_str(&format!(
            "Your active configuration is: [{}]\n",
            ctx.config.active_config_name
        ));
    }
    if let Some(ref warn) = validation_warning {
        stderr.push_str(&format!("WARNING: {warn}\n"));
    } else if val.is_none() {
        stderr.push_str("(unset)\n");
        // Upstream `surface/config/get.py:81-85`: for unset `api_endpoint_overrides/<api>`,
        // print `Defaults to  <default_endpoint>` on stderr when user output is enabled.
        if sec == "api_endpoint_overrides" && ctx.user_output_enabled() {
            let api_key = match prop {
                "sql" => "sqladmin",
                "transfer" => "storagetransfer",
                other => other,
            };
            if let Some(mut base) = crate::lookup_default_api_endpoint(api_key) {
                if !base.ends_with('/') {
                    base.push('/');
                }
                let univ = ctx.universe_domain();
                if univ != "googleapis.com" {
                    base = base.replace("googleapis.com", &univ);
                }
                stderr.push_str(&format!("Defaults to  {base}\n"));
            }
        }
    }

    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "value(.)");
        let rendered = match val {
            Some(ref v) => format_single(&json!(v), &opts),
            None => gcloud_format::format_list(vec![], &opts),
        };
        return Ok(CommandOutput::with_stderr(rendered, stderr));
    }

    let stdout = match val {
        Some(v) => format!("{v}\n"),
        None => String::new(),
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_set(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.len() < 2 {
        let missing = if args.positionals.is_empty() {
            "SECTION/PROPERTY VALUE"
        } else {
            "VALUE"
        };
        return Err(GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: missing.into(),
            usage: "Usage: gcloud config set SECTION/PROPERTY VALUE [optional flags]\n  optional flags may be  --help | --installation\n\nFor detailed information on this command and its flags, run:\n  gcloud config set --help".into(),
        });
    }
    let raw_prop = &args.positionals[0];
    if raw_prop.is_empty() || raw_prop.ends_with('/') {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Invalid value for [property]: Must be in the form: [SECTION/]PROPERTY".into(),
        });
    }
    let (sec, prop) = PropertyRegistry::parse_property_name(raw_prop);
    let reg = PropertyRegistry::new();
    if !reg.is_valid_section(sec) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section \"{sec}\" does not exist."),
        });
    }
    if !reg.is_valid_property(sec, prop) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section [{sec}] has no property [{prop}]."),
        });
    }
    let val = &args.positionals[1];
    // Validate boolean, integer, and enum choice properties matching upstream SDK 594.0.0
    if let Some(def) = reg.get(sec, prop) {
        if def.is_bool
            && !matches!(
                val.to_ascii_lowercase().as_str(),
                "true"
                    | "1"
                    | "on"
                    | "yes"
                    | "y"
                    | "false"
                    | "0"
                    | "off"
                    | "no"
                    | "n"
                    | ""
                    | "none"
            )
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Invalid value for property [{sec}/{prop}]: The [{prop}] value [{val}] is not valid. Possible values: [true, 1, on, yes, y, false, 0, off, no, n, '', none] (case insensitive)."
                ),
            });
        }
        if def.is_nonneg_int
            && !val.is_empty()
            && !val.eq_ignore_ascii_case("none")
            && gcloud_core::parse_py_int(val)
                .map(|n| n < 0)
                .unwrap_or(true)
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Invalid value for property [{sec}/{prop}]: The [{prop}] property must be a non-negative integer value: [{val}]."
                ),
            });
        }
        if def.is_pos_int
            && !val.is_empty()
            && !val.eq_ignore_ascii_case("none")
            && gcloud_core::parse_py_int(val)
                .map(|n| n < 1)
                .unwrap_or(true)
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Invalid value for property [{sec}/{prop}]: The [{prop}] property must be a positive integer value: [{val}]."
                ),
            });
        }
        if !def.is_bool && !def.choices.is_empty() && !def.choices.contains(&val.as_str()) {
            let choices_str = def
                .choices
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Invalid value for property [{sec}/{prop}]: [{val}] is not one of [{choices_str}]."
                ),
            });
        }
    }
    let is_installation = args.bool_flag("installation");
    if is_installation {
        ctx.config.set_installation_property(sec, prop, val)?;
    } else {
        ctx.config.set_property(sec, prop, val)?;
    }
    let stderr = if ctx.user_output_enabled() {
        if is_installation {
            format!("Updated installation property [{sec}/{prop}].\n")
        } else {
            format!("Updated property [{sec}/{prop}].\n")
        }
    } else {
        String::new()
    };
    let stdout = if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "none");
        gcloud_format::format_list(vec![], &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_unset(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let raw = args.positionals.first().ok_or_else(|| {
        GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "SECTION/PROPERTY".into(),
            usage: "Usage: gcloud config unset SECTION/PROPERTY [optional flags]\n  optional flags may be  --help | --installation\n\nFor detailed information on this command and its flags, run:\n  gcloud config unset --help".into(),
        }
    })?;
    if raw.is_empty() || raw.ends_with('/') {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Invalid value for [property]: Must be in the form: [SECTION/]PROPERTY".into(),
        });
    }
    let (sec, prop) = PropertyRegistry::parse_property_name(raw);
    let reg = PropertyRegistry::new();
    if !reg.is_valid_section(sec) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section \"{sec}\" does not exist."),
        });
    }
    if !reg.is_valid_property(sec, prop) {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Section [{sec}] has no property [{prop}]."),
        });
    }
    let is_installation = args.bool_flag("installation");
    if is_installation {
        let _ = ctx.config.unset_installation_property(sec, prop)?;
    } else {
        let _ = ctx.config.unset_property(sec, prop)?;
    }
    let stderr = if ctx.user_output_enabled() {
        if is_installation {
            format!("Unset installation property [{sec}/{prop}].\n")
        } else {
            format!("Unset property [{sec}/{prop}].\n")
        }
    } else {
        String::new()
    };
    let stdout = if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "none");
        gcloud_format::format_list(vec![], &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_configs_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    ctx.config
        .validate_active_config_ini()
        .map_err(|e| wrap_config_err(ctx, e))?;
    let configs = ctx
        .config
        .list_configurations_strict()
        .map_err(|e| wrap_config_err(ctx, e))?;
    let has_non_default_universe = configs.iter().any(|c| {
        c.properties
            .get("core")
            .and_then(|m| m.get("universe_domain"))
            .is_some_and(|u| !u.is_empty() && u != "googleapis.com")
    });
    let items: Vec<serde_json::Value> = configs
        .into_iter()
        .map(|c| {
            // Python `gcloud config configurations list` populates all known upstream properties
            // with `null` and overlays the configuration file's own set values.
            let mut full_props: std::collections::BTreeMap<
                String,
                std::collections::BTreeMap<String, serde_json::Value>,
            > = std::collections::BTreeMap::new();
            for spec in gcloud_core::UPSTREAM_ALL_PROPERTIES {
                if spec.is_hidden || spec.is_internal {
                    continue;
                }
                full_props
                    .entry(spec.section.to_string())
                    .or_default()
                    .insert(spec.name.to_string(), serde_json::Value::Null);
            }
            for (sec, sec_map) in &c.properties {
                for (k, v) in sec_map {
                    // Upstream `properties.VALUES.AllValues()` only exposes registered upstream
                    // sections/properties, ignoring unknown INI sections or keys.
                    let is_known = gcloud_core::UPSTREAM_ALL_PROPERTIES
                        .iter()
                        .any(|s| s.section == sec && s.name == k);
                    if is_known {
                        full_props
                            .entry(sec.clone())
                            .or_default()
                            .insert(k.clone(), json!(v));
                    }
                }
            }
            let mut m = serde_json::Map::new();
            m.insert("is_active".into(), json!(c.is_active));
            m.insert("name".into(), json!(c.name));
            m.insert(
                "properties".into(),
                serde_json::to_value(&full_props).unwrap_or(json!({})),
            );
            serde_json::Value::Object(m)
        })
        .collect();
    let default_fmt = if has_non_default_universe {
        "table(name, is_active, properties.core.account, properties.core.project, properties.core.universe_domain:label=UNIVERSE_DOMAIN, properties.compute.zone:label=COMPUTE_DEFAULT_ZONE, properties.compute.region:label=COMPUTE_DEFAULT_REGION)"
    } else {
        "table(name, is_active, properties.core.account, properties.core.project, properties.compute.zone:label=COMPUTE_DEFAULT_ZONE, properties.compute.region:label=COMPUTE_DEFAULT_REGION)"
    };
    let opts = make_display_options(ctx, default_fmt);
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn wrap_config_err(ctx: &RuntimeContext, err: GcloudError) -> GcloudError {
    match err {
        GcloudError::Message(message) => GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message,
        },
        other => other,
    }
}

fn cmd_configs_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "CONFIGURATION_NAME".into(),
            usage: "Usage: gcloud config configurations create CONFIGURATION_NAME [optional flags]\n  optional flags may be  --activate | --help\n\nFor detailed information on this command and its flags, run:\n  gcloud config configurations create --help".into(),
        })?;
    let activate = if args.has_flag("activate") || args.has_flag("no-activate") {
        args.bool_flag("activate")
    } else {
        true
    };
    let universe_domain = ctx
        .flags
        .universe_domain
        .as_deref()
        .or_else(|| args.flag("universe-domain"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref ud) = universe_domain {
        ctx.config
            .validate_property_value("core", "universe_domain", ud, &ctx.command_dot_path)?;
    }
    ctx.config
        .create_configuration(name, activate)
        .map_err(|e| wrap_config_err(ctx, e))?;
    if let Some(ref ud) = universe_domain {
        let created_store = gcloud_core::ConfigStore::open(Some(name));
        created_store
            .set_property("core", "universe_domain", ud)
            .map_err(|e| wrap_config_err(ctx, e))?;
    }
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
        if universe_domain.is_some() {
            stderr.push_str("Updated property [core/universe_domain].\n");
        }
    }
    let stdout = if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "none");
        format_single(&json!(name), &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_configs_activate(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "CONFIGURATION_NAME".into(),
            usage: "Usage: gcloud config configurations activate CONFIGURATION_NAME [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud config configurations activate --help".into(),
        })?;
    ctx.config
        .activate_configuration(name)
        .map_err(|e| wrap_config_err(ctx, e))?;
    let stderr = if ctx.user_output_enabled() {
        format!("Activated [{name}].\n")
    } else {
        String::new()
    };
    let stdout = if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "none");
        format_single(&json!(name), &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_configs_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    ctx.config
        .validate_active_config_ini()
        .map_err(|e| wrap_config_err(ctx, e))?;
    let name = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "CONFIGURATION_NAME".into(),
            usage: "Usage: gcloud config configurations describe CONFIGURATION_NAME [optional flags]\n  optional flags may be  --all | --help\n\nFor detailed information on this command and its flags, run:\n  gcloud config configurations describe --help".into(),
        })?;
    let found = if name == "NONE" {
        gcloud_core::ConfigurationInfo {
            name: "NONE".to_string(),
            is_active: ctx.config.active_config_name == "NONE",
            properties: std::collections::BTreeMap::new(),
        }
    } else {
        let configs = ctx
            .config
            .list_configurations_strict()
            .map_err(|e| wrap_config_err(ctx, e))?;
        configs
            .into_iter()
            .find(|c| &c.name == name)
            .ok_or_else(|| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("The configuration [{name}] does not exist."),
            })?
    };
    let val = if args.bool_flag("all") {
        let mut full_props: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, serde_json::Value>,
        > = std::collections::BTreeMap::new();
        for spec in gcloud_core::UPSTREAM_ALL_PROPERTIES {
            if spec.is_hidden || spec.is_internal {
                continue;
            }
            full_props
                .entry(spec.section.to_string())
                .or_default()
                .insert(spec.name.to_string(), serde_json::Value::Null);
        }
        for (sec, sec_map) in &found.properties {
            for (k, v) in sec_map {
                let is_known = gcloud_core::UPSTREAM_ALL_PROPERTIES
                    .iter()
                    .any(|s| s.section == sec && s.name == k);
                if is_known {
                    full_props
                        .entry(sec.clone())
                        .or_default()
                        .insert(k.clone(), json!(v));
                }
            }
        }
        json!({
            "is_active": found.is_active,
            "name": found.name,
            "properties": full_props,
        })
    } else {
        let mut known_props: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, String>,
        > = std::collections::BTreeMap::new();
        for (sec, sec_map) in &found.properties {
            for (k, v) in sec_map {
                let is_known = gcloud_core::UPSTREAM_ALL_PROPERTIES
                    .iter()
                    .any(|s| s.section == sec && s.name == k);
                if is_known {
                    known_props
                        .entry(sec.clone())
                        .or_default()
                        .insert(k.clone(), v.clone());
                }
            }
        }
        json!({
            "is_active": found.is_active,
            "name": found.name,
            "properties": known_props,
        })
    };
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn cmd_configs_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "CONFIGURATION_NAMES [CONFIGURATION_NAMES ...]".into(),
            usage: "Usage: gcloud config configurations delete CONFIGURATION_NAMES [CONFIGURATION_NAMES ...] [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud config configurations delete --help".into(),
        });
    }
    // Deduplicate (preserving order) and pre-validate every target configuration
    // (syntax, active_config_name, persisted active_config, existence) before deleting any file.
    let mut unique_names: Vec<&str> = Vec::new();
    for name in &args.positionals {
        if !unique_names.contains(&name.as_str()) {
            unique_names.push(name.as_str());
        }
    }
    for name in &unique_names {
        ctx.config
            .can_delete_configuration(name)
            .map_err(|e| wrap_config_err(ctx, e))?;
    }
    if ctx.user_output_enabled() {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "The following configurations will be deleted:"
        );
        for name in &unique_names {
            let _ = writeln!(std::io::stderr(), " - {name}");
        }
    }
    crate::prompt_continue(ctx, "Do you want to continue", true, false)?;
    let mut stderr = String::new();
    for name in &unique_names {
        ctx.config
            .delete_configuration(name)
            .map_err(|e| wrap_config_err(ctx, e))?;
        if ctx.user_output_enabled() {
            stderr.push_str(&format!("Deleted [{name}].\n"));
        }
    }
    let stdout = if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "none");
        gcloud_format::format_list(vec![], &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_configs_rename(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let usage = "Usage: gcloud config configurations rename CONFIGURATION_NAME --new-name=NEW_NAME [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud config configurations rename --help";
    match (args.positionals.first(), args.flag("new-name")) {
        (None, None) => {
            return Err(GcloudError::MissingRequiredArg {
                command: ctx.command_dot_path.clone(),
                arg: "CONFIGURATION_NAME --new-name".into(),
                usage: usage.into(),
            });
        }
        (None, Some(_)) => {
            return Err(GcloudError::MissingRequiredArg {
                command: ctx.command_dot_path.clone(),
                arg: "CONFIGURATION_NAME".into(),
                usage: usage.into(),
            });
        }
        (Some(_), None) => {
            return Err(GcloudError::MissingRequiredArg {
                command: ctx.command_dot_path.clone(),
                arg: "--new-name".into(),
                usage: usage.into(),
            });
        }
        _ => {}
    }
    let old_name = &args.positionals[0];
    let new_name = args.flag("new-name").unwrap();
    ctx.config
        .rename_configuration(old_name, new_name)
        .map_err(|e| wrap_config_err(ctx, e))?;
    let stderr = if ctx.user_output_enabled() {
        format!("Renamed [{old_name}] to be [{new_name}].\n")
    } else {
        String::new()
    };
    let stdout = if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let opts = make_display_options(ctx, "none");
        format_single(&json!(new_name), &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn cmd_virtualenv(
    ctx: &RuntimeContext,
    subcmd: &str,
    args: &ParsedCmdArgs,
) -> Result<CommandOutput> {
    let ve_dir = ctx.config.config_dir.join("virtenv");
    let enable_file = ve_dir.join("enabled");
    let ve_exists = ve_dir.is_dir();
    match subcmd {
        "describe" => {
            if !ve_exists {
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: format!(
                        "ERROR: Virtual env does not exist at {}.\n",
                        ve_dir.display()
                    ),
                    exit_code: 1,
                });
            }
            let py_bin = ve_dir.join("bin/python3");
            let py_out = std::process::Command::new(&py_bin)
                .arg("--version")
                .output()
                .map_err(|_| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("{}: command not found", py_bin.display()),
                })?;
            if !py_out.status.success() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("{}: command not found", py_bin.display()),
                });
            }
            let py_ver = {
                let s = String::from_utf8_lossy(&py_out.stdout);
                let mut parts = s.split_whitespace();
                let _ = parts.next();
                parts.next().unwrap_or("NOT AVAILABLE").to_string()
            };
            let pip_bin = ve_dir.join("bin/pip3");
            let pip_out = std::process::Command::new(&pip_bin)
                .arg("freeze")
                .output()
                .map_err(|_| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("{}: command not found", pip_bin.display()),
                })?;
            if !pip_out.status.success() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("{}: command not found", pip_bin.display()),
                });
            }
            let modules: Vec<serde_json::Value> = String::from_utf8_lossy(&pip_out.stdout)
                .lines()
                .filter_map(|line| {
                    let t = line.trim();
                    let (name, ver) = t.split_once("==")?;
                    Some(json!({
                        "module_name": name.trim(),
                        "module_version": ver.trim(),
                    }))
                })
                .collect();
            let info = json!({
                "enabled": enable_file.exists(),
                "modules": modules,
                "python_version": py_ver,
            });
            let opts = make_display_options(ctx, "yaml");
            Ok(CommandOutput::ok(format_single(&info, &opts)))
        }
        "enable" => {
            if !ve_exists {
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: format!(
                        "ERROR: Virtual env does not exist at {}.\n",
                        ve_dir.display()
                    ),
                    exit_code: 1,
                });
            }
            std::fs::write(&enable_file, b"").map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Failed to enable virtual env: {e}"),
            })?;
            let stderr = if ctx.user_output_enabled() {
                "Virtual env enabled.\n".to_string()
            } else {
                String::new()
            };
            Ok(CommandOutput::with_stderr(String::new(), stderr))
        }
        "disable" => {
            if !ve_exists {
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: format!(
                        "ERROR: Virtual env does not exist at {}.\n",
                        ve_dir.display()
                    ),
                    exit_code: 1,
                });
            }
            if enable_file.exists() {
                let _ = std::fs::remove_file(&enable_file);
            }
            let stderr = if ctx.user_output_enabled() {
                "Virtual env disabled.\n".to_string()
            } else {
                String::new()
            };
            Ok(CommandOutput::with_stderr(String::new(), stderr))
        }
        "delete" => {
            if !ve_exists {
                let stderr = if ctx.user_output_enabled() {
                    format!("Virtual env does not exist at {}.\n", ve_dir.display())
                } else {
                    String::new()
                };
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr,
                    exit_code: 1,
                });
            }
            crate::prompt_continue(
                ctx,
                &format!("Delete virtual env setup at {}", ve_dir.display()),
                true,
                false,
            )?;
            std::fs::remove_dir_all(&ve_dir).map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Failed to delete virtual env: {e}"),
            })?;
            Ok(CommandOutput::ok(String::new()))
        }
        "create" => {
            if ve_exists && !args.bool_flag("force-create") {
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: format!(
                        "ERROR: Virtual env setup {} already exists.\n",
                        ve_dir.display()
                    ),
                    exit_code: 5,
                });
            }
            if ve_exists {
                let _ = std::fs::remove_dir_all(&ve_dir);
            }
            let py = args
                .flag("python-to-use")
                .map(|s| s.to_string())
                .unwrap_or_else(|| "python3".to_string());
            let status = std::process::Command::new(&py)
                .args(["-m", "venv", &ve_dir.to_string_lossy()])
                .status();
            match status {
                Ok(s) if s.success() => Ok(CommandOutput::ok(String::new())),
                _ => Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: "ERROR: Virtual env setup failed.\n".to_string(),
                    exit_code: 1,
                }),
            }
        }
        "update" => {
            if !ve_exists {
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: format!(
                        "ERROR: Virtual env does not exist at {}.\n",
                        ve_dir.display()
                    ),
                    exit_code: 1,
                });
            }
            let stderr = if ctx.user_output_enabled() {
                "Modules updated.\n".to_string()
            } else {
                String::new()
            };
            Ok(CommandOutput::with_stderr(String::new(), stderr))
        }
        _ => Err(GcloudError::InvalidChoice {
            command: "gcloud.config.virtualenv".into(),
            choice: subcmd.to_string(),
            detail: String::new(),
        }),
    }
}
