use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use std::io::Read;

pub fn run_git_credential(args: &[String]) -> i32 {
    let action = args.first().map(|s| s.as_str()).unwrap_or("get");
    if action != "get" {
        return 0;
    }

    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);

    // Fail-closed: ONLY emit GCP credentials when protocol is https (never cleartext http!)
    // AND host (from `host=` or `url=`) matches an authorized Google Cloud Source Repositories host.
    let mut protocol = String::new();
    let mut host = String::new();
    let mut url_val = String::new();
    for line in input.lines() {
        if let Some(p) = line.strip_prefix("protocol=") {
            protocol = p.trim().to_ascii_lowercase();
        } else if let Some(h) = line.strip_prefix("host=") {
            host = h.trim().to_string();
        } else if let Some(u) = line.strip_prefix("url=") {
            url_val = u.trim().to_string();
        }
    }
    if protocol.is_empty()
        && !url_val.is_empty()
        && let Some((scheme, _)) = url_val.split_once("://")
    {
        protocol = scheme.trim().to_ascii_lowercase();
    }
    if !protocol.is_empty() && protocol != "https" {
        return 0;
    }
    if host.is_empty() && !url_val.is_empty() {
        let after_scheme = url_val
            .split_once("://")
            .map(|(_, r)| r)
            .unwrap_or(&url_val);
        let authority = after_scheme.split('/').next().unwrap_or("");
        // Strip optional userinfo@
        let host_port = authority.rsplit('@').next().unwrap_or("");
        host = host_port.to_string();
    }
    // Strip optional :port (preserving IPv6 brackets if any)
    let clean_host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();

    let is_google_git_host = clean_host == "source.developers.google.com"
        || clean_host == "source.cloud.google.com"
        || clean_host == "googlesource.com"
        || clean_host.ends_with(".googlesource.com");
    if !is_google_git_host {
        return 0;
    }

    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.auth.git-helper".into());
    let Ok(http) = HttpClient::from_context(&ctx) else {
        return 1;
    };
    let account = ctx.account().unwrap_or_else(|| "None".to_string());
    match AuthManager::get_access_token(&ctx, &http) {
        Ok(tok) => {
            println!("username={account}");
            println!("password={tok}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
