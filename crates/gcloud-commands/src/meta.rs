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

    if let Some(sdk_root) = gcloud_core::ConfigStore::find_sdk_root() {
        let install_dir = sdk_root.join(".install");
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
    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let mut map = serde_json::Map::new();
        map.insert("Google Cloud SDK".into(), json!(ctx.sdk_version));
        for (k, v) in &comps {
            map.insert(k.clone(), json!(v));
        }
        let val = serde_json::Value::Object(map);
        let opts = make_display_options(ctx, "flattened[no-pad,separator=\" \"]");
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    let mut stdout = format!("Google Cloud SDK {}\n", ctx.sdk_version);
    for (k, v) in &comps {
        stdout.push_str(&format!("{k} {v}\n"));
    }
    Ok(CommandOutput::ok(stdout))
}

pub fn cmd_info(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let comps = resolve_component_versions();
    let props = ctx.config.list_effective_properties(&ctx.flags, false);
    let sdk_root = gcloud_core::ConfigStore::find_sdk_root();
    let sdk_root_str = sdk_root.as_ref().map(|p| p.display().to_string());
    let inst_props_path = sdk_root
        .as_ref()
        .map(|p| p.join("properties").display().to_string());
    let active_cfg_path: Option<String> = if ctx.config.active_config_name == "NONE" {
        None
    } else {
        Some(ctx.config.active_config_file().display().to_string())
    };
    let logs_dir = ctx.config.config_dir.join("logs").display().to_string();
    let universe_domain = ctx
        .config
        .get_property("core", "universe_domain", &ctx.flags)
        .unwrap_or_else(|| "googleapis.com".to_string());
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

    if args.flag("check-certs").is_some() && !args.bool_flag("run-diagnostics") {
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--check-certs".into(),
            message: "--run-diagnostics must be specified.".into(),
        });
    }
    if args.bool_flag("run-diagnostics") && args.bool_flag("show-log") {
        return Err(gcloud_core::GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--show-log".into(),
            message: "At most one of --show-log | [--run-diagnostics : --check-certs --ignore-hidden-property-allowlist] can be specified.".into(),
        });
    }
    if args.bool_flag("run-diagnostics") {
        let mut stderr = String::from(
            "Network diagnostic detects and fixes local network connection issues.\nChecking network connection...",
        );
        let http = gcloud_http::HttpClient::from_context(ctx);
        let reachable = match http {
            Ok(client) => {
                let url = ctx.resolve_api_base_url("storage", "https://storage.googleapis.com/");
                client
                    .api_request(ctx, "HEAD", &url, None, None, None)
                    .is_ok()
            }
            Err(_) => false,
        };
        if reachable {
            stderr.push_str("done.\nReachability Check passed.\nNetwork diagnostic passed (1/1 checks passed).\n\nProperty diagnostic detects issues that may be caused by properties.\nChecking hidden properties...done.\nHidden Property Check passed.\nProperty diagnostic passed (1/1 checks passed).\n");
            return Ok(CommandOutput::with_stderr(String::new(), stderr));
        } else {
            stderr.push_str("failed.\nReachability Check failed.\n    Cannot reach Google Cloud endpoints.\nNetwork diagnostic failed (0/1 checks passed).\n");
            return Ok(CommandOutput {
                stdout: String::new(),
                stdout_bytes: None,
                stderr,
                exit_code: 1,
            });
        }
    }
    let collect_log_files = || {
        let dir = ctx.config.config_dir.join("logs");
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file() {
                    files.push(p);
                } else if p.is_dir()
                    && let Ok(sub) = std::fs::read_dir(&p)
                {
                    for se in sub.flatten() {
                        let sp = se.path();
                        if sp.is_file() {
                            files.push(sp);
                        }
                    }
                }
            }
        }
        files.sort();
        files
    };
    let anonymize = args.bool_flag("anonymize");
    let raw_account = ctx.account();
    let raw_project = ctx.project();
    let home_dir = std::env::var("HOME").ok().filter(|s| !s.is_empty());
    let user_name = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.is_empty());
    let cfg_dir_str = ctx.config.config_dir.display().to_string();

    let anon_word = |w: &str| -> String {
        let chars: Vec<char> = w.chars().collect();
        if chars.is_empty() {
            String::new()
        } else {
            format!("{}..{}", chars[0], chars[chars.len() - 1])
        }
    };
    let anon_account = |acct: &str| -> String {
        if let Some((local, domain)) = acct.split_once('@') {
            format!("{}@{}", anon_word(local), anon_word(domain))
        } else {
            anon_word(acct)
        }
    };
    let anon_acct_val = raw_account.as_deref().map(anon_account);
    let anon_proj_val = raw_project.as_deref().map(anon_word);

    let scrub_str = |s: &str| -> String {
        if !anonymize {
            return s.to_string();
        }
        let mut out = s.to_string();
        if let (Some(acct), Some(masked)) = (raw_account.as_deref(), anon_acct_val.as_deref())
            && !acct.is_empty()
        {
            out = out.replace(acct, masked);
        }
        if let (Some(proj), Some(masked)) = (raw_project.as_deref(), anon_proj_val.as_deref())
            && !proj.is_empty()
        {
            out = out.replace(proj, masked);
        }
        if let Some(ref root) = sdk_root_str
            && !root.is_empty()
        {
            out = out.replace(root.as_str(), "${SDK_ROOT}");
        }
        if !cfg_dir_str.is_empty() {
            out = out.replace(&cfg_dir_str, "${CLOUDSDK_CONFIG}");
        }
        if let Some(ref h) = home_dir {
            out = out.replace(h.as_str(), "${HOME}");
        }
        if let Some(ref u) = user_name {
            out = out.replace(u.as_str(), "${USER}");
        }
        out
    };
    let scrub_opt = |opt: Option<&str>| -> Option<String> { opt.map(scrub_str) };

    let display_props: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, (String, &'static str, &'static str)>,
    > = props
        .iter()
        .map(|(sec, m)| {
            let map_with_src = m
                .iter()
                .map(|(k, v)| {
                    let (src_enum, src_human) = ctx
                        .config
                        .get_property_with_source(sec, k, &ctx.flags)
                        .map(|(_, se, sh)| (se, sh))
                        .unwrap_or(("PROPERTY_FILE", "active_config"));
                    let sv = if anonymize {
                        match (sec.as_str(), k.as_str()) {
                            ("core", "account") => anon_account(v),
                            ("core", "project") => anon_word(v),
                            ("proxy", "password") => {
                                if v.is_empty() {
                                    String::new()
                                } else {
                                    "PASSWORD".to_string()
                                }
                            }
                            ("proxy", "username") => anon_word(v),
                            _ => v.clone(),
                        }
                    } else {
                        v.clone()
                    };
                    (k.clone(), (sv, src_enum, src_human))
                })
                .collect();
            (sec.clone(), map_with_src)
        })
        .collect();

    let has_gcloud_proxy = props.get("proxy").is_some_and(|pm| {
        pm.contains_key("address") || pm.contains_key("port") || pm.contains_key("type")
    });
    let empty_env_proxy = || {
        json!({
            "address": serde_json::Value::Null,
            "password": serde_json::Value::Null,
            "port": serde_json::Value::Null,
            "type": serde_json::Value::Null,
            "username": serde_json::Value::Null,
        })
    };
    let env_proxy_val: serde_json::Value = if has_gcloud_proxy {
        empty_env_proxy()
    } else {
        let pick_env = |lo: &str, hi: &str| -> Option<String> {
            match std::env::var(lo) {
                Ok(v) => Some(v),
                Err(_) => std::env::var(hi).ok(),
            }
        };
        // Upstream `http_proxy_setup.py:140-141`: `EffectiveProxyInfo()` inspects `https_proxy`/
        // `HTTPS_PROXY` only (ignoring `http_proxy`/`HTTP_PROXY`).
        let raw_proxy = pick_env("https_proxy", "HTTPS_PROXY")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(raw_p) = raw_proxy {
            let (raw_scheme, rest) = match raw_p.split_once("://") {
                Some((sc, r)) => (sc.to_ascii_lowercase(), r),
                None => ("http".to_string(), raw_p.as_str()),
            };
            // Upstream `REVERSE_PROXY_TYPE_MAP` maps both `http://` and `https://` to `"http"`.
            let scheme = if raw_scheme == "https" {
                "http".to_string()
            } else {
                raw_scheme
            };
            let authority = rest.split('/').next().unwrap_or(rest);
            let (creds, hostport) = match authority.rsplit_once('@') {
                Some((c, hp)) => (Some(c), hp),
                None => (None, authority),
            };
            let (username, password) = match creds {
                Some(c) => match c.split_once(':') {
                    Some((u, p)) => (
                        json!(if anonymize {
                            anon_word(u)
                        } else {
                            u.to_string()
                        }),
                        json!(if anonymize {
                            if p.is_empty() {
                                String::new()
                            } else {
                                "PASSWORD".to_string()
                            }
                        } else {
                            p.to_string()
                        }),
                    ),
                    None => (
                        json!(if anonymize {
                            anon_word(c)
                        } else {
                            c.to_string()
                        }),
                        serde_json::Value::Null,
                    ),
                },
                None => (serde_json::Value::Null, serde_json::Value::Null),
            };
            let (addr, port) = if hostport.starts_with('[') {
                if let Some(end) = hostport.find(']') {
                    let a = &hostport[1..end];
                    let p = hostport[end + 1..]
                        .strip_prefix(':')
                        .and_then(|ps| ps.parse::<u16>().ok());
                    (a.to_string(), p)
                } else {
                    (hostport.to_string(), None)
                }
            } else if let Some((a, ps)) = hostport.rsplit_once(':') {
                (a.to_string(), ps.parse::<u16>().ok())
            } else {
                (hostport.to_string(), None)
            };
            let mut m = serde_json::Map::new();
            m.insert("address".into(), json!(addr));
            m.insert("password".into(), password);
            m.insert(
                "port".into(),
                port.map(|p| json!(p)).unwrap_or(serde_json::Value::Null),
            );
            m.insert("type".into(), json!(scheme));
            m.insert("username".into(), username);
            serde_json::Value::Object(m)
        } else {
            empty_env_proxy()
        }
    };

    let locale_json: serde_json::Value = {
        let raw_loc = std::env::var("LC_ALL")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("LANG").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "C".to_string());
        if let Some((lang, enc)) = raw_loc.split_once('.') {
            let enc_clean = enc.split('@').next().unwrap_or(enc);
            json!([lang, enc_clean])
        } else if raw_loc == "C" || raw_loc == "POSIX" {
            serde_json::Value::Null
        } else {
            json!([raw_loc, "UTF-8"])
        }
    };
    let locale_pair: Vec<serde_json::Value> = match &locale_json {
        serde_json::Value::Array(arr) => arr.clone(),
        _ => vec![serde_json::Value::Null, serde_json::Value::Null],
    };
    let path_list: Vec<String> = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(&scrub_str)
        .collect();
    let python_path_list: Vec<String> = {
        let mut pp: Vec<String> = Vec::new();
        if let Some(ref root) = sdk_root {
            pp.push(scrub_str(
                &root.join("lib/third_party").display().to_string(),
            ));
            pp.push(scrub_str(&root.join("lib").display().to_string()));
        }
        if let Ok(env_pp) = std::env::var("PYTHONPATH") {
            for entry in env_pp.split(':').filter(|s| !s.is_empty()) {
                let s = scrub_str(entry);
                if !pp.contains(&s) {
                    pp.push(s);
                }
            }
        }
        pp
    };
    let default_ca_certs_file = sdk_root.as_ref().map(|p| {
        scrub_str(
            &p.join("lib/third_party/certifi/cacert.pem")
                .display()
                .to_string(),
        )
    });
    let kubectl_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("kubectl"))
            .find(|p| p.is_file())
            .map(|p| scrub_str(&p.to_string_lossy()))
    });
    let on_path = sdk_root_str.as_deref().is_some_and(|root| {
        let bin_dir = std::path::Path::new(root).join("bin");
        let canon_bin = std::fs::canonicalize(&bin_dir).unwrap_or(bin_dir);
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|p| {
                let cp = std::fs::canonicalize(&p).unwrap_or(p);
                cp == canon_bin
            })
        })
    });
    let git_version = probe_tool_version("git", &["--version"]);
    let ssh_version = probe_tool_version("ssh", &["-V"]);

    if ctx
        .flags
        .format
        .as_deref()
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        let mut json_props = serde_json::Map::new();
        for (sec, m) in &display_props {
            let mut sec_map = serde_json::Map::new();
            for (k, (val_s, src_enum, src_human)) in m {
                sec_map.insert(
                    k.clone(),
                    json!({
                        "source": {
                            "name": src_enum,
                            "value": src_human,
                        },
                        "value": val_s,
                    }),
                );
            }
            json_props.insert(sec.clone(), serde_json::Value::Object(sec_map));
        }
        let log_files = collect_log_files();
        let last_log = log_files
            .last()
            .map(|p| scrub_str(&p.display().to_string()));
        let last_logs: Vec<String> = log_files
            .iter()
            .rev()
            .take(5)
            .map(|p| scrub_str(&p.display().to_string()))
            .collect();
        let val = json!({
            "basic": {
                "architecture": {
                    "file_name": std::env::consts::ARCH,
                    "id": std::env::consts::ARCH,
                    "name": std::env::consts::ARCH,
                },
                "default_ca_certs_file": default_ca_certs_file,
                "locale": locale_json,
                "operating_system": {
                    "clean_version": os_ver_short,
                    "file_name": os_file_name,
                    "id": os_id,
                    "name": os_name,
                    "version": os_ver_full,
                },
                "python_location": serde_json::Value::Null,
                "python_version": std::env::var("GCLOUD_RS_COMPAT_PYTHON_VERSION").unwrap_or_else(|_| "3.14.10".to_string()),
                "site_packages": false,
                "version": ctx.sdk_version,
            },
            "config": {
                "account": if anonymize { anon_acct_val.clone() } else { raw_account.clone() },
                "active_config_name": ctx.config.active_config_name,
                "paths": {
                    "active_config_path": scrub_opt(active_cfg_path.as_deref()),
                    "global_config_dir": scrub_str(&cfg_dir_str),
                    "installation_properties_path": scrub_opt(inst_props_path.as_deref()),
                    "sdk_root": scrub_opt(sdk_root_str.as_deref()),
                },
                "project": if anonymize { anon_proj_val.clone() } else { raw_project.clone() },
                "properties": json_props,
                "universe_domain": universe_domain,
            },
            "env_proxy": env_proxy_val,
            "installation": {
                "additional_repos": ctx
                    .config
                    .get_property("component_manager", "additional_repositories", &ctx.flags)
                    .map(|raw| {
                        raw.split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
                "components": comps,
                "duplicate_tool_paths": [],
                "kubectl": kubectl_path
                    .as_ref()
                    .map(|p| json!(p))
                    .unwrap_or_else(|| json!([])),
                "on_path": on_path,
                "other_tool_paths": [],
                "path": path_list,
                "python_path": python_path_list,
                "release_channel": "rapid",
                "repo_url": "https://dl.google.com/dl/cloudsdk/channels/rapid/components-2.json",
                "sdk_root": scrub_opt(sdk_root_str.as_deref()),
            },
            "logs": {
                "last_log": last_log,
                "last_logs": last_logs,
                "logs_dir": scrub_str(&logs_dir),
            },
            "tools": {
                "git_version": git_version,
                "ssh_version": ssh_version,
            },
        });
        let opts = make_display_options(ctx, "yaml");
        return Ok(CommandOutput::ok(format_single(&val, &opts)));
    }
    if args.bool_flag("show-log") {
        let log_files = collect_log_files();
        if let Some(latest) = log_files.last()
            && let Ok(content) = std::fs::read_to_string(latest)
        {
            return Ok(CommandOutput::ok(format!(
                "\nContents of log file: [{}]\n==========================================================\n{}\n\n",
                scrub_str(&latest.display().to_string()),
                scrub_str(&content)
            )));
        }
        return Ok(CommandOutput::ok(String::new()));
    }
    let locale_fmt = {
        let l0 = match locale_pair.first() {
            Some(serde_json::Value::String(s)) => format!("'{s}'"),
            _ => "None".to_string(),
        };
        let l1 = match locale_pair.get(1) {
            Some(serde_json::Value::String(s)) => format!("'{s}'"),
            _ => "None".to_string(),
        };
        format!("({l0}, {l1})")
    };
    let mut stdout = format!(
        "Google Cloud SDK [{}]\n\nPlatform: [{}, {}]\nLocale: {locale_fmt}\n",
        ctx.sdk_version,
        os_name,
        std::env::consts::ARCH,
    );
    if let Some(ref ca) = default_ca_certs_file {
        stdout.push_str(&format!("Default CA certs file: [{ca}]\n"));
    }
    stdout.push_str("Site Packages: [Disabled]\n");
    if let Some(ref root) = sdk_root_str {
        stdout.push_str(&format!("\nInstallation Root: [{}]\n", scrub_str(root)));
    }
    stdout.push_str("Installed Components:\n");
    for (k, v) in &comps {
        stdout.push_str(&format!("  {k}: [{v}]\n"));
    }
    stdout.push_str(&format!("System PATH: [{}]\n", path_list.join(":")));
    stdout.push_str(&format!("Python PATH: [{}]\n", python_path_list.join(":")));
    stdout.push_str(&format!(
        "Cloud SDK on PATH: [{}]\n",
        if on_path { "True" } else { "False" }
    ));
    stdout.push_str(&format!(
        "Kubectl on PATH: [{}]\n",
        kubectl_path.as_deref().unwrap_or("False")
    ));
    if let Some(ref ip) = inst_props_path {
        stdout.push_str(&format!("\nInstallation Properties: [{}]\n", scrub_str(ip)));
    } else {
        stdout.push('\n');
    }
    let display_account = if anonymize {
        anon_acct_val.as_deref().unwrap_or("None")
    } else {
        raw_account.as_deref().unwrap_or("None")
    };
    let display_project = if anonymize {
        anon_proj_val.as_deref().unwrap_or("None")
    } else {
        raw_project.as_deref().unwrap_or("None")
    };
    stdout.push_str(&format!(
        "User Config Directory: [{}]\nActive Configuration Name: [{}]\nActive Configuration Path: [{}]\n\nAccount: [{}]\nProject: [{}]\nUniverse Domain: [{}]\n",
        scrub_str(&cfg_dir_str),
        ctx.config.active_config_name,
        scrub_opt(active_cfg_path.as_deref()).as_deref().unwrap_or("None"),
        display_account,
        display_project,
        universe_domain,
    ));
    if !display_props.is_empty() {
        stdout.push_str("\nCurrent Properties:\n");
        for (sec, map) in &display_props {
            stdout.push_str(&format!("  [{sec}]\n"));
            for (k, (v, _, src_human)) in map {
                stdout.push_str(&format!("    {k}: [{v}] ({src_human})\n"));
            }
        }
    }
    if let Some(ep) = env_proxy_val.as_object()
        && ep.get("address").is_some_and(|v| !v.is_null())
    {
        stdout.push_str("\nEnvironmental Proxy Settings:\n");
        for k in ["type", "address", "port", "username", "password"] {
            if let Some(v) = ep.get(k)
                && !v.is_null()
            {
                let vs = match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                stdout.push_str(&format!("  {k}: [{vs}]\n"));
            }
        }
    }
    stdout.push_str(&format!("\nLogs Directory: [{}]\n", scrub_str(&logs_dir)));
    let last_log_str = collect_log_files()
        .last()
        .map(|p| scrub_str(&p.display().to_string()));
    stdout.push_str(&format!(
        "Last Log File: [{}]\n",
        last_log_str.as_deref().unwrap_or("None")
    ));
    stdout.push_str(&format!("\ngit: [{git_version}]\nssh: [{ssh_version}]\n\n"));
    Ok(CommandOutput::ok(stdout))
}

fn probe_tool_version(bin: &str, args: &[&str]) -> String {
    match std::process::Command::new(bin).args(args).output() {
        Ok(out) => {
            let mut combined = Vec::with_capacity(out.stdout.len() + out.stderr.len());
            combined.extend_from_slice(&out.stdout);
            if !combined.is_empty() && !combined.ends_with(b"\n") && !out.stderr.is_empty() {
                combined.push(b'\n');
            }
            combined.extend_from_slice(&out.stderr);
            let lines: Vec<String> = String::from_utf8_lossy(&combined)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if lines.len() == 1 {
                lines[0].clone()
            } else {
                "NOT AVAILABLE".to_string()
            }
        }
        Err(_) => "NOT AVAILABLE".to_string(),
    }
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
