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
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: gke-gcloud-auth-plugin [flags]\n  --use_application_default_credentials\n  --impersonate-service-account string\n  --version"
                );
                return 0;
            }
            "--version" => {
                println!(
                    "Kubernetes v1.31.0-alpha+gcloud-rs-{}",
                    env!("CARGO_PKG_VERSION")
                );
                return 0;
            }
            "--use_application_default_credentials" => {
                use_adc = true;
            }
            "--impersonate-service-account" if i + 1 < args.len() => {
                i += 1;
                impersonate = Some(args[i].clone());
            }
            other if other.starts_with("--impersonate-service-account=") => {
                impersonate = other.split_once('=').map(|x| x.1.to_string());
            }
            other => {
                eprintln!("flag provided but not defined: {other}");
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
        AuthManager::get_adc_access_token(&ctx, &http)
    } else {
        AuthManager::get_access_token(&ctx, &http)
    };

    match token_res {
        Ok(token) => {
            let expiry =
                (Utc::now() + Duration::minutes(55)).to_rfc3339_opts(SecondsFormat::Secs, true);
            let exec_cred = json!({
                "kind": "ExecCredential",
                "apiVersion": "client.authentication.k8s.io/v1beta1",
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
