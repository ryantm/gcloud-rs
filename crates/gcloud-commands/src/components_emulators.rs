use crate::{CommandOutput, make_display_options};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_list;
use gcloud_plugins::catalog::{OFFICIAL_COMPONENTS, find_component, is_native_builtin};
use gcloud_plugins::emulators::{default_emulator_port, start_local_emulator};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

pub fn dispatch_components(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(components_list(ctx, args)?)),
        ["install"] => Ok(Some(components_install(ctx, args)?)),
        ["install-links"] => Ok(Some(components_install_links(args)?)),
        ["remove"] => Ok(Some(components_remove(ctx, args)?)),
        ["update"] => Ok(Some(components_update(ctx)?)),
        ["repositories", "add"] => Ok(Some(components_repositories_add(ctx, args)?)),
        ["repositories", "remove"] => Ok(Some(components_repositories_remove(ctx, args)?)),
        ["repositories", "list"] => {
            let repos: Vec<String> = ctx
                .config
                .get_property("component_manager", "additional_repositories", &ctx.flags)
                .map(|raw| {
                    raw.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if ctx
                .flags
                .format
                .as_deref()
                .map(|s| s.trim())
                .is_some_and(|s| !s.is_empty())
            {
                let items: Vec<Value> = repos.into_iter().map(Value::String).collect();
                let opts = make_display_options(
                    ctx,
                    "table(.:label=REPOSITORY, last_update:label=LAST_UPDATE)",
                );
                Ok(Some(CommandOutput::ok(format_list(items, &opts))))
            } else if repos.is_empty() {
                let stderr = if ctx.user_output_enabled() {
                    "You have no registered component repositories.  To add one, run:\n  $ gcloud components repositories add URL\n\n".to_string()
                } else {
                    String::new()
                };
                Ok(Some(CommandOutput::with_stderr(String::new(), stderr)))
            } else {
                // Upstream `components/repositories/list.py:63-74`: always pass string items
                // through `table(.:label=REPOSITORY, last_update:label=LAST_UPDATE)`.
                let items: Vec<Value> = repos.into_iter().map(Value::String).collect();
                let opts = make_display_options(
                    ctx,
                    "table(.:label=REPOSITORY, last_update:label=LAST_UPDATE)",
                );
                Ok(Some(CommandOutput::ok(format_list(items, &opts))))
            }
        }
        _ => Ok(None),
    }
}

pub fn dispatch_emulators(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        [svc, "env-init"] => {
            if !matches!(
                *svc,
                "pubsub" | "firestore" | "datastore" | "bigtable" | "spanner"
            ) {
                return Err(GcloudError::InvalidChoice {
                    command: ctx.command_dot_path.clone(),
                    choice: (*svc).to_string(),
                    detail: String::new(),
                });
            }
            let port = default_emulator_port(svc);
            let hp = args
                .flag("host-port")
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("localhost:{port}"));
            let data_dir = args
                .flag("data-dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| ctx.config.config_dir.join("emulators").join(svc));
            let env_yaml_path = data_dir.join("env.yaml");
            let uses_env_yaml = matches!(*svc, "pubsub" | "datastore" | "spanner" | "bigtable");
            let env_yaml_map: Option<serde_json::Map<String, Value>> = env_yaml_path
                .is_file()
                .then(|| fs::read_to_string(&env_yaml_path).ok())
                .flatten()
                .and_then(|raw| serde_yaml_ng::from_str::<Value>(&raw).ok())
                .and_then(|v| v.as_object().cloned());
            if uses_env_yaml && env_yaml_map.is_none() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "Unable to find env.yaml in the data_dir [{}]. Please ensure you have started the appropriate emulator.",
                        data_dir.display()
                    ),
                });
            }
            let env_map: serde_json::Map<String, Value> = if let Some(m) = env_yaml_map {
                m
            } else {
                match *svc {
                    "pubsub" => [("PUBSUB_EMULATOR_HOST", hp.clone())]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                    "firestore" => [("FIRESTORE_EMULATOR_HOST", hp.clone())]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                    "datastore" => {
                        let proj = ctx.project().unwrap_or_else(|| "local-project".to_string());
                        [
                            ("DATASTORE_DATASET", proj.clone()),
                            ("DATASTORE_EMULATOR_HOST", hp.clone()),
                            ("DATASTORE_EMULATOR_HOST_PATH", format!("{hp}/datastore")),
                            ("DATASTORE_HOST", format!("http://{hp}")),
                            ("DATASTORE_PROJECT_ID", proj),
                        ]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect()
                    }
                    "bigtable" => [("BIGTABLE_EMULATOR_HOST", hp.clone())]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                    "spanner" => [("SPANNER_EMULATOR_HOST", hp.clone())]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                    _ => [("EMULATOR_HOST", hp.clone())]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                }
            };
            let val = Value::Object(env_map);
            let opts = make_display_options(ctx, "config[export]");
            Ok(Some(CommandOutput::ok(gcloud_format::format_single(
                &val, &opts,
            ))))
        }
        [svc, "env-unset"] => {
            if !matches!(
                *svc,
                "pubsub" | "firestore" | "datastore" | "bigtable" | "spanner"
            ) {
                return Err(GcloudError::InvalidChoice {
                    command: ctx.command_dot_path.clone(),
                    choice: (*svc).to_string(),
                    detail: String::new(),
                });
            }
            let data_dir = args
                .flag("data-dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| ctx.config.config_dir.join("emulators").join(svc));
            let env_yaml_path = data_dir.join("env.yaml");
            let uses_env_yaml = matches!(*svc, "pubsub" | "datastore" | "spanner" | "bigtable");
            let env_yaml_map: Option<serde_json::Map<String, Value>> = env_yaml_path
                .is_file()
                .then(|| fs::read_to_string(&env_yaml_path).ok())
                .flatten()
                .and_then(|raw| serde_yaml_ng::from_str::<Value>(&raw).ok())
                .and_then(|v| v.as_object().cloned());
            if uses_env_yaml && env_yaml_map.is_none() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "Unable to find env.yaml in the data_dir [{}]. Please ensure you have started the appropriate emulator.",
                        data_dir.display()
                    ),
                });
            }
            let default_vars: &[&str] = match *svc {
                "pubsub" => &["PUBSUB_EMULATOR_HOST"],
                "firestore" => &["FIRESTORE_EMULATOR_HOST"],
                "datastore" => &[
                    "DATASTORE_DATASET",
                    "DATASTORE_EMULATOR_HOST",
                    "DATASTORE_EMULATOR_HOST_PATH",
                    "DATASTORE_HOST",
                    "DATASTORE_PROJECT_ID",
                ],
                "bigtable" => &["BIGTABLE_EMULATOR_HOST"],
                "spanner" => &["SPANNER_EMULATOR_HOST"],
                _ => &[],
            };
            let map: serde_json::Map<String, Value> = if let Some(m) = env_yaml_map {
                m
            } else {
                let mut m = serde_json::Map::new();
                for v in default_vars {
                    m.insert((*v).to_string(), Value::Null);
                }
                m
            };
            let val = Value::Object(map);
            let opts = make_display_options(ctx, "config[unset]");
            Ok(Some(CommandOutput::ok(gcloud_format::format_single(
                &val, &opts,
            ))))
        }
        [svc, "start"] => {
            if !matches!(
                *svc,
                "pubsub" | "firestore" | "datastore" | "bigtable" | "spanner"
            ) {
                return Err(GcloudError::InvalidChoice {
                    command: ctx.command_dot_path.clone(),
                    choice: (*svc).to_string(),
                    detail: String::new(),
                });
            }
            let port = default_emulator_port(svc);
            let hp = args
                .flag("host-port")
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("127.0.0.1:{port}"));
            start_local_emulator(svc, &hp)?;
            Ok(Some(CommandOutput::ok(String::new())))
        }
        _ => Ok(None),
    }
}

fn installed_plugins_file(ctx: &RuntimeContext) -> PathBuf {
    ctx.config.config_dir.join("installed_components.json")
}

fn load_installed_extras(ctx: &RuntimeContext) -> BTreeSet<String> {
    let p = installed_plugins_file(ctx);
    fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeSet<String>>(&s).ok())
        .unwrap_or_default()
}

fn save_installed_extras(ctx: &RuntimeContext, set: &BTreeSet<String>) -> Result<()> {
    let p = installed_plugins_file(ctx);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(p, serde_json::to_string_pretty(set).unwrap_or_default())?;
    Ok(())
}

fn components_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let extras = load_installed_extras(ctx);
    let only_local = args.bool_flag("only-local-state");
    let show_versions = args.bool_flag("show-versions");
    let show_platform = args.bool_flag("show-platform");

    let os_name = match std::env::consts::OS {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    };
    let os_id = match std::env::consts::OS {
        "linux" => "LINUX",
        "macos" => "MACOSX",
        "windows" => "WINDOWS",
        other => other,
    };
    let os_file_name = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "windows",
        other => other,
    };

    let os_ver_full = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let os_ver_short = os_ver_full
        .split('-')
        .next()
        .unwrap_or(&os_ver_full)
        .to_string();

    // Load real per-component versions from `<sdk_root>/.install/*.snapshot.json` when present
    let mut snapshot_versions: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    if let Some(sdk_root) = gcloud_core::ConfigStore::find_sdk_root() {
        let install_dir = sdk_root.join(".install");
        if let Ok(entries) = fs::read_dir(&install_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".snapshot.json"))
                    && let Ok(raw) = fs::read_to_string(&p)
                    && let Ok(v) = serde_json::from_str::<Value>(&raw)
                    && let Some(arr) = v.get("components").and_then(|c| c.as_array())
                {
                    for item in arr {
                        if let Some(id) = item.get("id").and_then(|x| x.as_str())
                            && let Some(ver) = item
                                .get("version")
                                .and_then(|vo| vo.get("version_string"))
                                .and_then(|x| x.as_str())
                        {
                            snapshot_versions.insert(id.to_string(), ver.to_string());
                        }
                    }
                }
            }
        }
    }

    let mut sorted_comps: Vec<_> = OFFICIAL_COMPONENTS
        .iter()
        .filter(|c| !only_local || is_native_builtin(c.id) || extras.contains(c.id))
        .collect();
    sorted_comps.sort_by(|a, b| a.display_name.cmp(b.display_name).then(a.id.cmp(b.id)));
    let items: Vec<Value> = sorted_comps
        .into_iter()
        .map(|c| {
            let installed = is_native_builtin(c.id) || extras.contains(c.id);
            let status = if installed {
                "Installed"
            } else {
                "Not Installed"
            };
            let builtin_ver = match c.id {
                "bq" => "2.1.42",
                "core" => "2026.11.13",
                "gcloud-crc32c" => "1.0.0",
                "gsutil" => "5.38",
                _ => ctx.sdk_version.as_str(),
            };
            let resolved_ver = snapshot_versions
                .get(c.id)
                .map(|s| s.as_str())
                .unwrap_or(builtin_ver);
            let current_ver: Value = if installed {
                json!(resolved_ver)
            } else {
                Value::Null
            };
            let mut obj = serde_json::Map::new();
            obj.insert("current_version_string".into(), current_ver);
            obj.insert("gdu_only".into(), json!(false));
            obj.insert("id".into(), json!(c.id));
            obj.insert("is_configuration".into(), json!(false));
            obj.insert("is_hidden".into(), json!(false));
            if !only_local {
                obj.insert("latest_version_string".into(), json!(resolved_ver));
            }
            obj.insert("name".into(), json!(c.display_name));
            obj.insert(
                "platform".into(),
                json!({
                    "architecture": {
                        "file_name": std::env::consts::ARCH,
                        "id": std::env::consts::ARCH,
                        "name": std::env::consts::ARCH,
                    },
                    "operating_system": {
                        "clean_version": os_ver_short,
                        "file_name": os_file_name,
                        "id": os_id,
                        "name": os_name,
                        "version": os_ver_full,
                    }
                }),
            );
            obj.insert("platform_required".into(), json!(false));
            obj.insert("size".into(), Value::Null);
            if !only_local {
                obj.insert("state".into(), json!({ "name": status }));
            }
            Value::Object(obj)
        })
        .collect();

    let mut cols: Vec<&str> = Vec::new();
    if !only_local {
        cols.push("state.name:label=Status");
    }
    cols.push("name:label=Name");
    if show_versions {
        cols.push("current_version_string:align=right:label=Installed");
        cols.push("latest_version_string:align=right:label=Latest");
    }
    cols.push("id:label=ID");
    cols.push("size.size(zero=\"\",min=1048576):align=right:label=Size");
    if show_platform {
        cols.push("platform.architecture.id:label=ARCHITECTURE");
        cols.push("platform.operating_system.id:label=OPERATING_SYSTEM");
    }
    let table_fmt = format!("table[box,title='Components']({})", cols.join(", "));
    let opts = make_display_options(ctx, &table_fmt);
    let stdout = format_list(items, &opts);
    let stderr = if ctx.user_output_enabled() {
        if only_local {
            if ctx.flags.format.is_none() {
                if stdout.is_empty() {
                    format!(
                        "\nYour current Google Cloud CLI version is: {}\nNo updates.\n\nTo install or remove components at your current Google Cloud CLI version [{}], run:\n  $ gcloud components install COMPONENT_ID\n  $ gcloud components remove COMPONENT_ID\n\nTo update your Google Cloud CLI installation to the latest version, run:\n  $ gcloud components update\n\n",
                        ctx.sdk_version, ctx.sdk_version
                    )
                } else {
                    format!(
                        "\nYour current Google Cloud CLI version is: {}\nTo install or remove components at your current Google Cloud CLI version [{}], run:\n  $ gcloud components install COMPONENT_ID\n  $ gcloud components remove COMPONENT_ID\n\nTo update your Google Cloud CLI installation to the latest version, run:\n  $ gcloud components update\n\n",
                        ctx.sdk_version, ctx.sdk_version
                    )
                }
            } else {
                format!(
                    "\nYour current Google Cloud CLI version is: {}\n",
                    ctx.sdk_version
                )
            }
        } else if ctx.flags.format.is_none() {
            format!(
                "\nYour current Google Cloud CLI version is: {}\nThe latest available version is: {}\n\nTo install or remove components at your current Google Cloud CLI version [{}], run:\n  $ gcloud components install COMPONENT_ID\n  $ gcloud components remove COMPONENT_ID\n\nTo update your Google Cloud CLI installation to the latest version [{}], run:\n  $ gcloud components update\n\n",
                ctx.sdk_version, ctx.sdk_version, ctx.sdk_version, ctx.sdk_version
            )
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn components_install(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "COMPONENT-IDS [COMPONENT-IDS ...]".into(),
            usage: "Usage: gcloud components install COMPONENT-IDS [COMPONENT-IDS ...] [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud components install --help".into(),
        });
    }
    let mut extras = load_installed_extras(ctx);
    let mut stderr = String::new();
    for id in &args.positionals {
        if let Some(spec) = find_component(id) {
            if is_native_builtin(spec.id) {
                stderr.push_str(&format!(
                    "Component [{}] ({}) is already natively built into gcloud-rs.\n",
                    spec.id, spec.display_name
                ));
            } else {
                extras.insert(spec.id.to_string());
                stderr.push_str(&format!(
                    "Registered component [{}] ({}).\n",
                    spec.id, spec.display_name
                ));
            }
        } else {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "The following components are unknown [{id}]. Run `gcloud components list` to see all 38 official components."
                ),
            });
        }
    }
    save_installed_extras(ctx, &extras)?;
    if !ctx.user_output_enabled() {
        stderr.clear();
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn components_remove(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "COMPONENT_ID [COMPONENT_ID ...]".into(),
            usage: "Usage: gcloud components remove COMPONENT_ID [COMPONENT_ID ...] [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud components remove --help".into(),
        });
    }
    let mut extras = load_installed_extras(ctx);
    let mut stderr = String::new();
    let mut changed = false;
    let mut unique_ids: Vec<&str> = Vec::new();
    for id in &args.positionals {
        if !unique_ids.contains(&id.as_str()) {
            unique_ids.push(id.as_str());
        }
    }
    for id in &unique_ids {
        if find_component(id).is_none() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "The following components are unknown [{id}]. Run `gcloud components list` to see all 38 official components."
                ),
            });
        }
        if !extras.contains(*id) && !is_native_builtin(id) {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Component [{id}] is not currently installed."),
            });
        }
    }
    for id in unique_ids {
        if extras.remove(id) {
            changed = true;
            stderr.push_str(&format!("Removed component [{id}].\n"));
        } else if is_native_builtin(id) {
            stderr.push_str(&format!(
                "Component [{id}] is natively built into gcloud-rs and cannot be removed.\n"
            ));
        }
    }
    if changed {
        save_installed_extras(ctx, &extras)?;
    }
    if !ctx.user_output_enabled() {
        stderr.clear();
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn components_update(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let stderr = if ctx.user_output_enabled() {
        format!(
            "All gcloud-rs components are up to date (SDK {}, gcloud-rs {}).\n",
            ctx.sdk_version,
            env!("CARGO_PKG_VERSION")
        )
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn components_install_links(args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let exe = std::env::current_exe().map_err(|e| {
        GcloudError::Message(format!("Failed to locate current gcloud executable: {e}"))
    })?;
    let dest = args
        .flag("dir")
        .map(PathBuf::from)
        .or_else(|| exe.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let links = gcloud_plugins::install_multicall_links(&exe, &dest).map_err(|e| {
        GcloudError::Message(format!(
            "Failed to install multicall symlinks in {}: {e}",
            dest.display()
        ))
    })?;
    let mut out = String::new();
    for l in &links {
        out.push_str(&format!("{} -> {}\n", l.display(), exe.display()));
    }
    Ok(CommandOutput::with_stderr(
        out,
        format!(
            "Installed {} multicall plugin symlinks in {}.\n",
            links.len(),
            dest.display()
        ),
    ))
}

fn read_registered_repositories(ctx: &RuntimeContext) -> Vec<String> {
    ctx.config
        .get_property("component_manager", "additional_repositories", &ctx.flags)
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn components_repositories_add(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<CommandOutput> {
    if args.positionals.is_empty() {
        return Err(GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "URL [URL ...]".into(),
            usage: "Usage: gcloud components repositories add URL [URL ...] [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud components repositories add --help".into(),
        });
    }
    let client = gcloud_http::HttpClient::from_context(ctx)?;
    for repo in &args.positionals {
        let valid_url = repo.starts_with("http://") || repo.starts_with("https://");
        let fetched = if valid_url {
            client
                .execute(&gcloud_http::HttpRequest {
                    method: "GET".into(),
                    url: repo.clone(),
                    headers: indexmap::IndexMap::new(),
                    body: Vec::new(),
                })
                .ok()
                .is_some_and(|r| r.is_success() && r.json().is_ok())
        } else {
            false
        };
        if !fetched {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "url".into(),
                message: format!(
                    "The given repository [{repo}] could not be fetched. Check your network settings and ensure that you have entered a valid repository URL."
                ),
            });
        }
    }
    let mut repos = read_registered_repositories(ctx);
    let mut added = Vec::new();
    let mut existing = Vec::new();
    for url in &args.positionals {
        if repos.contains(url) {
            existing.push(url.clone());
        } else {
            repos.push(url.clone());
            added.push(url.clone());
        }
    }
    // Upstream `components/repositories/add.py:81-84`: persist with Scope.INSTALLATION.
    ctx.config
        .set_installation_property(
            "component_manager",
            "additional_repositories",
            &repos.join(","),
        )
        .map_err(|e| match e {
            GcloudError::CommandError { message, .. } => GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message,
            },
            other => other,
        })?;
    let mut stderr = String::new();
    if ctx.user_output_enabled() {
        for url in &added {
            stderr.push_str(&format!("Added repository: [{url}]\n"));
        }
        for url in &existing {
            stderr.push_str(&format!("Repository already added, skipping: [{url}]\n"));
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn components_repositories_remove(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<CommandOutput> {
    let mut repos = read_registered_repositories(ctx);
    let mut removed = Vec::new();
    if args.bool_flag("all") {
        removed.append(&mut repos);
    } else if !args.positionals.is_empty() {
        if repos.is_empty() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "You have no registered repositories.".into(),
            });
        }
        for url in &args.positionals {
            if !repos.contains(url) {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "url".into(),
                    message: format!("URL [{url}] was not a known registered repository."),
                });
            }
        }
        for url in &args.positionals {
            repos.retain(|r| r != url);
            removed.push(url.clone());
        }
    } else {
        if repos.is_empty() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "You have no registered repositories.".into(),
            });
        }
        let stderr = if ctx.user_output_enabled() {
            "No repository was removed.\n".to_string()
        } else {
            String::new()
        };
        return Ok(CommandOutput::with_stderr(String::new(), stderr));
    }
    if !removed.is_empty() {
        // Upstream `components/repositories/remove.py:98-102`: persist with Scope.INSTALLATION.
        let remap = |e: GcloudError| match e {
            GcloudError::CommandError { message, .. } => GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message,
            },
            other => other,
        };
        if repos.is_empty() {
            ctx.config
                .unset_installation_property("component_manager", "additional_repositories")
                .map_err(remap)?;
        } else {
            ctx.config
                .set_installation_property(
                    "component_manager",
                    "additional_repositories",
                    &repos.join(","),
                )
                .map_err(remap)?;
        }
    }
    let mut stderr = String::new();
    if ctx.user_output_enabled() {
        for url in &removed {
            stderr.push_str(&format!("Removed repository: [{url}]\n"));
        }
    }
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}
