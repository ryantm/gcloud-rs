pub mod bq;
pub mod catalog;
pub mod cbt;
pub mod crc32c;
pub mod docker_cred;
pub mod emulators;
pub mod git_cred;
pub mod gke_auth;
pub mod gsutil;
pub mod run_proxy;

use std::path::{Path, PathBuf};

/// All companion plugin applets compiled directly into the single multicall `gcloud` binary.
/// Symlinking any of these names to `gcloud` dispatches directly in O(1) via `argv[0]`.
pub const MULTICALL_APPLETS: &[&str] = &[
    "docker-credential-gcloud",
    "docker-credential-gcr",
    "git-credential-gcloud",
    "git-credential-gcloud.sh",
    "gke-gcloud-auth-plugin",
    "gcloud-crc32c",
    "bq",
    "gsutil",
    "cbt",
    "cloud-run-proxy",
];

/// Inspect `argv[0]` (or an explicit applet name) and dispatch directly to the compiled-in
/// companion plugin in O(1) without touching the SDK registry.
pub fn dispatch_multicall(argv0: &str, args: &[String]) -> Option<i32> {
    let base = Path::new(argv0)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(argv0);
    let name = base.strip_suffix(".exe").unwrap_or(base);
    match name {
        "docker-credential-gcloud" => Some(docker_cred::run_docker_credential(args, false)),
        "docker-credential-gcr" => Some(docker_cred::run_docker_credential(args, true)),
        "git-credential-gcloud" | "git-credential-gcloud.sh" => {
            Some(git_cred::run_git_credential(args))
        }
        "gke-gcloud-auth-plugin" => Some(gke_auth::run_gke_auth_plugin(args)),
        "gcloud-crc32c" => Some(crc32c::run_cli(args)),
        "bq" => Some(bq::run_bq(args)),
        "gsutil" => Some(gsutil::run_gsutil(args)),
        "cbt" => Some(cbt::run_cbt(args)),
        "cloud-run-proxy" => Some(run_proxy::run_cloud_run_proxy(args)),
        _ => None,
    }
}

/// Create (or refresh) symlinks in `dest_dir` for all compiled-in companion plugins pointing
/// to the single multicall `target_bin` executable.
pub fn install_multicall_links(
    target_bin: &Path,
    dest_dir: &Path,
) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dest_dir)?;
    let mut created = Vec::with_capacity(MULTICALL_APPLETS.len());
    for applet in MULTICALL_APPLETS {
        let link_path = dest_dir.join(applet);
        if link_path.exists() || link_path.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(&link_path);
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target_bin, &link_path)?;
        #[cfg(windows)]
        std::fs::hard_link(target_bin, &link_path)?;
        created.push(link_path);
    }
    Ok(created)
}

pub(crate) struct ParsedHelperArgs {
    pub action: Option<String>,
    pub gflags: gcloud_core::GlobalFlags,
    pub ignore_unknown: bool,
    pub show_help: bool,
}

/// Shared parser for `gcloud auth docker-helper` / `gcloud auth git-helper` accepting
/// all `GCLOUD_WIDE_FLAG`s anywhere on the command line (before or after `METHOD`).
pub(crate) fn parse_gcloud_wide_helper_args(
    args: &[String],
    cmd_dot: &str,
    allow_ignore_unknown: bool,
) -> Result<ParsedHelperArgs, i32> {
    let mut action: Option<String> = None;
    let mut extra_pos: Vec<String> = Vec::new();
    let mut extra_bad: Vec<String> = Vec::new();
    let mut gflags = gcloud_core::GlobalFlags::default();
    let mut ignore_unknown = true;
    let mut show_help = false;
    let mut after_dd = false;
    let mut i = 0usize;

    const VALUE_FLAGS: &[&str] = &[
        "--project",
        "--account",
        "--configuration",
        "--access-token-file",
        "--impersonate-service-account",
        "--verbosity",
        "--billing-project",
        "--format",
        "--flatten",
        "--trace-token",
        "--flags-file",
        "--universe-domain",
        "--http-timeout",
        "--authority-selector",
        "--authorization-token-file",
        "--credential-file-override",
    ];

    let apply_value_flag =
        |gflags: &mut gcloud_core::GlobalFlags, name: &str, val: String| match name {
            "--project" => gflags.project = Some(val),
            "--account" => gflags.account = Some(val),
            "--configuration" => gflags.configuration = Some(val),
            "--access-token-file" => gflags.access_token_file = Some(val),
            "--impersonate-service-account" => gflags.impersonate_service_account = Some(val),
            "--verbosity" => gflags.verbosity = Some(val),
            "--billing-project" => gflags.billing_project = Some(val),
            "--format" => gflags.format = Some(val),
            "--flatten" => {
                for key in val.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    gflags.flatten.push(key.to_string());
                }
            }
            "--trace-token" => gflags.trace_token = Some(val),
            "--universe-domain" => gflags.universe_domain = Some(val),
            "--http-timeout" => gflags.http_timeout = Some(val),
            "--authority-selector" => gflags.authority_selector = Some(val),
            "--authorization-token-file" => gflags.authorization_token_file = Some(val),
            "--credential-file-override" => gflags.credential_file_override = Some(val),
            _ => {}
        };

    let expanded_args: Vec<String> = {
        let mut out = Vec::with_capacity(args.len());
        let mut idx = 0usize;
        let mut seen_dd = false;
        while idx < args.len() {
            let cur = args[idx].as_str();
            if cur == "--" {
                seen_dd = true;
                out.push(args[idx].clone());
                idx += 1;
                continue;
            }
            if !seen_dd {
                let ff_path = if let Some(p) = cur.strip_prefix("--flags-file=") {
                    idx += 1;
                    Some(p.to_string())
                } else if cur == "--flags-file" {
                    if idx + 1 >= args.len() {
                        eprintln!(
                            "ERROR: ({cmd_dot}) argument --flags-file: expected one argument"
                        );
                        return Err(2);
                    }
                    let p = args[idx + 1].clone();
                    idx += 2;
                    Some(p)
                } else {
                    None
                };
                if let Some(p) = ff_path {
                    let raw = if p == "-" {
                        use std::io::Read;
                        let mut s = String::new();
                        if let Err(e) = std::io::stdin().read_to_string(&mut s) {
                            eprintln!("ERROR: ({cmd_dot}) Unable to read flags file [-]: {e}");
                            return Err(1);
                        }
                        s
                    } else {
                        match std::fs::read_to_string(&p) {
                            Ok(s) => s,
                            Err(e) => {
                                eprintln!(
                                    "ERROR: ({cmd_dot}) Unable to read flags file [{p}]: {e}"
                                );
                                return Err(1);
                            }
                        }
                    };
                    let val: serde_json::Value = match serde_yaml_ng::from_str(&raw) {
                        Ok(v) => v,
                        Err(e) => {
                            eprintln!("ERROR: ({cmd_dot}) Invalid flags file [{p}]: {e}");
                            return Err(1);
                        }
                    };
                    if let Some(map) = val.as_object() {
                        for (k, v) in map {
                            let flag_k = if k.starts_with('-') {
                                k.clone()
                            } else {
                                format!("--{k}")
                            };
                            match v {
                                serde_json::Value::Null => {}
                                serde_json::Value::Bool(true) => out.push(flag_k),
                                serde_json::Value::Bool(false) => {
                                    if let Some(stripped) = flag_k.strip_prefix("--") {
                                        out.push(format!("--no-{stripped}"));
                                    }
                                }
                                serde_json::Value::String(s) => {
                                    out.push(format!("{flag_k}={s}"));
                                }
                                serde_json::Value::Number(n) => {
                                    out.push(format!("{flag_k}={n}"));
                                }
                                serde_json::Value::Array(arr) => {
                                    for item in arr {
                                        let s = item
                                            .as_str()
                                            .map(|x| x.to_string())
                                            .unwrap_or_else(|| item.to_string());
                                        out.push(format!("{flag_k}={s}"));
                                    }
                                }
                                other => out.push(format!("{flag_k}={other}")),
                            }
                        }
                    }
                    continue;
                }
            }
            out.push(args[idx].clone());
            idx += 1;
        }
        out
    };
    let args = expanded_args.as_slice();

    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd {
            if matches!(a, "-h" | "--help") {
                show_help = true;
                i += 1;
                continue;
            }
            if allow_ignore_unknown && a == "--ignore-unknown" {
                ignore_unknown = true;
                i += 1;
                continue;
            }
            if allow_ignore_unknown && a == "--no-ignore-unknown" {
                ignore_unknown = false;
                i += 1;
                continue;
            }
            if matches!(
                a,
                "-q" | "--quiet"
                    | "--no-quiet"
                    | "--log-http"
                    | "--no-log-http"
                    | "--user-output-enabled"
                    | "--no-user-output-enabled"
            ) {
                if matches!(a, "-q" | "--quiet") {
                    gflags.quiet = true;
                } else if a == "--no-quiet" {
                    gflags.quiet = false;
                } else if a == "--log-http" {
                    gflags.log_http = Some(true);
                } else if a == "--no-log-http" {
                    gflags.log_http = Some(false);
                } else if a == "--user-output-enabled" {
                    gflags.user_output_enabled = Some(true);
                } else if a == "--no-user-output-enabled" {
                    gflags.user_output_enabled = Some(false);
                }
                i += 1;
                continue;
            }
            if let Some((flag_name, flag_val)) = a.split_once('=')
                && VALUE_FLAGS.contains(&flag_name)
            {
                apply_value_flag(&mut gflags, flag_name, flag_val.to_string());
                i += 1;
                continue;
            }
            if VALUE_FLAGS.contains(&a) {
                if i + 1 >= args.len() {
                    eprintln!("ERROR: ({cmd_dot}) argument {a}: expected one argument");
                    return Err(2);
                }
                apply_value_flag(&mut gflags, a, args[i + 1].clone());
                i += 2;
                continue;
            }
            if a.starts_with('-') && a != "-" {
                extra_bad.push(a.to_string());
                i += 1;
                continue;
            }
        }
        if action.is_none() {
            action = Some(a.to_string());
        } else {
            extra_pos.push(a.to_string());
        }
        i += 1;
    }

    if show_help {
        return Ok(ParsedHelperArgs {
            action,
            gflags,
            ignore_unknown,
            show_help: true,
        });
    }
    if !extra_bad.is_empty() {
        eprintln!(
            "ERROR: ({cmd_dot}) unrecognized arguments: {}",
            extra_bad.join(" ")
        );
        return Err(2);
    }
    if !extra_pos.is_empty() {
        eprintln!(
            "ERROR: ({cmd_dot}) unrecognized arguments: {}",
            extra_pos.join(" ")
        );
        return Err(2);
    }
    if let Some(ref v) = gflags.verbosity
        && !matches!(
            v.as_str(),
            "debug" | "info" | "warning" | "error" | "critical" | "none"
        )
    {
        eprintln!(
            "ERROR: ({cmd_dot}) argument --verbosity: Invalid choice: '{v}'. Expected one of: debug, info, warning, error, critical, none."
        );
        return Err(2);
    }
    if let Some(ref fmt) = gflags.format
        && let Err(e) = gcloud_format::validate_format(fmt)
    {
        eprintln!("ERROR: ({cmd_dot}) {e}");
        return Err(1);
    }
    Ok(ParsedHelperArgs {
        action,
        gflags,
        ignore_unknown,
        show_help: false,
    })
}
