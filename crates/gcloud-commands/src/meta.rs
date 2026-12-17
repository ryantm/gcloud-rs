use crate::{CommandOutput, make_display_options};
use gcloud_core::{Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::json;

pub fn cmd_version(ctx: &RuntimeContext) -> Result<CommandOutput> {
    if let Some(ref fmt) = ctx.flags.format {
        let val = json!({
            "Google Cloud SDK": ctx.sdk_version,
            "gcloud-rs": env!("CARGO_PKG_VERSION"),
        });
        let opts = make_display_options(ctx, fmt);
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    let stdout = format!(
        "Google Cloud SDK {}\ngcloud-rs {} (Rust native)\n",
        ctx.sdk_version,
        env!("CARGO_PKG_VERSION")
    );
    Ok(CommandOutput::ok(stdout))
}

pub fn cmd_info(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let props = ctx.config.list_effective_properties(&ctx.flags, false);
    if let Some(ref fmt) = ctx.flags.format {
        let val = json!({
            "basic": {
                "version": ctx.sdk_version,
                "runtime": format!("gcloud-rs {}", env!("CARGO_PKG_VERSION")),
            },
            "config": {
                "account": ctx.account(),
                "project": ctx.project(),
                "active_config_name": ctx.config.active_config_name,
                "paths": {
                    "global_config_dir": ctx.config.config_dir.display().to_string(),
                },
                "properties": props,
            }
        });
        let opts = make_display_options(ctx, fmt);
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    if args.bool_flag("show-log") {
        return Ok(CommandOutput::ok("No log files found.\n".to_string()));
    }
    let stdout = format!(
        "Google Cloud SDK [{}]\n\nPlatform: [{} {}] (gcloud-rs {})\nActive Configuration: [{}]\nConfig Directory: [{}]\nAccount: [{}]\nProject: [{}]\n",
        ctx.sdk_version,
        std::env::consts::OS,
        std::env::consts::ARCH,
        env!("CARGO_PKG_VERSION"),
        ctx.config.active_config_name,
        ctx.config.config_dir.display(),
        ctx.account().as_deref().unwrap_or("None"),
        ctx.project().as_deref().unwrap_or("None"),
    );
    Ok(CommandOutput::ok(stdout))
}

pub fn cmd_topic(_ctx: &RuntimeContext, sub: &[&str]) -> Result<CommandOutput> {
    let text = match sub.first().copied() {
        Some("formats") => {
            "NAME\n    gcloud topic formats - resource formats supplementary help\n\nSUPPORTED FORMATS\n    csv, default, disable, flattened, get, json, list, none, table, text, value, yaml\n"
        }
        Some("filters") => {
            "NAME\n    gcloud topic filters - resource filters supplementary help\n\nOPERATORS\n    =, !=, :, ~, !~, <, <=, >, >=, AND, OR, NOT, -\n"
        }
        Some("projections") => {
            "NAME\n    gcloud topic projections - resource projections supplementary help\n\nTRANSFORMS\n    basename(), date(), encode(), firstof(), iso(), len(), list(), scope(), segment(), slice(), yesno()\n"
        }
        Some("configurations") => {
            "NAME\n    gcloud topic configurations - supplementary help for named configurations\n"
        }
        _ => {
            "NAME\n    gcloud topic - gcloud supplementary help\n\nTOPICS\n    configurations, escaping, filters, formats, projections\n"
        }
    };
    Ok(CommandOutput::ok(text.to_string()))
}
