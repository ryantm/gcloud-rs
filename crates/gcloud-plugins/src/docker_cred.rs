use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use serde_json::{Map, Value, json};
use std::io::Read;

pub const DEFAULT_GCR_REGISTRIES: &[&str] = &[
    "https://asia.gcr.io",
    "https://eu.gcr.io",
    "https://gcr.io",
    "https://marketplace.gcr.io",
    "https://staging-k8s.gcr.io",
    "https://us.gcr.io",
];

/// Exact `ALL_SUPPORTED_REGISTRIES` from Google Cloud SDK 594.0.0 `core/docker/constants.py`.
const ALL_SUPPORTED_REGISTRIES: &[&str] = &[
    "gcr.io",
    "us.gcr.io",
    "eu.gcr.io",
    "asia.gcr.io",
    "staging-k8s.gcr.io",
    "marketplace.gcr.io",
    "l.gcr.io",
    "launcher.gcr.io",
    "k8s.gcr.io",
    "us-mirror.gcr.io",
    "eu-mirror.gcr.io",
    "asia-mirror.gcr.io",
    "mirror.gcr.io",
    "africa-south1-docker.pkg.dev",
    "asia-docker.pkg.dev",
    "asia-east1-docker.pkg.dev",
    "asia-east2-docker.pkg.dev",
    "asia-northeast1-docker.pkg.dev",
    "asia-northeast2-docker.pkg.dev",
    "asia-northeast3-docker.pkg.dev",
    "asia-south1-docker.pkg.dev",
    "asia-south2-docker.pkg.dev",
    "asia-southeast1-docker.pkg.dev",
    "asia-southeast2-docker.pkg.dev",
    "asia-southeast3-docker.pkg.dev",
    "australia-southeast1-docker.pkg.dev",
    "australia-southeast2-docker.pkg.dev",
    "docker.africa-south1.rep.pkg.dev",
    "docker.asia-east1.rep.pkg.dev",
    "docker.asia-east2.rep.pkg.dev",
    "docker.asia-northeast1.rep.pkg.dev",
    "docker.asia-northeast2.rep.pkg.dev",
    "docker.asia-northeast3.rep.pkg.dev",
    "docker.asia-south1.rep.pkg.dev",
    "docker.asia-south2.rep.pkg.dev",
    "docker.asia-southeast1.rep.pkg.dev",
    "docker.asia-southeast2.rep.pkg.dev",
    "docker.australia-southeast1.rep.pkg.dev",
    "docker.australia-southeast2.rep.pkg.dev",
    "docker.europe-central2.rep.pkg.dev",
    "docker.europe-north1.rep.pkg.dev",
    "docker.europe-southwest1.rep.pkg.dev",
    "docker.europe-west1.rep.pkg.dev",
    "docker.europe-west10.rep.pkg.dev",
    "docker.europe-west12.rep.pkg.dev",
    "docker.europe-west2.rep.pkg.dev",
    "docker.europe-west3.rep.pkg.dev",
    "docker.europe-west4.rep.pkg.dev",
    "docker.europe-west6.rep.pkg.dev",
    "docker.europe-west8.rep.pkg.dev",
    "docker.europe-west9.rep.pkg.dev",
    "docker.me-central1.rep.pkg.dev",
    "docker.me-central2.rep.pkg.dev",
    "docker.me-west1.rep.pkg.dev",
    "docker.northamerica-northeast1.rep.pkg.dev",
    "docker.northamerica-northeast2.rep.pkg.dev",
    "docker.southamerica-east1.rep.pkg.dev",
    "docker.southamerica-west1.rep.pkg.dev",
    "docker.us-central1.rep.pkg.dev",
    "docker.us-central2.rep.pkg.dev",
    "docker.us-east1.rep.pkg.dev",
    "docker.us-east4.rep.pkg.dev",
    "docker.us-east5.rep.pkg.dev",
    "docker.us-east7.rep.pkg.dev",
    "docker.us-south1.rep.pkg.dev",
    "docker.us-west1.rep.pkg.dev",
    "docker.us-west2.rep.pkg.dev",
    "docker.us-west3.rep.pkg.dev",
    "docker.us-west4.rep.pkg.dev",
    "europe-central2-docker.pkg.dev",
    "europe-docker.pkg.dev",
    "europe-north1-docker.pkg.dev",
    "europe-north2-docker.pkg.dev",
    "europe-southwest1-docker.pkg.dev",
    "europe-west1-docker.pkg.dev",
    "europe-west10-docker.pkg.dev",
    "europe-west12-docker.pkg.dev",
    "europe-west2-docker.pkg.dev",
    "europe-west3-docker.pkg.dev",
    "europe-west4-docker.pkg.dev",
    "europe-west6-docker.pkg.dev",
    "europe-west8-docker.pkg.dev",
    "europe-west9-docker.pkg.dev",
    "me-central1-docker.pkg.dev",
    "me-central2-docker.pkg.dev",
    "me-west1-docker.pkg.dev",
    "northamerica-northeast1-docker.pkg.dev",
    "northamerica-northeast2-docker.pkg.dev",
    "northamerica-south1-docker.pkg.dev",
    "southamerica-east1-docker.pkg.dev",
    "southamerica-west1-docker.pkg.dev",
    "us-central1-docker.pkg.dev",
    "us-central2-docker.pkg.dev",
    "us-docker.pkg.dev",
    "us-east1-docker.pkg.dev",
    "us-east4-docker.pkg.dev",
    "us-east5-docker.pkg.dev",
    "us-east7-docker.pkg.dev",
    "us-south1-docker.pkg.dev",
    "us-west1-docker.pkg.dev",
    "us-west2-docker.pkg.dev",
    "us-west3-docker.pkg.dev",
    "us-west4-docker.pkg.dev",
    "us-west8-docker.pkg.dev",
];

fn is_supported_gcp_registry(server: &str, allow_unrecognized: bool) -> bool {
    let trimmed = server.trim();
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    if allow_unrecognized {
        return true;
    }
    // Upstream `docker-credential-gcloud` (`surface/auth/docker_helper.py`): strip an optional
    // `https://` prefix and compare directly against `ALL_SUPPORTED_REGISTRIES` without
    // URL-parsing away trailing paths or `:443`.
    let candidate = trimmed.strip_prefix("https://").unwrap_or(trimmed);
    ALL_SUPPORTED_REGISTRIES.contains(&candidate)
}

pub fn run_docker_credential(args: &[String], is_gcr: bool) -> i32 {
    let username = if is_gcr {
        "oauth2accesstoken"
    } else {
        "_dcgcloud_token"
    };

    // Upstream `bin/docker-credential-gcloud` -> `gcloud auth docker-helper METHOD [GCLOUD_WIDE_FLAG ...]`:
    // parse all gcloud global flags anywhere (before or after METHOD) and reject unrecognized flags / extra positionals with exit code 2.
    let (sub_owned, gflags) = if !is_gcr {
        match crate::parse_gcloud_wide_helper_args(args, "gcloud.auth.docker-helper", false) {
            Ok(parsed) => {
                if parsed.show_help {
                    println!(
                        "NAME\n    gcloud auth docker-helper - a Docker credential helper to provide access to\n        GCR repositories\n\nSYNOPSIS\n    gcloud auth docker-helper METHOD [GCLOUD_WIDE_FLAG ...]\n"
                    );
                    return 0;
                }
                (parsed.action.unwrap_or_default(), parsed.gflags)
            }
            Err(code) => return code,
        }
    } else {
        (
            args.first().cloned().unwrap_or_default(),
            GlobalFlags::default(),
        )
    };
    let sub = sub_owned.as_str();

    match sub {
        "-h" | "--help" => {
            if is_gcr {
                println!(
                    "Usage: docker-credential-gcr <get|store|erase|list|version|configure-docker>"
                );
            } else {
                println!(
                    "NAME\n    gcloud auth docker-helper - a Docker credential helper to provide access to\n        GCR repositories\n\nSYNOPSIS\n    gcloud auth docker-helper METHOD [GCLOUD_WIDE_FLAG ...]\n"
                );
            }
            0
        }
        "version" if is_gcr => {
            println!(
                "docker-credential-gcr (gcloud-rs {})",
                env!("CARGO_PKG_VERSION")
            );
            0
        }
        "get" => {
            let mut input = String::new();
            let _ = std::io::stdin().read_to_string(&mut input);
            let server = input.trim();
            let ctx = RuntimeContext::new(gflags, "gcloud.auth.docker-helper".into());
            // Upstream `docker_helper.py`: checks active account FIRST and prints the
            // credential-helper error to stdout (as expected by Docker CLI) before checking the registry.
            if !is_gcr
                && ctx.account().is_none()
                && ctx.flags.access_token_file.is_none()
                && ctx
                    .config
                    .get_property("auth", "access_token_file", &ctx.flags)
                    .is_none()
                && ctx
                    .config
                    .get_property("auth", "impersonate_service_account", &ctx.flags)
                    .is_none()
                && std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .is_none()
            {
                println!(
                    "You do not currently have an active account selected. See https://cloud.google.com/sdk/docs/authorizing for more information."
                );
                return 1;
            }
            let allow_unrecognized =
                ctx.config
                    .get_bool("artifacts", "allow_unrecognized_registry", &ctx.flags);
            if !is_supported_gcp_registry(server, allow_unrecognized) {
                eprintln!(
                    "ERROR: Registry [{server}] is not a supported Google Container/Artifact Registry."
                );
                return 1;
            }
            let Ok(http) = HttpClient::from_context(&ctx) else {
                eprintln!("Failed to initialize HTTP client");
                return 1;
            };
            match AuthManager::get_access_token(&ctx, &http) {
                Ok(tok) => {
                    let out = if is_gcr {
                        json!({
                            "Secret": tok,
                            "ServerURL": server,
                            "Username": username
                        })
                    } else {
                        json!({
                            "Secret": tok,
                            "Username": username
                        })
                    };
                    if ctx.user_output_enabled() {
                        let has_fmt = ctx
                            .flags
                            .format
                            .as_deref()
                            .map(|s| s.trim())
                            .is_some_and(|s| !s.is_empty());
                        if has_fmt || !ctx.flags.flatten.is_empty() {
                            let opts = gcloud_format::DisplayOptions {
                                format: ctx.flags.format.clone(),
                                default_format: "json".to_string(),
                                flatten: ctx.flags.flatten.clone(),
                                ..Default::default()
                            };
                            if !ctx.flags.flatten.is_empty() {
                                print!("{}", gcloud_format::format_list(vec![out], &opts));
                            } else {
                                print!("{}", gcloud_format::format_single(&out, &opts));
                            }
                        } else {
                            println!("{}", serde_json::to_string_pretty(&out).unwrap());
                        }
                    }
                    0
                }
                Err(e) => {
                    if !is_gcr {
                        println!("{e}");
                    } else {
                        eprintln!("{e}");
                    }
                    1
                }
            }
        }
        "list" => {
            let ctx = RuntimeContext::new(gflags, "gcloud.auth.docker-helper".into());
            if !ctx.user_output_enabled() {
                return 0;
            }
            let mut map = Map::new();
            for reg in DEFAULT_GCR_REGISTRIES {
                map.insert((*reg).to_string(), json!(username));
            }
            let out = Value::Object(map);
            let has_fmt = ctx
                .flags
                .format
                .as_deref()
                .map(|s| s.trim())
                .is_some_and(|s| !s.is_empty());
            if has_fmt || !ctx.flags.flatten.is_empty() {
                let opts = gcloud_format::DisplayOptions {
                    format: ctx.flags.format.clone(),
                    default_format: "json".to_string(),
                    flatten: ctx.flags.flatten.clone(),
                    ..Default::default()
                };
                if !ctx.flags.flatten.is_empty() {
                    print!("{}", gcloud_format::format_list(vec![out], &opts));
                } else {
                    print!("{}", gcloud_format::format_single(&out, &opts));
                }
            } else {
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            }
            0
        }
        "store" | "erase" => 0,
        "configure-docker" if is_gcr => {
            let mut regs: Vec<String> = Vec::new();
            let mut i = 1;
            while i < args.len() {
                let a = args[i].as_str();
                if let Some(v) = a.strip_prefix("--registries=") {
                    for r in v.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                        regs.push(r.to_string());
                    }
                    i += 1;
                } else if a == "--registries" && i + 1 < args.len() {
                    for r in args[i + 1]
                        .split(',')
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                    {
                        regs.push(r.to_string());
                    }
                    i += 2;
                } else if a.starts_with('-') {
                    i += 1;
                } else {
                    for r in a.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                        regs.push(r.to_string());
                    }
                    i += 1;
                }
            }
            match configure_docker_config(&regs, "gcr") {
                Ok(msg) => {
                    eprintln!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("ERROR: {e}");
                    1
                }
            }
        }
        "" => {
            eprintln!("Usage: docker-credential-gcloud <get|store|erase|list>");
            2
        }
        _ => {
            if is_gcr {
                eprintln!("Usage: docker-credential-gcr <get|store|erase|list|version>");
                2
            } else {
                // Upstream `lib/surface/auth/docker_helper.py:86-90`: exits 0 with empty output
                // for unrecognized actions (`version`, `configure-docker`, etc.) on `docker-credential-gcloud`.
                0
            }
        }
    }
}

pub fn configure_docker_config(registries: &[String], helper_name: &str) -> Result<String, String> {
    let home = std::env::var("DOCKER_CONFIG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".docker")))
        .ok_or_else(|| "Could not determine ~/.docker directory".to_string())?;
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    let cfg_path = home.join("config.json");

    let mut root: Value = if cfg_path.exists() {
        let raw = std::fs::read_to_string(&cfg_path).map_err(|e| e.to_string())?;
        if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&raw).map_err(|e| {
                format!(
                    "Failed to parse existing Docker config [{}]: {e} (refusing to overwrite)",
                    cfg_path.display()
                )
            })?
        }
    } else {
        json!({})
    };

    if !root.is_object() {
        return Err(format!(
            "Existing Docker config [{}] is not a JSON object (refusing to overwrite)",
            cfg_path.display()
        ));
    }
    let cred_helpers = root
        .as_object_mut()
        .unwrap()
        .entry("credHelpers".to_string())
        .or_insert_with(|| json!({}));
    if !cred_helpers.is_object() {
        *cred_helpers = json!({});
    }

    let target_regs: Vec<String> = if registries.is_empty() {
        vec![
            "gcr.io".into(),
            "us.gcr.io".into(),
            "eu.gcr.io".into(),
            "asia.gcr.io".into(),
            "staging-k8s.gcr.io".into(),
            "marketplace.gcr.io".into(),
        ]
    } else {
        registries
            .iter()
            .flat_map(|s| s.split(','))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };

    if let Some(ch) = cred_helpers.as_object_mut() {
        for r in &target_regs {
            ch.insert(r.clone(), json!(helper_name));
        }
    }

    let formatted = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    write_private_atomic(&cfg_path, formatted.as_bytes()).map_err(|e| e.to_string())?;
    let mut lines: Vec<String> = Vec::new();
    let helper_bin = format!("docker-credential-{helper_name}");
    let on_path = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let cand = dir.join(&helper_bin);
                cand.is_file()
            })
        })
        .unwrap_or(false);
    if !on_path {
        lines.push(format!("WARNING: `{helper_bin}` not in system PATH."));
        lines.push("gcloud's Docker credential helper can be configured but it will not work until this is corrected.".to_string());
    }
    lines.push(format!("Adding credentials for: {}", target_regs.join(",")));
    lines.push("Docker configuration file updated.".to_string());
    Ok(lines.join("\n"))
}

fn write_private_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.tmp.{}.{}.{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("cfg"),
        std::process::id(),
        nanos,
        seq
    );
    let tmp_path = parent.join(tmp_name);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp_path)?;
    let write_res = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    drop(f);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}
