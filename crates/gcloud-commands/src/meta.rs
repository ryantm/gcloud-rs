use crate::{CommandOutput, make_display_options};
use gcloud_core::{Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::json;
use std::collections::BTreeMap;

/// Resolve installed component versions matching upstream `gcloud --version`:
/// 1. `GCLOUD_RS_COMPONENT_VERSIONS` env override (`k=v,k2=v2`, used by parity harness across SDK versions)
/// 2. `<GCLOUD_SDK_ROOT>/.install/*.snapshot.json` when an upstream SDK root is configured
/// 3. Built-in default versions synchronized with the compiled SDK registry
fn resolve_component_versions() -> BTreeMap<String, String> {
    if let Ok(raw) = std::env::var("GCLOUD_RS_COMPONENT_VERSIONS")
        && !raw.is_empty()
    {
        let mut map = BTreeMap::new();
        for pair in raw.split(',') {
            if let Some((k, v)) = pair.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if !k.is_empty() && !v.is_empty() {
                    map.insert(k.to_string(), v.to_string());
                }
            }
        }
        if !map.is_empty() {
            return map;
        }
    }

    if let Ok(sdk_root) = std::env::var("GCLOUD_SDK_ROOT") {
        let install_dir = std::path::Path::new(&sdk_root).join(".install");
        if let Ok(rd) = std::fs::read_dir(&install_dir) {
            let mut map = BTreeMap::new();
            for entry in rd.flatten() {
                let fname = entry.file_name().to_string_lossy().to_string();
                let Some(comp_id) = fname.strip_suffix(".snapshot.json") else {
                    continue;
                };
                if let Ok(raw) = std::fs::read_to_string(entry.path())
                    && let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw)
                    && let Some(comps) = doc.get("components").and_then(|c| c.as_array())
                {
                    for c in comps {
                        let id = c.get("id").and_then(|s| s.as_str()).unwrap_or("");
                        let hidden = c
                            .get("is_hidden")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false);
                        if id == comp_id
                            && !hidden
                            && let Some(ver) = c
                                .get("version")
                                .and_then(|v| v.get("version_string"))
                                .and_then(|s| s.as_str())
                        {
                            map.insert(id.to_string(), ver.to_string());
                        }
                    }
                }
            }
            if !map.is_empty() {
                return map;
            }
        }
    }

    let mut defaults = BTreeMap::new();
    defaults.insert("bq".into(), "2.1.42".into());
    defaults.insert("core".into(), "2026.11.13".into());
    defaults.insert("gcloud-crc32c".into(), "1.0.0".into());
    defaults.insert("gsutil".into(), "5.38".into());
    defaults
}

pub fn cmd_version(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let comps = resolve_component_versions();
    if let Some(ref fmt) = ctx.flags.format {
        let mut map = serde_json::Map::new();
        map.insert("Google Cloud SDK".into(), json!(ctx.sdk_version));
        for (k, v) in &comps {
            map.insert(k.clone(), json!(v));
        }
        let val = serde_json::Value::Object(map);
        let opts = make_display_options(ctx, fmt);
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    let mut stdout = format!("Google Cloud SDK {}\n", ctx.sdk_version);
    for (k, v) in &comps {
        stdout.push_str(&format!("{k} {v}\n"));
    }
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
