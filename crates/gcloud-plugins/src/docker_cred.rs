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

pub fn run_docker_credential(args: &[String], is_gcr: bool) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("");
    let username = if is_gcr {
        "oauth2accesstoken"
    } else {
        "_dcgcloud_token"
    };

    match sub {
        "version" => {
            if is_gcr {
                println!(
                    "docker-credential-gcr (gcloud-rs {})",
                    env!("CARGO_PKG_VERSION")
                );
            } else {
                println!(
                    "Google Cloud SDK {}",
                    gcloud_core::config::DEFAULT_SDK_VERSION
                );
            }
            0
        }
        "get" => {
            let mut input = String::new();
            let _ = std::io::stdin().read_to_string(&mut input);
            let server = input.trim();
            let host = server
                .strip_prefix("https://")
                .or_else(|| server.strip_prefix("http://"))
                .unwrap_or(server)
                .split('/')
                .next()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_gcp_registry = host == "gcr.io"
                || host.ends_with(".gcr.io")
                || host.ends_with("-docker.pkg.dev")
                || host == "pkg.dev"
                || host.ends_with(".pkg.dev");
            if !is_gcp_registry {
                eprintln!(
                    "ERROR: Registry [{server}] is not a supported Google Container/Artifact Registry."
                );
                return 1;
            }

            let ctx =
                RuntimeContext::new(GlobalFlags::default(), "gcloud.auth.docker-helper".into());
            let Ok(http) = HttpClient::from_context(&ctx) else {
                eprintln!("Failed to initialize HTTP client");
                return 1;
            };
            match AuthManager::get_access_token(&ctx, &http) {
                Ok(tok) => {
                    let out = json!({
                        "Secret": tok,
                        "Username": username
                    });
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "list" => {
            let mut map = Map::new();
            for reg in DEFAULT_GCR_REGISTRIES {
                map.insert((*reg).to_string(), json!(username));
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&Value::Object(map)).unwrap()
            );
            0
        }
        "store" | "erase" => 0,
        "configure-docker" => {
            let regs: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .collect();
            let helper = if is_gcr { "gcr" } else { "gcloud" };
            match configure_docker_config(&regs, helper) {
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
        _ => {
            eprintln!("Usage: docker-credential-gcloud <get|store|erase|list|version>");
            2
        }
    }
}

pub fn configure_docker_config(registries: &[String], helper_name: &str) -> Result<String, String> {
    let home = std::env::var("DOCKER_CONFIG")
        .ok()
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
    std::fs::write(&cfg_path, format!("{formatted}\n")).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&cfg_path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(format!(
        "Docker configuration file updated: {}",
        cfg_path.display()
    ))
}
