use chrono::{Duration, SecondsFormat, Utc};
use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use serde_json::json;

/// Native Rust implementation of `gke-gcloud-auth-plugin`.
/// Emits Kubernetes `client.authentication.k8s.io/v1beta1` ExecCredential JSON.
pub fn run_gke_auth_plugin(args: &[String]) -> i32 {
    let mut use_adc = false;
    let mut impersonate: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        // Support Go-style single-dash and `=true`/`=false` bool flags
        let norm = a.strip_prefix("--").or_else(|| a.strip_prefix('-'));
        match norm {
            Some("h" | "help") => {
                println!(
                    "Usage: gke-gcloud-auth-plugin [flags]\n  --use_application_default_credentials\n  --impersonate-service-account string\n  --version"
                );
                return 0;
            }
            Some("version") => {
                println!(
                    "Kubernetes v1.31.0-alpha+gcloud-rs-{}",
                    env!("CARGO_PKG_VERSION")
                );
                return 0;
            }
            Some("use_application_default_credentials") => {
                use_adc = true;
            }
            Some(s) if s.starts_with("use_application_default_credentials=") => {
                let v = s.split_once('=').map(|x| x.1).unwrap_or("");
                match v.to_ascii_lowercase().as_str() {
                    "true" | "1" | "t" => use_adc = true,
                    "false" | "0" | "f" => use_adc = false,
                    _ => {
                        eprintln!(
                            "invalid boolean value \"{v}\" for -use_application_default_credentials: parse error"
                        );
                        return 2;
                    }
                }
            }
            Some("impersonate_service_account" | "impersonate-service-account") => {
                if i + 1 >= args.len() {
                    eprintln!("flag needs an argument: {a}");
                    return 2;
                }
                i += 1;
                impersonate = Some(args[i].clone());
            }
            Some(s)
                if s.starts_with("impersonate_service_account=")
                    || s.starts_with("impersonate-service-account=") =>
            {
                impersonate = s.split_once('=').map(|x| x.1.to_string());
            }
            _ => {
                eprintln!("flag provided but not defined: {a}");
                return 2;
            }
        }
        i += 1;
    }

    let flags = GlobalFlags {
        impersonate_service_account: impersonate,
        ..Default::default()
    };
    let ctx = RuntimeContext::new(flags, "gke-gcloud-auth-plugin".into());
    let Ok(http) = HttpClient::from_context(&ctx) else {
        eprintln!("Failed to initialize HTTP client");
        return 1;
    };

    let token_res = if use_adc {
        AuthManager::get_adc_access_token_with_expiry(&ctx, &http)
    } else {
        AuthManager::get_access_token_with_expiry(&ctx, &http)
    };

    let api_version = std::env::var("KUBERNETES_EXEC_INFO")
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            v.get("apiVersion")
                .and_then(|a| a.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "client.authentication.k8s.io/v1beta1".to_string());

    match token_res {
        Ok((token, real_exp)) => {
            let expiry = real_exp
                .unwrap_or_else(|| Utc::now() + Duration::minutes(55))
                .to_rfc3339_opts(SecondsFormat::Secs, true);
            let exec_cred = json!({
                "kind": "ExecCredential",
                "apiVersion": api_version,
                "spec": {
                    "interactive": false
                },
                "status": {
                    "expirationTimestamp": expiry,
                    "token": token
                }
            });
            println!("{}", serde_json::to_string(&exec_cred).unwrap());
            0
        }
        Err(e) => {
            eprintln!("gke-gcloud-auth-plugin error: {e}");
            1
        }
    }
}
