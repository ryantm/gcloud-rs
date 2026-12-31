use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use std::io::Read;

pub fn run_git_credential(args: &[String]) -> i32 {
    let mut action: Option<&str> = None;
    let mut extra_pos: Vec<&str> = Vec::new();
    let mut gflags = GlobalFlags::default();
    // Upstream `bin/git-credential-gcloud.sh` invokes `gcloud auth git-helper --ignore-unknown "$@"`,
    // so `--ignore-unknown` defaults to `true` unless overridden by `--no-ignore-unknown`, and
    // standard gcloud global flags are accepted.
    let mut ignore_unknown = true;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--ignore-unknown" => ignore_unknown = true,
            "--no-ignore-unknown" => ignore_unknown = false,
            "-h" | "--help" => {
                println!("Usage: gcloud auth git-helper METHOD [--ignore-unknown]");
                return 0;
            }
            "-q" | "--quiet" => gflags.quiet = true,
            "--log-http"
            | "--no-log-http"
            | "--user-output-enabled"
            | "--no-user-output-enabled" => {}
            "--project" if i + 1 < args.len() => {
                i += 1;
                gflags.project = Some(args[i].clone());
            }
            "--account" if i + 1 < args.len() => {
                i += 1;
                gflags.account = Some(args[i].clone());
            }
            "--configuration" if i + 1 < args.len() => {
                i += 1;
                gflags.configuration = Some(args[i].clone());
            }
            "--access-token-file" if i + 1 < args.len() => {
                i += 1;
                gflags.access_token_file = Some(args[i].clone());
            }
            "--impersonate-service-account" if i + 1 < args.len() => {
                i += 1;
                gflags.impersonate_service_account = Some(args[i].clone());
            }
            "--verbosity" if i + 1 < args.len() => {
                i += 1;
                gflags.verbosity = Some(args[i].clone());
            }
            s if s.starts_with("--project=") => {
                gflags.project = Some(s["--project=".len()..].to_string());
            }
            s if s.starts_with("--account=") => {
                gflags.account = Some(s["--account=".len()..].to_string());
            }
            s if s.starts_with("--configuration=") => {
                gflags.configuration = Some(s["--configuration=".len()..].to_string());
            }
            s if s.starts_with("--access-token-file=") => {
                gflags.access_token_file = Some(s["--access-token-file=".len()..].to_string());
            }
            s if s.starts_with("--impersonate-service-account=") => {
                gflags.impersonate_service_account =
                    Some(s["--impersonate-service-account=".len()..].to_string());
            }
            s if s.starts_with("--verbosity=") => {
                gflags.verbosity = Some(s["--verbosity=".len()..].to_string());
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
        i += 1;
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
        // Upstream `git_helper.py:53`: `_BLANK_LINE_RE = re.compile(r'^ *$')` only skips
        // space-only lines (rejecting tab-only `\t` lines with exit code 1).
        if line.bytes().all(|b| b == b' ') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            eprintln!("ERROR: (gcloud.auth.git-helper) Invalid input line format: [{line}].");
            return 1;
        };
        // Upstream `git_helper.py:_ParseInput` preserves leading/trailing whitespace on key names
        // (only strips `\r\n` from the line), so `"  protocol=https"` is NOT `"protocol"`.
        let v = v.trim();
        if k.trim().is_empty() {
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
    // Upstream `git_helper.py`: check `'host' not in info` (empty `host=` proceeds to
    // `_ValidateHost("")`, which exits 0 with `--ignore-unknown` and 1 with `--no-ignore-unknown`).
    let Some(raw_host) = host.as_deref() else {
        eprintln!("ERROR: (gcloud.auth.git-helper) Required key [host] missing.");
        return 1;
    };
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
