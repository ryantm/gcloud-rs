use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use std::io::Read;

pub fn run_git_credential(args: &[String]) -> i32 {
    let mut action: Option<&str> = None;
    let mut extra_pos: Vec<&str> = Vec::new();
    // Upstream `bin/git-credential-gcloud.sh` invokes `gcloud auth git-helper --ignore-unknown "$@"`,
    // so `--ignore-unknown` defaults to `true` unless overridden by `--no-ignore-unknown`.
    let mut ignore_unknown = true;
    for a in args {
        match a.as_str() {
            "--ignore-unknown" => ignore_unknown = true,
            "--no-ignore-unknown" => ignore_unknown = false,
            "-h" | "--help" => {
                println!("Usage: gcloud auth git-helper METHOD [--ignore-unknown]");
                return 0;
            }
            s if s.starts_with('-') => {
                eprintln!("ERROR: (gcloud.auth.git-helper) unrecognized arguments: {s}");
                return 2;
            }
            s => {
                if action.is_none() {
                    action = Some(s);
                } else {
                    extra_pos.push(s);
                }
            }
        }
    }
    if !extra_pos.is_empty() {
        eprintln!(
            "ERROR: (gcloud.auth.git-helper) unrecognized arguments: {}",
            extra_pos.join(" ")
        );
        return 2;
    }
    let Some(action) = action else {
        eprintln!("ERROR: (gcloud.auth.git-helper) argument METHOD: Must be specified.");
        return 2;
    };
    if !matches!(action, "get" | "store") {
        if ignore_unknown {
            return 0;
        }
        eprintln!(
            "ERROR: (gcloud.auth.git-helper) Unexpected method [{action}]. One of [get, store] expected."
        );
        return 1;
    }

    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);

    // Upstream `git_helper.py:_ParseInput`: strict `key=value` lines (skipping blank lines),
    // requiring `protocol=https` and `host` on BOTH `get` and `store` (exiting 1 on invalid input).
    let mut protocol: Option<String> = None;
    let mut host: Option<String> = None;
    for raw_line in input.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            eprintln!("ERROR: (gcloud.auth.git-helper) Invalid input line [{line}].");
            return 1;
        };
        let k = k.trim();
        let v = v.trim();
        if k.is_empty() {
            eprintln!("ERROR: (gcloud.auth.git-helper) Invalid input line [{line}].");
            return 1;
        }
        match k {
            "protocol" => protocol = Some(v.to_string()),
            "host" => host = Some(v.to_string()),
            _ => {}
        }
    }
    let Some(proto) = protocol.as_deref() else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Required key [protocol] missing.");
        return 1;
    };
    if proto != "https" {
        eprintln!("ERROR: (gcloud.auth.git-helper) Invalid protocol [{proto}].");
        return 1;
    }
    let Some(raw_host) = host.as_deref().filter(|h| !h.is_empty()) else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Required key [host] missing.");
        return 1;
    };
    if raw_host
        .chars()
        .any(|c| matches!(c, '@' | '/' | '\\' | '?' | '#') || c.is_whitespace())
    {
        eprintln!("ERROR: (gcloud.auth.git-helper) Invalid host [{raw_host}].");
        return 1;
    }
    let Ok(parsed) = url::Url::parse(&format!("https://{raw_host}")) else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Invalid host [{raw_host}].");
        return 1;
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        eprintln!("ERROR: (gcloud.auth.git-helper) Invalid host [{raw_host}].");
        return 1;
    }
    let Some(clean_host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Invalid host [{raw_host}].");
        return 1;
    };

    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.auth.git-helper".into());
    let extra_domains = ctx
        .config
        .get_property("core", "credentialed_hosted_repo_domains", &ctx.flags)
        .unwrap_or_default();
    // Upstream `git_helper.py`: exact host match for `core/credentialed_hosted_repo_domains`
    // (never wildcard subdomains, preventing credential leakage to attacker subdomains).
    let matches_extra_domain = extra_domains
        .split(',')
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .any(|d| clean_host == d);
    // Exact upstream `git_helper.py` credentialed domains (note: `source.cloud.google.com` is NOT allowed!).
    let is_google_git_host = clean_host == "source.developers.google.com"
        || clean_host == "googlesource.com"
        || clean_host.ends_with(".googlesource.com")
        || clean_host.ends_with(".sourcemanager.dev")
        || clean_host.ends_with(".blueoryx.dev")
        || clean_host.ends_with(".developerconnect.dev")
        || matches_extra_domain;
    if !is_google_git_host {
        if !ignore_unknown {
            eprintln!("ERROR: (gcloud.auth.git-helper) Unknown host [{raw_host}].");
            return 1;
        }
        return 0;
    }

    if action == "store" {
        return 0;
    }

    let Ok(http) = HttpClient::from_context(&ctx) else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Failed to initialize HTTP client.");
        return 0;
    };
    let use_adc = ctx
        .config
        .get_bool("auth", "git_helper_use_adc", &ctx.flags);
    let account = if clean_host == "googlesource.com" || clean_host.ends_with(".googlesource.com") {
        // Upstream git_helper.py:156-165: *.googlesource.com OAuth2 Basic auth requires `git-account`
        "git-account".to_string()
    } else {
        ctx.account().unwrap_or_else(|| "None".to_string())
    };
    let tok_res = if use_adc {
        AuthManager::get_adc_access_token_with_options(&ctx, &http, None, None).map(|(t, _)| t)
    } else {
        AuthManager::get_access_token(&ctx, &http)
    };
    match tok_res {
        Ok(tok) => {
            println!("username={account}");
            println!("password={tok}");
            0
        }
        Err(e) => {
            // Upstream `git_helper.py`: writes error to stderr and exits 0 so git does not abort
            eprintln!("ERROR: (gcloud.auth.git-helper) {e}");
            0
        }
    }
}
