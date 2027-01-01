use gcloud_auth::AuthManager;
use gcloud_core::RuntimeContext;
use gcloud_http::HttpClient;
use std::io::Read;

pub fn run_git_credential(args: &[String]) -> i32 {
    // Upstream `bin/git-credential-gcloud.sh` invokes `gcloud auth git-helper --ignore-unknown "$@"`,
    // so `--ignore-unknown` defaults to `true` unless overridden by `--no-ignore-unknown`, and
    // all standard gcloud global flags are accepted anywhere on the command line.
    let parsed = match crate::parse_gcloud_wide_helper_args(args, "gcloud.auth.git-helper", true) {
        Ok(p) => p,
        Err(code) => return code,
    };
    if parsed.show_help {
        println!("Usage: gcloud auth git-helper METHOD [--ignore-unknown]");
        return 0;
    }
    let gflags = parsed.gflags;
    let ignore_unknown = parsed.ignore_unknown;
    let Some(action_owned) = parsed.action else {
        eprintln!("ERROR: (gcloud.auth.git-helper) argument METHOD: Must be specified.");
        return 2;
    };
    let action = action_owned.as_str();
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
        // Upstream `git_helper.py:53`: `_BLANK_LINE_RE = re.compile(r'^ *$')` only skips
        // space-only lines (rejecting tab-only `\t` lines with exit code 1).
        if line.bytes().all(|b| b == b' ') {
            continue;
        }
        // Upstream `git_helper.py:52`: `_KEYVAL_RE = re.compile(r'(.+)=(.*)')` is greedy on key,
        // so it splits on the LAST `=` (`rsplit_once('=')`).
        let Some((k, v)) = line.rsplit_once('=') else {
            eprintln!("ERROR: (gcloud.auth.git-helper) Invalid input line format: [{line}].");
            return 1;
        };
        // Upstream `git_helper.py:_ParseInput` preserves leading/trailing whitespace on key names
        // (only strips `\r\n` from the line), so `"  protocol=https"` is NOT `"protocol"`.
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
        eprintln!("ERROR: (gcloud.auth.git-helper) Required key \"protocol\" missing.");
        return 1;
    };
    // Upstream `git_helper.py:254-280`: validate missing `protocol`, then missing `host`,
    // then `protocol != 'https'`.
    let Some(raw_host) = host.as_deref() else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Required key \"host\" missing.");
        return 1;
    };
    if proto != "https" {
        eprintln!("ERROR: (gcloud.auth.git-helper) Invalid protocol [{proto}].");
        return 1;
    }
    if raw_host.is_empty() {
        if !ignore_unknown {
            eprintln!("ERROR: (gcloud.auth.git-helper) Unknown host [].");
            return 1;
        }
        return 0;
    }
    // Reject obviously malformed host characters (userinfo, path, query, fragment, whitespace, controls)
    // before domain matching. Note: check exact `core/credentialed_hosted_repo_domains` BEFORE
    // rejecting uppercase or `:port` so custom hosted domains like `MyGit.Corp:8443` work while
    // built-in Google domains remain strictly lowercase with no `:port`.
    if raw_host
        .chars()
        .any(|c| matches!(c, '@' | '/' | '\\' | '?' | '#') || c.is_whitespace() || c.is_control())
    {
        if !ignore_unknown {
            eprintln!("ERROR: (gcloud.auth.git-helper) Unknown host [{raw_host}].");
            return 1;
        }
        return 0;
    }

    let ctx = RuntimeContext::new(gflags, "gcloud.auth.git-helper".into());
    let extra_domains = ctx
        .config
        .get_property("core", "credentialed_hosted_repo_domains", &ctx.flags)
        .unwrap_or_default();
    // Upstream `git_helper.py`: exact host match for `core/credentialed_hosted_repo_domains`
    // (never wildcard subdomains, preventing credential leakage to attacker subdomains).
    let matches_extra_domain = extra_domains
        .split(',')
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .any(|d| raw_host == d);
    let has_valid_sub = |suffix: &str| -> bool {
        raw_host
            .strip_suffix(suffix)
            .is_some_and(|pre| !pre.is_empty() && !pre.starts_with('.') && !pre.ends_with('.'))
    };
    let is_builtin_google_host = !raw_host.chars().any(|c| c == ':' || c.is_ascii_uppercase())
        && (raw_host == "source.developers.google.com"
            || raw_host == "googlesource.com"
            || has_valid_sub(".googlesource.com")
            || has_valid_sub(".sourcemanager.dev")
            || has_valid_sub(".blueoryx.dev")
            || has_valid_sub(".developerconnect.dev"));
    // Exact upstream `git_helper.py` credentialed domains (note: `source.cloud.google.com` is NOT allowed!).
    let is_google_git_host = matches_extra_domain || is_builtin_google_host;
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
    let account = if raw_host == "googlesource.com" || raw_host.ends_with(".googlesource.com") {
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
