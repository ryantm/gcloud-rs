use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use std::io::Read;

pub fn run_git_credential(args: &[String]) -> i32 {
    let mut action: Option<&str> = None;
    for a in args {
        if a == "--ignore-unknown" {
            continue;
        }
        if !a.starts_with('-') {
            action = Some(a.as_str());
            break;
        }
    }
    let action = action.unwrap_or("get");
    if action != "get" {
        return 0;
    }

    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);

    // Fail-closed: ONLY emit GCP credentials when protocol is strictly `https` (never omitted or http!)
    // AND host (validated strictly via RFC 3986 without userinfo/query injection) is an authorized Google Git host.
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
    let clean_host = if !url_val.is_empty() && host.is_empty() {
        if url_val.contains('\\') || url_val.chars().any(char::is_whitespace) {
            return 0;
        }
        let Ok(parsed) = url::Url::parse(&url_val) else {
            return 0;
        };
        if parsed.scheme() != "https" {
            return 0;
        }
        if !protocol.is_empty() && protocol != "https" {
            return 0;
        }
        match parsed.host_str() {
            Some(h) => h.to_ascii_lowercase(),
            None => return 0,
        }
    } else {
        // Strict fail-closed: `protocol=https` MUST be explicitly present
        if protocol != "https" {
            return 0;
        }
        // Reject userinfo (`@`), path/query/fragment (`/`/`\`/`?`/`#`), or whitespace in `host=`
        if host.is_empty()
            || host
                .chars()
                .any(|c| matches!(c, '@' | '/' | '\\' | '?' | '#') || c.is_whitespace())
        {
            return 0;
        }
        let Ok(parsed) = url::Url::parse(&format!("https://{host}")) else {
            return 0;
        };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return 0;
        }
        match parsed.host_str() {
            Some(h) => h.to_ascii_lowercase(),
            None => return 0,
        }
    };

    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.auth.git-helper".into());
    let extra_domains = ctx
        .config
        .get_property("core", "credentialed_hosted_repo_domains", &ctx.flags)
        .unwrap_or_default();
    let matches_extra_domain = extra_domains
        .split(',')
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .any(|d| clean_host == d || clean_host.ends_with(&format!(".{d}")));
    let is_google_git_host = clean_host == "source.developers.google.com"
        || clean_host == "source.cloud.google.com"
        || clean_host == "googlesource.com"
        || clean_host.ends_with(".googlesource.com")
        || clean_host == "sourcemanager.dev"
        || clean_host.ends_with(".sourcemanager.dev")
        || clean_host == "blueoryx.dev"
        || clean_host.ends_with(".blueoryx.dev")
        || clean_host == "developerconnect.dev"
        || clean_host.ends_with(".developerconnect.dev")
        || matches_extra_domain;
    if !is_google_git_host {
        return 0;
    }

    let Ok(http) = HttpClient::from_context(&ctx) else {
        return 1;
    };
    let account = if clean_host == "googlesource.com" || clean_host.ends_with(".googlesource.com") {
        // Upstream git_helper.py:156-165: *.googlesource.com OAuth2 Basic auth requires `git-account`
        "git-account".to_string()
    } else {
        ctx.account().unwrap_or_else(|| "None".to_string())
    };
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
