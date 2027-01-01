mod native_cli_meta;

use gcloud_commands::{CommandOutput, dispatch_native};
use gcloud_core::{GcloudError, GlobalFlags, RuntimeContext};
use gcloud_declarative::{ParsedCmdArgs, execute_declarative};
use gcloud_registry::{ReleaseTrack, ShardedHelpView, ShardedRegistryView};
use std::io::Write;
use std::sync::OnceLock;

static EMBEDDED_SHARDED_REGISTRY: &[u8] =
    include_bytes!("../../../registry/compiled/gcloud-registry.sharded.bin");

static EMBEDDED_SHARDED_HELP: &[u8] =
    include_bytes!("../../../registry/compiled/gcloud-help.sharded.bin");

static LOADED_REGISTRY: OnceLock<ShardedRegistryView<'static>> = OnceLock::new();
static LOADED_HELP: OnceLock<ShardedHelpView<'static>> = OnceLock::new();

pub fn get_registry() -> &'static ShardedRegistryView<'static> {
    LOADED_REGISTRY.get_or_init(|| {
        ShardedRegistryView::open(EMBEDDED_SHARDED_REGISTRY)
            .expect("embedded sharded gcloud registry is corrupted")
    })
}

pub fn get_help_archive() -> &'static ShardedHelpView<'static> {
    LOADED_HELP.get_or_init(|| {
        ShardedHelpView::open(EMBEDDED_SHARDED_HELP)
            .expect("embedded sharded gcloud help archive is corrupted")
    })
}

/// BusyBox-style multicall entrypoint: checks `argv[0]` basename (or `--multicall <applet>`)
/// to dispatch any of the 10 compiled-in companion plugin applets in O(1) without touching the
/// SDK registry; falls back to normal `gcloud` CLI execution otherwise.
pub fn run_multicall_cli<I, S>(argv0: &str, raw_args: I) -> i32
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args_vec: Vec<String> = raw_args.into_iter().map(Into::into).collect();
    if let Some(code) = gcloud_plugins::dispatch_multicall(argv0, &args_vec) {
        return code;
    }
    if let Some(first) = args_vec.first() {
        if first == "--list-applets" {
            for a in gcloud_plugins::MULTICALL_APPLETS {
                println!("{a}");
            }
            return 0;
        }
        if first == "--multicall"
            && let Some(applet) = args_vec.get(1)
        {
            if let Some(code) = gcloud_plugins::dispatch_multicall(applet, &args_vec[2..]) {
                return code;
            }
            eprintln!(
                "ERROR: Unknown multicall applet '{applet}'. Available: {}",
                gcloud_plugins::MULTICALL_APPLETS.join(", ")
            );
            return 2;
        }
    }
    run_cli(args_vec)
}

pub fn run_cli<I, S>(raw_args: I) -> i32
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args_vec: Vec<String> = raw_args.into_iter().map(Into::into).collect();
    match execute_args(&args_vec) {
        Ok(out) => {
            if let Some(ref bytes) = out.stdout_bytes {
                if !bytes.is_empty() {
                    let _ = std::io::stdout().write_all(bytes);
                }
            } else if !out.stdout.is_empty() {
                let _ = std::io::stdout().write_all(out.stdout.as_bytes());
            }
            if !out.stderr.is_empty() {
                let _ = std::io::stderr().write_all(out.stderr.as_bytes());
            }
            out.exit_code
        }
        Err(GcloudError::DryRun) => 0,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "{err}");
            err.exit_code()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImmediateExitAction {
    ShortHelp,
    FullHelp,
    Version,
}

#[derive(Debug, Default)]
struct ParseMeta {
    unknown_short_flags: Vec<String>,
    raw_limits: Vec<String>,
    raw_page_sizes: Vec<String>,
    raw_verbosities: Vec<(usize, String)>,
    raw_projects: Vec<String>,
    uri_flag_seen: Option<&'static str>,
    raw_sort_by: Option<String>,
    version_before_cmd: bool,
    version_flag_raw: Option<String>,
    first_exit_action: Option<ImmediateExitAction>,
    exit_track: Option<ReleaseTrack>,
    exit_cmd_tokens: Option<Vec<String>>,
    projects_before_exit: Vec<String>,
    verbosities_before_exit: Vec<(usize, String)>,
    user_output_before_exit: Option<bool>,
    /// `(cmd_tokens_len_when_seen, flag_name_without_dashes)` for non-global flags
    /// so subcommand-specific flags placed before the leaf command are rejected with exit 2.
    cmd_flag_positions: Vec<(usize, String)>,
    /// Original raw CLI tokens for command flags (`--flag=val` or `--flag`) so unrecognized
    /// argument errors preserve `=VALUE` and emit `(did you mean '--...'?)` hints.
    raw_flag_tokens: std::collections::HashMap<String, String>,
    saw_double_dash: bool,
}

fn execute_args(raw: &[String]) -> gcloud_core::Result<CommandOutput> {
    // Expand --flags-file if present
    let expanded = expand_flags_files(raw)?;
    let (global_flags, track, cmd_tokens, cmd_args, meta) = parse_argv(&expanded)?;
    let cfg_check = gcloud_core::ConfigStore::open(global_flags.configuration.as_deref());
    let is_help_request = matches!(
        meta.first_exit_action,
        Some(ImmediateExitAction::ShortHelp | ImmediateExitAction::FullHelp)
    );
    let suppress_output = if meta.first_exit_action == Some(ImmediateExitAction::Version) {
        // Upstream Calliope left-to-right FunctionExitAction: `--no-user-output-enabled` only
        // suppresses `--version` if it appeared BEFORE `--version` (or via config/env).
        let mut flags_before_exit = global_flags.clone();
        flags_before_exit.user_output_enabled = meta.user_output_before_exit;
        !cfg_check.get_bool("core", "user_output_enabled", &flags_before_exit)
            && cfg_check
                .get_explicit_property("core", "user_output_enabled", &flags_before_exit)
                .is_some()
    } else {
        !cfg_check.get_bool("core", "user_output_enabled", &global_flags)
            && cfg_check
                .get_explicit_property("core", "user_output_enabled", &global_flags)
                .is_some()
    };
    let mut out = execute_parsed(global_flags, track, cmd_tokens, cmd_args, meta)?;
    if suppress_output && !is_help_request {
        out.stdout.clear();
        out.stdout_bytes = None;
        if out.exit_code == 0 {
            out.stderr.clear();
        }
    }
    Ok(out)
}

fn validate_global_flags(
    dot_path: &str,
    cmd_leaf: Option<&str>,
    global: &GlobalFlags,
    meta: &ParseMeta,
    spec: Option<&gcloud_registry::DeclarativeCommandSpec>,
    check_format: bool,
) -> gcloud_core::Result<()> {
    let active_track = if dot_path.starts_with("gcloud.alpha.") {
        ReleaseTrack::Alpha
    } else if dot_path.starts_with("gcloud.beta.") {
        ReleaseTrack::Beta
    } else if dot_path.starts_with("gcloud.preview.") {
        ReleaseTrack::Preview
    } else {
        ReleaseTrack::Ga
    };
    let spec_has_flag = |flag_name: &str| {
        spec.is_some_and(|s| {
            s.params.iter().any(|p| {
                p.arg_name == flag_name
                    && !p.is_positional
                    && (p.release_tracks.is_empty() || p.release_tracks.contains(&active_track))
            })
        })
    };
    let spec_has_bool_flag = |flag_name: &str| -> bool {
        spec.is_some_and(|s| {
            s.params.iter().any(|p| {
                p.arg_name == flag_name
                    && !p.is_positional
                    && p.param_type == "bool"
                    && (p.release_tracks.is_empty() || p.release_tracks.contains(&active_track))
            })
        })
    };
    if !meta.unknown_short_flags.is_empty() {
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: meta.unknown_short_flags.join(" "),
        });
    }
    // R27-S2-15 + R29-S2-2: Upstream `StoreProperty(properties.VALUES.core.project)` validates EVERY
    // non-empty `--project` value left-to-right at startup (an earlier invalid `--project` cannot be
    // masked by a later valid `--project`).
    for proj in &meta.raw_projects {
        if !proj.is_empty() {
            let store = gcloud_core::ConfigStore::open(global.configuration.as_deref());
            store.validate_property_value("core", "project", proj, "gcloud")?;
        }
    }
    if meta.raw_projects.is_empty()
        && let Some(ref proj) = global.project
        && !proj.is_empty()
    {
        let store = gcloud_core::ConfigStore::open(global.configuration.as_deref());
        store.validate_property_value("core", "project", proj, "gcloud")?;
    }
    if global.version && cmd_leaf.is_some() {
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: "--version".to_string(),
        });
    }
    for (_, v) in &meta.raw_verbosities {
        const VALID: &[&str] = &["critical", "debug", "error", "info", "none", "warning"];
        if !VALID.contains(&v.as_str()) {
            return Err(GcloudError::InvalidArgument {
                command: dot_path.to_string(),
                flag: "--verbosity".to_string(),
                message: format!(
                    "Invalid choice: '{v}'.\nValid choices are [critical, debug, error, info, none, warning]."
                ),
            });
        }
    }
    let ga_dot_path = dot_path
        .strip_prefix("gcloud.alpha.")
        .or_else(|| dot_path.strip_prefix("gcloud.beta."))
        .or_else(|| dot_path.strip_prefix("gcloud.preview."))
        .map(|rest| format!("gcloud.{rest}"))
        .unwrap_or_else(|| dot_path.to_string());
    let native_meta = native_cli_meta::lookup_native_meta_by_dot(&ga_dot_path);
    let is_help_cmd = ga_dot_path == "gcloud.help";
    let is_list_like = if spec.is_some_and(|s| s.disable_paging_flags) {
        false
    } else if let Some(nm) = native_meta {
        nm.list_flags != 0
    } else if let Some(s) = spec {
        if let Some(ct) = s.command_type.as_deref() {
            ct == "LIST" || (ct == "GENERIC" && s.is_list)
        } else {
            s.is_list
                || cmd_leaf.is_some_and(|leaf| {
                    leaf.starts_with("list")
                        || matches!(
                            leaf,
                            "pull" | "search" | "search-all-resources" | "search-all-iam-policies"
                        )
                })
        }
    } else {
        cmd_leaf.is_some_and(|leaf| {
            leaf.starts_with("list")
                || matches!(
                    leaf,
                    "pull" | "search" | "search-all-resources" | "search-all-iam-policies"
                )
        })
    };
    let is_excluded = |f: &str| spec.is_some_and(|s| s.excluded_flags.iter().any(|e| e == f));
    let is_get_iam_policy = spec
        .and_then(|s| s.command_type.as_deref())
        .is_some_and(|ct| ct == "GET_IAM_POLICY");
    let allows_limit = !is_excluded("limit")
        && if is_help_cmd {
            true
        } else if let Some(nm) = native_meta {
            (nm.list_flags & native_cli_meta::LF_LIMIT) != 0
        } else {
            is_list_like || is_get_iam_policy
        };
    let allows_page_size = !is_excluded("page-size")
        && if is_help_cmd {
            true
        } else if let Some(nm) = native_meta {
            (nm.list_flags & native_cli_meta::LF_PAGE_SIZE) != 0
        } else {
            is_list_like || is_get_iam_policy
        };
    let allows_uri = !is_excluded("uri")
        && if let Some(nm) = native_meta {
            (nm.list_flags & native_cli_meta::LF_URI) != 0
        } else if let Some(s) = spec {
            is_list_like && s.response_id_field.is_some()
        } else {
            is_list_like
        };
    let allows_filter = !is_excluded("filter")
        && if is_help_cmd {
            true
        } else if let Some(nm) = native_meta {
            (nm.list_flags & native_cli_meta::LF_FILTER) != 0
        } else {
            is_list_like || is_get_iam_policy
        };
    let allows_sort_by = !is_excluded("sort-by")
        && if is_help_cmd {
            true
        } else if let Some(nm) = native_meta {
            (nm.list_flags & native_cli_meta::LF_SORT_BY) != 0
        } else {
            is_list_like || is_get_iam_policy
        };
    for raw_lim in &meta.raw_limits {
        let custom_limit = spec_has_flag("limit");
        if !allows_limit && !custom_limit {
            return Err(GcloudError::UnrecognizedArguments {
                command: dot_path.to_string(),
                args: format!("--limit={raw_lim}"),
            });
        }
        if raw_lim != "unlimited" || custom_limit {
            match gcloud_core::parse_py_int(raw_lim) {
                None => {
                    return Err(GcloudError::InvalidArgument {
                        command: dot_path.to_string(),
                        flag: "--limit".to_string(),
                        message: format!("Value must be an integer; received: {raw_lim}"),
                    });
                }
                Some(n) if n < 1 && allows_limit => {
                    return Err(GcloudError::InvalidArgument {
                        command: dot_path.to_string(),
                        flag: "--limit".to_string(),
                        message: format!("Value must be greater than or equal to 1; received: {n}"),
                    });
                }
                Some(_) => {}
            }
        }
    }
    for raw_ps in &meta.raw_page_sizes {
        let custom_ps = spec_has_flag("page-size");
        if !allows_page_size && !custom_ps {
            return Err(GcloudError::UnrecognizedArguments {
                command: dot_path.to_string(),
                args: format!("--page-size={raw_ps}"),
            });
        }
        if raw_ps != "unlimited" || custom_ps {
            match gcloud_core::parse_py_int(raw_ps) {
                None => {
                    return Err(GcloudError::InvalidArgument {
                        command: dot_path.to_string(),
                        flag: "--page-size".to_string(),
                        message: format!("Value must be an integer; received: {raw_ps}"),
                    });
                }
                Some(n) if n < 1 && allows_page_size => {
                    return Err(GcloudError::InvalidArgument {
                        command: dot_path.to_string(),
                        flag: "--page-size".to_string(),
                        message: format!("Value must be greater than or equal to 1; received: {n}"),
                    });
                }
                Some(_) => {}
            }
        }
    }
    if let Some(uri_flag) = meta.uri_flag_seen {
        let uri_allowed_by_spec = if uri_flag == "--no-uri" {
            spec_has_bool_flag("uri")
        } else {
            spec_has_flag("uri")
        };
        if !uri_allowed_by_spec && !allows_uri {
            return Err(GcloudError::UnrecognizedArguments {
                command: dot_path.to_string(),
                args: uri_flag.to_string(),
            });
        }
    }
    if let Some(ref raw_sb) = meta.raw_sort_by
        && !allows_sort_by
        && !spec_has_flag("sort-by")
    {
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: format!("--sort-by={raw_sb}"),
        });
    }
    if let Some(ref flt) = global.filter
        && !allows_filter
        && !spec_has_flag("filter")
    {
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: format!("--filter={flt}"),
        });
    }
    if check_format
        && let Some(ref fmt) = global.format
        && let Err(msg) = gcloud_format::validate_format(fmt)
    {
        return Err(GcloudError::CommandError {
            command: dot_path.to_string(),
            message: msg,
        });
    }
    if check_format
        && let Some(ref flt) = global.filter
        && !spec_has_flag("filter")
        && let Err(msg) = gcloud_format::filter::validate_filter(flt)
    {
        return Err(GcloudError::CommandError {
            command: dot_path.to_string(),
            message: msg,
        });
    }
    Ok(())
}

fn execute_parsed(
    global_flags: GlobalFlags,
    track: ReleaseTrack,
    cmd_tokens: Vec<String>,
    cmd_args: ParsedCmdArgs,
    meta: ParseMeta,
) -> gcloud_core::Result<CommandOutput> {
    // R28-S2-1 + R29-S2-1 + R29-S2-2: Honor left-to-right Calliope exit action precedence
    // (`-h`, `--help`, `-v`/`--version`), snapshot `(track, cmd_tokens)` at the exit action,
    // validate EVERY `--project` occurrence left-to-right, and attribute ancestor `--verbosity`
    // errors to the parser level where `--verbosity` appeared.
    let exit_track = meta.exit_track.unwrap_or(track);
    let exit_cmd_tokens: &[String] = meta
        .exit_cmd_tokens
        .as_deref()
        .unwrap_or(cmd_tokens.as_slice());
    let track_dot_prefix = |t: ReleaseTrack| match t {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    let validate_pre_exit_flags = || -> gcloud_core::Result<()> {
        for proj in &meta.projects_before_exit {
            if !proj.is_empty() {
                let store = gcloud_core::ConfigStore::open(global_flags.configuration.as_deref());
                store.validate_property_value("core", "project", proj, "gcloud")?;
            }
        }
        for (v_cmd_len, v) in &meta.verbosities_before_exit {
            // Upstream Calliope argparse validates `--verbosity` when leaving an ancestor parser
            // (`v_cmd_len < exit_cmd_tokens.len()`, e.g. `gcloud --verbosity=bogus config list --help`),
            // while same-parser `--help` (`gcloud --verbosity=bogus --help` or
            // `gcloud config list --verbosity=bogus --help`) exits 0 before choice validation.
            if *v_cmd_len >= exit_cmd_tokens.len() {
                continue;
            }
            const VALID: &[&str] = &["critical", "debug", "error", "info", "none", "warning"];
            if !VALID.contains(&v.as_str()) {
                let err_dot = if *v_cmd_len == 0 {
                    track_dot_prefix(exit_track).to_string()
                } else {
                    format!(
                        "{}.{}",
                        track_dot_prefix(exit_track),
                        exit_cmd_tokens[..*v_cmd_len].join(".")
                    )
                };
                return Err(GcloudError::InvalidArgument {
                    command: err_dot,
                    flag: "--verbosity".to_string(),
                    message: format!(
                        "Invalid choice: '{v}'.\nValid choices are [critical, debug, error, info, none, warning]."
                    ),
                });
            }
        }
        Ok(())
    };
    match meta.first_exit_action {
        Some(ImmediateExitAction::Version) => {
            validate_pre_exit_flags()?;
            let mut ver_flags = global_flags;
            ver_flags.format = None;
            ver_flags.filter = None;
            ver_flags.flatten.clear();
            let ctx = RuntimeContext::new(ver_flags, "gcloud.version".into());
            return gcloud_commands::meta::cmd_version(&ctx);
        }
        Some(ImmediateExitAction::ShortHelp) => {
            validate_pre_exit_flags()?;
            return Ok(render_short_help(exit_cmd_tokens, exit_track));
        }
        Some(ImmediateExitAction::FullHelp) => {
            validate_pre_exit_flags()?;
            let help_universe =
                gcloud_core::ConfigStore::open(global_flags.configuration.as_deref())
                    .get_property("core", "universe_domain", &global_flags)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "googleapis.com".to_string());
            return Ok(render_help_with_universe(
                exit_cmd_tokens,
                exit_track,
                &help_universe,
            ));
        }
        None => {}
    }
    if global_flags.version && cmd_tokens.is_empty() && track != ReleaseTrack::Ga {
        let root_dot = match track {
            ReleaseTrack::Ga => "gcloud",
            ReleaseTrack::Beta => "gcloud.beta",
            ReleaseTrack::Alpha => "gcloud.alpha",
            ReleaseTrack::Preview => "gcloud.preview",
        };
        let raw_v = meta.version_flag_raw.as_deref().unwrap_or("--version");
        let args_msg = if raw_v == "-v" {
            "-v".to_string()
        } else {
            "--version (did you mean '--verbosity'?)".to_string()
        };
        return Err(GcloudError::UnrecognizedArguments {
            command: root_dot.to_string(),
            args: args_msg,
        });
    }
    if cmd_tokens.is_empty() {
        let root_dot = match track {
            ReleaseTrack::Ga => "gcloud",
            ReleaseTrack::Beta => "gcloud.beta",
            ReleaseTrack::Alpha => "gcloud.alpha",
            ReleaseTrack::Preview => "gcloud.preview",
        };
        if meta.saw_double_dash
            || !meta.unknown_short_flags.is_empty()
            || !cmd_args.flags.is_empty()
            || !cmd_args.positionals.is_empty()
        {
            let mut bad = meta.unknown_short_flags.clone();
            for k in cmd_args.flags.keys() {
                bad.push(
                    meta.raw_flag_tokens
                        .get(k)
                        .cloned()
                        .unwrap_or_else(|| format!("--{k}")),
                );
            }
            if meta.saw_double_dash && cmd_args.positionals.is_empty() {
                bad.push("--".to_string());
            } else {
                bad.extend(cmd_args.positionals.iter().cloned());
            }
            let rendered = format_unrecognized_flags_with_suggestions(&bad, &[]);
            return Err(GcloudError::UnrecognizedArguments {
                command: root_dot.to_string(),
                args: rendered,
            });
        }
        validate_global_flags(root_dot, None, &global_flags, &meta, None, false)?;
        // Bare `gcloud` (no args) exits 2 with exact upstream stderr listing.
        if track == ReleaseTrack::Ga
            && let Some(bare) = get_help_archive().get_page("__bare__")
        {
            return Ok(CommandOutput {
                stdout: String::new(),
                stdout_bytes: None,
                stderr: bare,
                exit_code: 2,
            });
        }
        let help = render_help(&cmd_tokens, track);
        return Ok(CommandOutput {
            stdout: String::new(),
            stdout_bytes: None,
            stderr: format!(
                "ERROR: ({root_dot}) Command name argument expected.\n\n{}",
                help.stdout
            ),
            exit_code: 2,
        });
    }
    if cmd_tokens.first().map(|s| s.as_str()) == Some("topic") {
        if track == ReleaseTrack::Preview {
            let alt = format_alternate_tracks(
                &cmd_tokens[..1],
                &[ReleaseTrack::Ga, ReleaseTrack::Beta, ReleaseTrack::Alpha],
            );
            return Err(GcloudError::InvalidChoice {
                command: "gcloud.preview".to_string(),
                choice: "topic".to_string(),
                detail: alt,
            });
        }
        let track_dot = match track {
            ReleaseTrack::Ga => "gcloud.topic".to_string(),
            ReleaseTrack::Beta => "gcloud.beta.topic".to_string(),
            ReleaseTrack::Alpha => "gcloud.alpha.topic".to_string(),
            ReleaseTrack::Preview => "gcloud.preview.topic".to_string(),
        };
        if cmd_tokens.len() == 1 {
            if !meta.unknown_short_flags.is_empty()
                || !cmd_args.flags.is_empty()
                || meta.saw_double_dash
            {
                let mut bad = meta.unknown_short_flags.clone();
                for k in cmd_args.flags.keys() {
                    bad.push(format!("--{k}"));
                }
                if meta.saw_double_dash {
                    bad.push("--".to_string());
                }
                return Err(GcloudError::UnrecognizedArguments {
                    command: track_dot,
                    args: bad.join(" "),
                });
            }
            validate_global_flags(&track_dot, Some("topic"), &global_flags, &meta, None, false)?;
            let reg = get_registry();
            if let Some(group) = reg.get_group("topic") {
                return Ok(CommandOutput {
                    stdout: String::new(),
                    stdout_bytes: None,
                    stderr: format_missing_subcommand_error(
                        reg, &track_dot, "topic", track, &group,
                    ),
                    exit_code: 2,
                });
            }
        }
        // Validate topic existence BEFORE rejecting unknown flags (`gcloud topic bogus --flag` -> Invalid choice)
        let topic_key = format!("topic {}", cmd_tokens[1]);
        let page = match get_help_archive().get_page(&topic_key) {
            Some(p) => p,
            None => {
                let reg = get_registry();
                let usage = format_invalid_choice_usage(reg, "topic", track);
                return Err(GcloudError::InvalidChoice {
                    command: track_dot,
                    choice: cmd_tokens[1].clone(),
                    detail: usage,
                });
            }
        };
        let topic_dot = format!("{track_dot}.{}", cmd_tokens[1]);
        validate_global_flags(
            &topic_dot,
            Some(&cmd_tokens[1]),
            &global_flags,
            &meta,
            None,
            false,
        )?;
        if !meta.unknown_short_flags.is_empty()
            || !cmd_args.flags.is_empty()
            || !cmd_args.positionals.is_empty()
            || cmd_tokens.len() > 2
            || meta.saw_double_dash
        {
            let mut bad = meta.unknown_short_flags.clone();
            for k in cmd_args.flags.keys() {
                bad.push(format!("--{k}"));
            }
            if meta.saw_double_dash {
                bad.push("--".to_string());
            }
            bad.extend(cmd_tokens[2..].iter().cloned());
            bad.extend(cmd_args.positionals.iter().cloned());
            return Err(GcloudError::UnrecognizedArguments {
                command: topic_dot,
                args: bad.join(" "),
            });
        }
        return Ok(CommandOutput::ok(apply_console_bullets(page)));
    }
    if cmd_tokens.first().map(|s| s.as_str()) == Some("help") {
        let help_dot = match track {
            ReleaseTrack::Ga => "gcloud.help",
            ReleaseTrack::Beta => "gcloud.beta.help",
            ReleaseTrack::Alpha => "gcloud.alpha.help",
            ReleaseTrack::Preview => "gcloud.preview.help",
        };
        if !meta.unknown_short_flags.is_empty() || !cmd_args.flags.is_empty() {
            let mut bad = meta.unknown_short_flags.clone();
            for k in cmd_args.flags.keys() {
                bad.push(format!("--{k}"));
            }
            return Err(GcloudError::UnrecognizedArguments {
                command: help_dot.to_string(),
                args: bad.join(" "),
            });
        }
        validate_global_flags(help_dot, Some("help"), &global_flags, &meta, None, false)?;
        // Support `gcloud help [COMMAND...] -- SEARCH_TERMS` (upstream `surface/help.py:90-137`)
        if !cmd_args.positionals.is_empty() {
            let mut search_terms: Vec<String> = cmd_tokens[1..].to_vec();
            search_terms.extend(cmd_args.positionals.iter().cloned());
            return Ok(search_help_terms(&search_terms));
        }
        // Upstream `gcloud [beta|alpha] help [COMMAND...]` always resolves `COMMAND...`
        // from the root GA CLI tree unless `COMMAND[0]` explicitly names `alpha`/`beta`/`preview`.
        let mut rest = &cmd_tokens[1..];
        let mut help_track = ReleaseTrack::Ga;
        if let Some(first) = rest.first().map(|s| s.as_str()) {
            match first {
                "alpha" => {
                    help_track = ReleaseTrack::Alpha;
                    rest = &rest[1..];
                }
                "beta" => {
                    help_track = ReleaseTrack::Beta;
                    rest = &rest[1..];
                }
                "preview" => {
                    help_track = ReleaseTrack::Preview;
                    rest = &rest[1..];
                }
                _ => {}
            }
        }
        return Ok(render_help(rest, help_track));
    }

    // Build dotted command path for User-Agent & error messages
    let dot_path = match track {
        ReleaseTrack::Ga => format!("gcloud.{}", cmd_tokens.join(".")),
        ReleaseTrack::Beta => format!("gcloud.beta.{}", cmd_tokens.join(".")),
        ReleaseTrack::Alpha => format!("gcloud.alpha.{}", cmd_tokens.join(".")),
        ReleaseTrack::Preview => format!("gcloud.preview.{}", cmd_tokens.join(".")),
    };

    // Split command tokens into longest matching command path vs trailing positional arguments.
    // Fast-path: check native command prefixes first WITHOUT loading zstd registry!
    let token_refs: Vec<&str> = cmd_tokens.iter().map(|s| s.as_str()).collect();
    if let Some((native_len, effective_dot)) = match_native_prefix(&token_refs, track) {
        let mut full_args = cmd_args.clone();
        let mut pos: Vec<String> = token_refs[native_len..]
            .iter()
            .map(|s| s.to_string())
            .collect();
        pos.append(&mut full_args.positionals);
        full_args.positionals = pos;

        let ctx = RuntimeContext::new(global_flags.clone(), effective_dot.clone());
        gcloud_commands::register_default_api_endpoint_lookup(|api_name| {
            get_registry().get_api(api_name, None).map(|a| a.base_url)
        });
        gcloud_format::set_core_default_format(ctx.config.get_property(
            "core",
            "default_format",
            &ctx.flags,
        ));
        ctx.config.validate_active_config()?;
        reject_misplaced_flags(track, &token_refs, native_len, &meta)?;
        validate_global_flags(
            &effective_dot,
            token_refs.get(native_len - 1).copied(),
            &global_flags,
            &meta,
            None,
            true,
        )?;
        validate_native_flags(
            &effective_dot,
            track,
            &token_refs[..native_len],
            &full_args,
            &meta,
        )?;
        validate_native_arity(
            &effective_dot,
            &token_refs[..native_len],
            &full_args,
            meta.saw_double_dash,
        )?;
        let _ = gcloud_format::take_transform_error();
        gcloud_format::set_screen_reader(ctx.config.get_bool(
            "accessibility",
            "screen_reader",
            &ctx.flags,
        ));
        gcloud_format::set_active_flag_symbols(build_flag_symbols(&global_flags, &full_args));
        if token_refs[..native_len] == ["cheat-sheet"] {
            return Ok(render_help(&["cheat-sheet".to_string()], track));
        }
        match dispatch_native(&ctx, &token_refs[..native_len], &full_args) {
            Ok(Some(out)) => {
                if let Some((is_fatal, msg)) = gcloud_format::take_transform_error() {
                    return Err(format_transform_error(&effective_dot, is_fatal, msg));
                }
                return Ok(out);
            }
            Ok(None) => {}
            Err(GcloudError::AuthError(msg)) => {
                return Err(GcloudError::CommandError {
                    command: effective_dot,
                    message: msg,
                });
            }
            Err(e) => return Err(e),
        }
    }

    // GA-only SDK meta commands do not exist under alpha/beta/preview (must reject before registry lookup)
    if track != ReleaseTrack::Ga
        && matches!(
            token_refs.first().copied(),
            Some("version" | "info" | "components")
        )
    {
        let track_prefix = match track {
            ReleaseTrack::Ga => "gcloud",
            ReleaseTrack::Beta => "gcloud.beta",
            ReleaseTrack::Alpha => "gcloud.alpha",
            ReleaseTrack::Preview => "gcloud.preview",
        };
        let alt = format_alternate_tracks(&cmd_tokens, &[ReleaseTrack::Ga]);
        return Err(GcloudError::InvalidChoice {
            command: track_prefix.to_string(),
            choice: token_refs[0].to_string(),
            detail: alt,
        });
    }

    // Fallback: load compiled SDK registry (all 7,919 commands, 3,373 declarative YAML, 210 APIs)
    let reg = get_registry();

    // Find longest prefix matching a command in the sharded registry (~0.1ms!)
    for split in (1..=token_refs.len()).rev() {
        let candidate = token_refs[..split].join(" ");
        if let Some(entry) = reg.get_command(&candidate)
            && entry.release_tracks.contains(&track)
        {
            if let Some(spec) = &entry.declarative {
                let mut full_args = cmd_args.clone();
                let mut pos: Vec<String> =
                    token_refs[split..].iter().map(|s| s.to_string()).collect();
                pos.append(&mut full_args.positionals);
                full_args.positionals = pos;

                let effective_dot = match track {
                    ReleaseTrack::Ga => format!("gcloud.{}", token_refs[..split].join(".")),
                    ReleaseTrack::Beta => {
                        format!("gcloud.beta.{}", token_refs[..split].join("."))
                    }
                    ReleaseTrack::Alpha => {
                        format!("gcloud.alpha.{}", token_refs[..split].join("."))
                    }
                    ReleaseTrack::Preview => {
                        format!("gcloud.preview.{}", token_refs[..split].join("."))
                    }
                };
                let ctx = RuntimeContext::new(global_flags.clone(), effective_dot.clone());
                gcloud_format::set_core_default_format(ctx.config.get_property(
                    "core",
                    "default_format",
                    &ctx.flags,
                ));
                ctx.config.validate_active_config()?;
                reject_misplaced_flags(track, &token_refs, split, &meta)?;
                validate_global_flags(
                    &effective_dot,
                    token_refs.get(split - 1).copied(),
                    &global_flags,
                    &meta,
                    Some(spec),
                    true,
                )?;
                validate_declarative_flags(
                    &effective_dot,
                    &token_refs[..split],
                    track,
                    entry.kind,
                    spec,
                    reg,
                    &full_args,
                    &meta,
                )?;
                if meta.saw_double_dash {
                    let has_pos_res = spec.resource_is_positional
                        && (spec.track_resource_inlines.contains_key(&track)
                            || spec.track_resource_refs.contains_key(&track)
                            || spec.resource_inline.is_some()
                            || spec.resource_ref.is_some());
                    let has_pos_param = spec.params.iter().any(|p| {
                        p.is_positional
                            && (p.release_tracks.is_empty() || p.release_tracks.contains(&track))
                    });
                    if !has_pos_res && !has_pos_param {
                        return Err(GcloudError::UnrecognizedArguments {
                            command: effective_dot,
                            args: "--".to_string(),
                        });
                    }
                }
                let _ = gcloud_format::take_transform_error();
                gcloud_format::set_screen_reader(ctx.config.get_bool(
                    "accessibility",
                    "screen_reader",
                    &ctx.flags,
                ));
                gcloud_format::set_active_flag_symbols(build_flag_symbols(
                    &global_flags,
                    &full_args,
                ));
                let stdout =
                    execute_declarative(&ctx, reg, spec, &full_args).map_err(|e| match e {
                        GcloudError::AuthError(msg) => GcloudError::CommandError {
                            command: effective_dot.clone(),
                            message: msg,
                        },
                        other => other,
                    })?;
                if let Some((is_fatal, msg)) = gcloud_format::take_transform_error() {
                    return Err(format_transform_error(&effective_dot, is_fatal, msg));
                }
                let is_list = spec.is_list || token_refs.get(split - 1).copied() == Some("list");
                let stderr = if is_list
                    && stdout.is_empty()
                    && ctx.flags.format.is_none()
                    && ctx.user_output_enabled()
                {
                    "Listed 0 items.\n".to_string()
                } else {
                    String::new()
                };
                return Ok(CommandOutput::with_stderr(stdout, stderr));
            } else {
                let effective_dot = match track {
                    ReleaseTrack::Ga => format!("gcloud.{}", token_refs[..split].join(".")),
                    ReleaseTrack::Beta => {
                        format!("gcloud.beta.{}", token_refs[..split].join("."))
                    }
                    ReleaseTrack::Alpha => {
                        format!("gcloud.alpha.{}", token_refs[..split].join("."))
                    }
                    ReleaseTrack::Preview => {
                        format!("gcloud.preview.{}", token_refs[..split].join("."))
                    }
                };
                reject_misplaced_flags(track, &token_refs, split, &meta)?;
                validate_global_flags(
                    &effective_dot,
                    token_refs.get(split - 1).copied(),
                    &global_flags,
                    &meta,
                    None,
                    true,
                )?;
                return Err(GcloudError::CommandError {
                    command: effective_dot,
                    message: format!(
                        "Command `gcloud {}` is registered in SDK {} (surface Python command) and scheduled for native Rust port.",
                        candidate, reg.index.sdk_version
                    ),
                });
            }
        }
    }

    // Check if the tokens match a command group (print group help + exit 2 like Python gcloud)
    let full_key = token_refs.join(" ");
    let track_prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    if let Some(group) = reg.get_group(&full_key) {
        if !group.release_tracks.contains(&track) {
            let alt = format_alternate_tracks(&cmd_tokens, &group.public_tracks);
            let parent = if token_refs.len() > 1 {
                format!(
                    "{track_prefix}.{}",
                    token_refs[..token_refs.len() - 1].join(".")
                )
            } else {
                track_prefix.to_string()
            };
            let leaf = token_refs.last().copied().unwrap_or("");
            return Err(GcloudError::InvalidChoice {
                command: parent,
                choice: leaf.to_string(),
                detail: alt,
            });
        }
        if meta.saw_double_dash
            || !meta.unknown_short_flags.is_empty()
            || !cmd_args.flags.is_empty()
            || !cmd_args.positionals.is_empty()
        {
            let mut bad = meta.unknown_short_flags.clone();
            for k in cmd_args.flags.keys() {
                let is_valid_group_flag = (1..=token_refs.len())
                    .any(|idx| is_group_level_flag(&token_refs[..idx].join(" "), k));
                if !is_valid_group_flag {
                    bad.push(format!("--{k}"));
                }
            }
            if meta.saw_double_dash && cmd_args.positionals.is_empty() {
                bad.push("--".to_string());
            } else {
                bad.extend(cmd_args.positionals.iter().cloned());
            }
            if !bad.is_empty() {
                return Err(GcloudError::UnrecognizedArguments {
                    command: dot_path,
                    args: bad.join(" "),
                });
            }
        }
        validate_global_flags(
            &dot_path,
            token_refs.last().copied(),
            &global_flags,
            &meta,
            None,
            false,
        )?;
        return Ok(CommandOutput {
            stdout: String::new(),
            stdout_bytes: None,
            stderr: format_missing_subcommand_error(reg, &dot_path, &full_key, track, &group),
            exit_code: 2,
        });
    }

    // R28-S2-6 + R29-S2-3: Nested/duplicate release track tokens (`gcloud alpha beta`,
    // `gcloud beta beta`, `gcloud alpha alpha`) report an alternate-track hint matching Calliope.
    if track != ReleaseTrack::Ga
        && let Some(&first_tok) = token_refs.first()
        && let Some(target_track) = match first_tok {
            "alpha" => Some(ReleaseTrack::Alpha),
            "beta" => Some(ReleaseTrack::Beta),
            "preview" => Some(ReleaseTrack::Preview),
            _ => None,
        }
    {
        let alt = format_alternate_tracks(&cmd_tokens[1..], &[target_track]);
        return Err(GcloudError::InvalidChoice {
            command: track_prefix.to_string(),
            choice: first_tok.to_string(),
            detail: alt,
        });
    }

    // Check if an intermediate group or leaf command exists in another release track (ga/alpha/beta/preview)
    for split in 1..token_refs.len() {
        let candidate = token_refs[..split].join(" ");
        if let Some(grp) = reg.get_group(&candidate)
            && !grp.release_tracks.is_empty()
            && !grp.release_tracks.contains(&track)
        {
            let parent_key = if split > 1 {
                token_refs[..split - 1].join(" ")
            } else {
                String::new()
            };
            let parent = if split > 1 {
                format!("{track_prefix}.{}", token_refs[..split - 1].join("."))
            } else {
                track_prefix.to_string()
            };
            let leaf = token_refs[split - 1];
            let alt = format_alternate_tracks(&cmd_tokens[..split], &grp.public_tracks);
            let detail = if alt.is_empty() {
                format_invalid_choice_usage(reg, &parent_key, track)
            } else {
                alt
            };
            return Err(GcloudError::InvalidChoice {
                command: parent,
                choice: leaf.to_string(),
                detail,
            });
        }
    }
    for split in (1..=token_refs.len()).rev() {
        let candidate = token_refs[..split].join(" ");
        if let Some(entry) = reg.get_command(&candidate)
            && !entry.release_tracks.contains(&track)
        {
            let parent_key = if split > 1 {
                token_refs[..split - 1].join(" ")
            } else {
                String::new()
            };
            let parent = if split > 1 {
                format!("{track_prefix}.{}", token_refs[..split - 1].join("."))
            } else {
                track_prefix.to_string()
            };
            let leaf = token_refs[split - 1];
            let alt = format_alternate_tracks(&cmd_tokens[..split], &entry.public_tracks);
            let detail = if alt.is_empty() {
                format_invalid_choice_usage(reg, &parent_key, track)
            } else {
                alt
            };
            return Err(GcloudError::InvalidChoice {
                command: parent,
                choice: leaf.to_string(),
                detail,
            });
        }
    }

    // Walk from index 0 to find the deepest valid group on this track and blame the FIRST invalid token
    let mut deepest_valid = 0usize;
    for split in 1..token_refs.len() {
        let cand = token_refs[..split].join(" ");
        if let Some(grp) = reg.get_group(&cand)
            && (grp.release_tracks.is_empty() || grp.release_tracks.contains(&track))
        {
            deepest_valid = split;
        } else {
            break;
        }
    }
    let parent_key = if deepest_valid > 0 {
        token_refs[..deepest_valid].join(" ")
    } else {
        String::new()
    };
    let track_prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    let parent_dot = if parent_key.is_empty() {
        track_prefix.to_string()
    } else {
        format!("{track_prefix}.{}", parent_key.replace(' ', "."))
    };
    let bad_choice = token_refs.get(deepest_valid).copied().unwrap_or("");
    let usage = format_invalid_choice_usage(reg, &parent_key, track);
    Err(GcloudError::InvalidChoice {
        command: parent_dot,
        choice: bad_choice.to_string(),
        detail: usage,
    })
}

/// Fast O(1) prefix matcher for native commands so hot commands never touch the zstd registry.
fn match_native_prefix(tokens: &[&str], track: ReleaseTrack) -> Option<(usize, String)> {
    const NATIVE_PATHS: &[&[&str]] = &[
        &["version"],
        &["info"],
        &["cheat-sheet"],
        &["topic", "formats"],
        &["topic", "filters"],
        &["topic", "projections"],
        &["topic", "configurations"],
        &["topic", "escaping"],
        &["config", "configurations", "list"],
        &["config", "configurations", "create"],
        &["config", "configurations", "activate"],
        &["config", "configurations", "describe"],
        &["config", "configurations", "delete"],
        &["config", "configurations", "rename"],
        &["config", "virtualenv", "describe"],
        &["config", "virtualenv", "create"],
        &["config", "virtualenv", "delete"],
        &["config", "virtualenv", "enable"],
        &["config", "virtualenv", "disable"],
        &["config", "virtualenv", "update"],
        &["config", "list"],
        &["config", "get"],
        &["config", "get-value"],
        &["config", "set"],
        &["config", "unset"],
        &["auth", "application-default", "print-access-token"],
        &["auth", "application-default", "revoke"],
        &["auth", "application-default", "set-quota-project"],
        &["auth", "list"],
        &["auth", "describe"],
        &["auth", "print-access-token"],
        &["auth", "print-identity-token"],
        &["auth", "activate-service-account"],
        &["auth", "configure-docker"],
        &["auth", "revoke"],
        &["components", "repositories", "add"],
        &["components", "repositories", "list"],
        &["components", "repositories", "remove"],
        &["components", "install-links"],
        &["components", "list"],
        &["components", "install"],
        &["components", "remove"],
        &["components", "update"],
        &["emulators", "pubsub", "env-init"],
        &["emulators", "pubsub", "start"],
        &["emulators", "firestore", "start"],
        &["emulators", "datastore", "env-init"],
        &["emulators", "datastore", "env-unset"],
        &["emulators", "datastore", "start"],
        &["emulators", "bigtable", "env-init"],
        &["emulators", "bigtable", "start"],
        &["emulators", "spanner", "env-init"],
        &["emulators", "spanner", "start"],
        &["projects", "list"],
        &["projects", "describe"],
        &["projects", "create"],
        &["projects", "delete"],
        &["projects", "undelete"],
        &["projects", "get-iam-policy"],
        &["projects", "set-iam-policy"],
        &["projects", "add-iam-policy-binding"],
        &["projects", "remove-iam-policy-binding"],
        &["organizations", "list"],
        &["organizations", "describe"],
        &["resource-manager", "folders", "list"],
        &["resource-manager", "folders", "describe"],
        &["resource-manager", "liens", "list"],
        &["compute", "networks", "subnets", "list"],
        &["compute", "instances", "list"],
        &["compute", "instances", "describe"],
        &["compute", "instances", "start"],
        &["compute", "instances", "stop"],
        &["compute", "instances", "reset"],
        &["compute", "instances", "delete"],
        &["compute", "zones", "list"],
        &["compute", "zones", "describe"],
        &["compute", "regions", "list"],
        &["compute", "regions", "describe"],
        &["compute", "disks", "list"],
        &["compute", "disks", "describe"],
        &["compute", "networks", "list"],
        &["compute", "networks", "describe"],
        &["compute", "firewall-rules", "list"],
        &["compute", "firewall-rules", "describe"],
        &["compute", "addresses", "list"],
        &["compute", "routers", "list"],
        &["compute", "machine-types", "list"],
        &["compute", "project-info", "describe"],
        &["compute", "operations", "list"],
        &["storage", "buckets", "list"],
        &["storage", "buckets", "describe"],
        &["storage", "buckets", "create"],
        &["storage", "buckets", "delete"],
        &["storage", "objects", "list"],
        &["storage", "objects", "describe"],
        &["storage", "ls"],
        &["storage", "cat"],
        &["storage", "rm"],
        &["iam", "service-accounts", "keys", "list"],
        &["iam", "service-accounts", "keys", "create"],
        &["iam", "service-accounts", "keys", "delete"],
        &["iam", "service-accounts", "get-iam-policy"],
        &["iam", "service-accounts", "set-iam-policy"],
        &["iam", "service-accounts", "add-iam-policy-binding"],
        &["iam", "service-accounts", "remove-iam-policy-binding"],
        &["iam", "service-accounts", "list"],
        &["iam", "service-accounts", "describe"],
        &["iam", "service-accounts", "create"],
        &["iam", "service-accounts", "delete"],
        &["iam", "roles", "list"],
        &["iam", "roles", "describe"],
        &["services", "list"],
        &["services", "enable"],
        &["services", "disable"],
        &["billing", "accounts", "list"],
        &["billing", "accounts", "describe"],
        &["billing", "projects", "describe"],
        &["billing", "projects", "list"],
        &["run", "services", "list"],
        &["run", "services", "describe"],
        &["run", "jobs", "list"],
        &["container", "clusters", "list"],
        &["container", "clusters", "describe"],
        &["container", "clusters", "get-credentials"],
        &["pubsub", "topics", "list"],
        &["pubsub", "topics", "describe"],
        &["pubsub", "topics", "create"],
        &["pubsub", "topics", "delete"],
        &["pubsub", "topics", "publish"],
        &["pubsub", "subscriptions", "list"],
        &["pubsub", "subscriptions", "describe"],
        &["pubsub", "subscriptions", "create"],
        &["pubsub", "subscriptions", "delete"],
        &["pubsub", "subscriptions", "pull"],
        &["secrets", "versions", "list"],
        &["secrets", "versions", "access"],
        &["secrets", "list"],
        &["secrets", "describe"],
        &["logging", "logs", "list"],
        &["logging", "sinks", "list"],
        &["logging", "read"],
        &["dns", "managed-zones", "list"],
        &["dns", "managed-zones", "describe"],
        &["dns", "record-sets", "list"],
        &["kms", "keyrings", "list"],
        &["kms", "keys", "list"],
        &["sql", "instances", "list"],
        &["sql", "instances", "describe"],
        &["sql", "databases", "list"],
        &["artifacts", "locations", "list"],
        &["artifacts", "repositories", "list"],
        &["artifacts", "repositories", "describe"],
        &["builds", "list"],
        &["builds", "describe"],
        &["functions", "list"],
        &["functions", "describe"],
        &["spanner", "instances", "list"],
        &["spanner", "instances", "describe"],
        &["spanner", "instances", "create"],
        &["spanner", "instances", "delete"],
        &["spanner", "databases", "list"],
        &["spanner", "databases", "describe"],
        &["spanner", "databases", "create"],
        &["spanner", "databases", "delete"],
        &["spanner", "instance-configs", "list"],
        &["bigtable", "instances", "list"],
        &["bigtable", "instances", "describe"],
        &["bigtable", "clusters", "list"],
        &["firestore", "databases", "list"],
        &["firestore", "databases", "describe"],
        &["firestore", "operations", "list"],
        &["datastore", "indexes", "list"],
        &["datastore", "operations", "list"],
        &["alloydb", "clusters", "list"],
        &["alloydb", "clusters", "describe"],
        &["alloydb", "instances", "list"],
        &["dataproc", "clusters", "list"],
        &["dataproc", "clusters", "describe"],
        &["dataproc", "jobs", "list"],
        &["dataflow", "jobs", "list"],
        &["dataflow", "jobs", "show"],
        &["dataflow", "jobs", "describe"],
        &["composer", "environments", "list"],
        &["composer", "environments", "describe"],
        &["scheduler", "jobs", "list"],
        &["scheduler", "jobs", "describe"],
        &["scheduler", "jobs", "pause"],
        &["scheduler", "jobs", "resume"],
        &["tasks", "queues", "list"],
        &["tasks", "queues", "describe"],
        &["monitoring", "policies", "list"],
        &["monitoring", "channels", "list"],
        &["monitoring", "dashboards", "list"],
        &["monitoring", "uptime", "list-configs"],
        &["deploy", "delivery-pipelines", "list"],
        &["deploy", "targets", "list"],
        &["eventarc", "triggers", "list"],
        &["eventarc", "channels", "list"],
        &["redis", "instances", "list"],
        &["redis", "instances", "describe"],
        &["memcache", "instances", "list"],
        &["filestore", "instances", "list"],
        &["filestore", "instances", "describe"],
        &["app", "describe"],
        &["app", "services", "list"],
        &["app", "versions", "list"],
        &["ai", "models", "list"],
        &["ai", "endpoints", "list"],
        &["ai", "custom-jobs", "list"],
        &["asset", "search-all-resources"],
        &["org-policies", "list"],
        &["privateca", "pools", "list"],
        &["endpoints", "services", "list"],
        &["api-gateway", "apis", "list"],
    ];

    for pat in NATIVE_PATHS {
        if tokens.len() >= pat.len() && &tokens[..pat.len()] == *pat {
            // GA-only SDK meta commands do not exist under alpha/beta/preview
            if track != ReleaseTrack::Ga
                && matches!(pat[0], "version" | "info" | "components" | "topic")
            {
                return None;
            }
            // Preview track only exposes compute/config/help/init/survey
            if track == ReleaseTrack::Preview && !matches!(pat[0], "compute" | "config") {
                return None;
            }
            // Enforce exact upstream release-track membership for native commands via registry
            // (e.g. `emulators pubsub` is BETA/ALPHA only, `beta storage ls` is GA/ALPHA only,
            // `resource-manager liens list` is ALPHA only, `org-policies list` is GA only).
            let pat_key = pat.join(" ");
            if !matches!(
                pat_key.as_str(),
                "version"
                    | "info"
                    | "components list"
                    | "components install"
                    | "components install-links"
                    | "components remove"
                    | "components update"
                    | "components repositories list"
                    | "config list"
                    | "config get"
                    | "config get-value"
                    | "config set"
                    | "config unset"
                    | "config configurations list"
                    | "config configurations create"
                    | "config configurations activate"
                    | "config configurations describe"
                    | "config configurations delete"
                    | "config configurations rename"
                    | "auth list"
                    | "auth print-access-token"
                    | "auth print-identity-token"
            ) {
                let reg = get_registry();
                // Command path must exist in SDK 594.0.0 registry and support this release track.
                let entry = reg.get_command(&pat_key)?;
                if !entry.release_tracks.contains(&track) {
                    return None;
                }
            }
            let dot = match track {
                ReleaseTrack::Ga => format!("gcloud.{}", pat.join(".")),
                ReleaseTrack::Beta => format!("gcloud.beta.{}", pat.join(".")),
                ReleaseTrack::Alpha => format!("gcloud.alpha.{}", pat.join(".")),
                ReleaseTrack::Preview => format!("gcloud.preview.{}", pat.join(".")),
            };
            return Some((pat.len(), dot));
        }
    }
    None
}

fn track_to_bit(track: ReleaseTrack) -> u8 {
    match track {
        ReleaseTrack::Ga => native_cli_meta::TK_GA,
        ReleaseTrack::Beta => native_cli_meta::TK_BETA,
        ReleaseTrack::Alpha => native_cli_meta::TK_ALPHA,
        ReleaseTrack::Preview => native_cli_meta::TK_PREVIEW,
    }
}

fn validate_native_flags(
    dot_path: &str,
    track: ReleaseTrack,
    cmd: &[&str],
    args: &ParsedCmdArgs,
    parse_meta: &ParseMeta,
) -> gcloud_core::Result<()> {
    if args.flags.is_empty() {
        return Ok(());
    }
    let track_bit = track_to_bit(track);
    let meta = native_cli_meta::lookup_native_meta(cmd);

    let mut unknown = Vec::new();
    for (flag, vals) in &args.flags {
        let raw_tok = parse_meta
            .raw_flag_tokens
            .get(flag)
            .cloned()
            .unwrap_or_else(|| format!("--{flag}"));
        let Some(m) = meta else {
            unknown.push(raw_tok);
            continue;
        };
        if let Some(fspec) = m.find_flag(flag, track_bit) {
            if !fspec.is_bool && !fspec.choices.is_empty() {
                for raw in vals {
                    let norm = raw.to_ascii_lowercase().replace('_', "-");
                    let ok = fspec.choices.iter().any(|c| {
                        c.eq_ignore_ascii_case(raw)
                            || c.to_ascii_lowercase().replace('_', "-") == norm
                    });
                    if !ok {
                        return Err(GcloudError::InvalidArgument {
                            command: dot_path.to_string(),
                            flag: format!("--{flag}"),
                            message: format!(
                                "Invalid choice: '{raw}'. Valid choices are [{}].",
                                fspec.choices.join(", ")
                            ),
                        });
                    }
                }
            } else if !fspec.is_bool && matches!(fspec.name, "use-docker" | "discard-local-ssd") {
                for raw in vals {
                    let ok = matches!(
                        raw.to_ascii_lowercase().as_str(),
                        "true" | "yes" | "false" | "no"
                    );
                    if !ok {
                        return Err(GcloudError::InvalidArgument {
                            command: dot_path.to_string(),
                            flag: format!("--{flag}"),
                            message: format!(
                                "Invalid choice: '{raw}'. Valid choices are [true, yes, false, no]."
                            ),
                        });
                    }
                }
            }
        } else if (1..cmd.len()).any(|k| is_group_level_flag(&cmd[..k].join(" "), flag)) {
            // Ancestor group-level flags (e.g. `run services --platform`, `components --sdk-root-override`)
            // are inherited by every subcommand both before and after the leaf command.
        } else if m.find_flag_any_track(flag).is_some() {
            return Err(GcloudError::UnrecognizedArguments {
                command: dot_path.to_string(),
                args: format!(
                    "--{flag} (flag is available in one or more alternate release tracks)"
                ),
            });
        } else {
            unknown.push(raw_tok);
        }
    }
    if !unknown.is_empty() {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(m) = meta {
            for f in m.flags {
                if (f.tracks & track_bit) != 0 {
                    candidates.push(f.name.to_string());
                    if f.is_bool {
                        candidates.push(format!("no-{}", f.name));
                    }
                }
            }
            for (bit, lf_name) in [
                (native_cli_meta::LF_LIMIT, "limit"),
                (native_cli_meta::LF_PAGE_SIZE, "page-size"),
                (native_cli_meta::LF_FILTER, "filter"),
                (native_cli_meta::LF_SORT_BY, "sort-by"),
                (native_cli_meta::LF_URI, "uri"),
            ] {
                if (m.list_flags & bit) != 0 {
                    candidates.push(lf_name.to_string());
                }
            }
        }
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: format_unrecognized_flags_with_suggestions(&unknown, &candidates),
        });
    }
    Ok(())
}

fn build_flag_symbols(global_flags: &GlobalFlags, args: &ParsedCmdArgs) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (k, vals) in &args.flags {
        let key_us = k.replace('-', "_");
        let val = if vals.len() == 1 {
            match vals[0].as_str() {
                "true" => serde_json::Value::Bool(true),
                "false" => serde_json::Value::Bool(false),
                s => serde_json::Value::String(s.to_string()),
            }
        } else {
            serde_json::Value::Array(
                vals.iter()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect(),
            )
        };
        map.insert(key_us, val.clone());
        if k.contains('-') {
            map.insert(k.clone(), val);
        }
    }
    if let Some(ref p) = global_flags.project {
        map.insert("project".into(), serde_json::Value::String(p.clone()));
    }
    if let Some(ref a) = global_flags.account {
        map.insert("account".into(), serde_json::Value::String(a.clone()));
    }
    if global_flags.quiet {
        map.insert("quiet".into(), serde_json::Value::Bool(true));
    }
    if global_flags.uri {
        map.insert("uri".into(), serde_json::Value::Bool(true));
    }
    if let Some(ref f) = global_flags.format {
        map.insert("format".into(), serde_json::Value::String(f.clone()));
    }
    if let Some(ref f) = global_flags.filter {
        map.insert("filter".into(), serde_json::Value::String(f.clone()));
    }
    if let Some(lim) = global_flags.limit {
        map.insert("limit".into(), serde_json::Value::Number(lim.into()));
    }
    if let Some(ps) = global_flags.page_size {
        map.insert("page_size".into(), serde_json::Value::Number(ps.into()));
    }
    serde_json::Value::Object(map)
}

fn format_transform_error(dot_path: &str, is_fatal: bool, msg: String) -> GcloudError {
    if is_fatal {
        GcloudError::Message(format!("ERROR: gcloud crashed (InternalError): {msg}"))
    } else {
        GcloudError::CommandError {
            command: dot_path.to_string(),
            message: msg,
        }
    }
}

fn validate_native_arity(
    dot_path: &str,
    cmd: &[&str],
    args: &ParsedCmdArgs,
    saw_double_dash: bool,
) -> gcloud_core::Result<()> {
    let max_pos: Option<usize> = native_cli_meta::lookup_native_meta(cmd)
        .map(|m| m.max_positionals)
        .unwrap_or(None);
    if let Some(max) = max_pos {
        if args.positionals.len() > max {
            return Err(GcloudError::UnrecognizedArguments {
                command: dot_path.to_string(),
                args: args.positionals[max..].join(" "),
            });
        }
        if max == 0 && saw_double_dash {
            return Err(GcloudError::UnrecognizedArguments {
                command: dot_path.to_string(),
                args: "--".to_string(),
            });
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_declarative_flags(
    dot_path: &str,
    cmd_tokens: &[&str],
    track: ReleaseTrack,
    kind: gcloud_registry::CommandKind,
    spec: &gcloud_registry::DeclarativeCommandSpec,
    reg: &ShardedRegistryView<'_>,
    args: &ParsedCmdArgs,
    parse_meta: &ParseMeta,
) -> gcloud_core::Result<()> {
    if args.flags.is_empty() {
        return Ok(());
    }
    // Validate flags for DeclarativeYaml AND SynthesizedPython commands whose exact CLI flag
    // surface was backfilled from STATIC_COMPLETION_CLI_TREE (`spec.tree_flags_validated`).
    if kind != gcloud_registry::CommandKind::DeclarativeYaml && !spec.tree_flags_validated {
        return Ok(());
    }
    let mut allowed: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let res_spec = spec
        .track_resource_inlines
        .get(&track)
        .cloned()
        .or_else(|| {
            spec.track_resource_refs
                .get(&track)
                .and_then(|r| reg.get_resource_spec(r))
        })
        .or_else(|| spec.resource_inline.clone())
        .or_else(|| {
            spec.resource_ref
                .as_deref()
                .and_then(|r| reg.get_resource_spec(r))
        });
    if let Some(rs) = res_spec {
        let attr_len = rs.attributes.len();
        for (idx, a) in rs.attributes.iter().enumerate() {
            // When the primary resource is positional, its leaf attribute is passed positionally,
            // NOT as `--<leaf>` (unless also explicitly declared as a non-positional flag below).
            let is_leaf = rs
                .leaf_attribute
                .as_deref()
                .map(|l| l == a.attribute_name)
                .unwrap_or(idx + 1 == attr_len);
            if spec.resource_is_positional && is_leaf {
                continue;
            }
            allowed.insert(a.attribute_name.replace('_', "-"));
        }
    } else if !spec.tree_flags_validated {
        let eff_coll = spec
            .track_collections
            .get(&track)
            .map(|s| s.as_str())
            .unwrap_or(&spec.collection);
        if let Some(api_name) = eff_coll.split('.').next()
            && let Some(api) = reg.get_api(
                api_name,
                spec.track_api_versions
                    .get(&track)
                    .map(|s| s.as_str())
                    .or(spec.api_version.as_deref()),
            )
        {
            let full_mid = format!("{eff_coll}.{}", spec.method);
            if let Some(m) = api.methods.get(&full_mid) {
                for p in &m.path_params {
                    if !matches!(p.as_str(), "parent" | "name" | "resource") {
                        allowed.insert(p.replace('_', "-"));
                    }
                }
            }
        }
    }

    // Apply `resource.removed_flags` BEFORE adding ancestor `GROUP_LEVEL_FLAGS` and explicit
    // `spec.params` so group-level flags (e.g. `run services --region` where the YAML removes
    // the resource-level `--region` because the parent group already defines it) are preserved.
    for rf in &spec.removed_flags {
        allowed.remove(rf.as_str());
    }
    for ef in &spec.excluded_flags {
        allowed.remove(ef.as_str());
    }

    // Allow ancestor `GROUP_LEVEL_FLAGS` inherited from parent command groups (e.g. `run services --region`, `run revisions --platform`).
    for k in 1..cmd_tokens.len() {
        let prefix = cmd_tokens[..k].join(" ");
        if let Some((_, gflags)) = GROUP_LEVEL_FLAGS.iter().find(|(g, _)| *g == prefix) {
            for &gf in *gflags {
                allowed.insert(gf.to_string());
                if gf == "async" {
                    allowed.insert("no-async".to_string());
                }
            }
        }
    }

    if spec.command_type.as_deref() != Some("WAIT")
        && (spec.async_collection.is_some() || spec.track_async_collections.contains_key(&track))
    {
        allowed.insert("async".into());
        allowed.insert("no-async".into());
    }
    for p in &spec.params {
        if p.is_positional {
            continue;
        }
        if !p.release_tracks.is_empty() && !p.release_tracks.contains(&track) {
            continue;
        }
        let norm = p.arg_name.trim_start_matches('-').to_string();
        allowed.insert(norm.clone());
        if p.param_type == "bool" {
            allowed.insert(format!("no-{norm}"));
        }
    }

    let mut unknown = Vec::new();
    for flag in args.flags.keys() {
        if !allowed.contains(flag.as_str()) {
            let raw_tok = parse_meta
                .raw_flag_tokens
                .get(flag)
                .cloned()
                .unwrap_or_else(|| format!("--{flag}"));
            unknown.push(raw_tok);
        }
    }
    if !unknown.is_empty() {
        let mut candidates: Vec<String> = allowed.iter().cloned().collect();
        if (spec.is_list
            || matches!(
                spec.command_type.as_deref(),
                Some("LIST" | "GET_IAM_POLICY")
            ))
            && !spec.disable_paging_flags
        {
            for lf in ["limit", "page-size", "filter", "sort-by", "uri"] {
                if !spec.excluded_flags.iter().any(|e| e == lf) {
                    candidates.push(lf.to_string());
                }
            }
        }
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: format_unrecognized_flags_with_suggestions(&unknown, &candidates),
        });
    }
    Ok(())
}

fn expand_flags_files(raw: &[String]) -> gcloud_core::Result<Vec<String>> {
    expand_flags_files_depth(raw, 0)
}

fn expand_flags_files_depth(raw: &[String], depth: usize) -> gcloud_core::Result<Vec<String>> {
    if depth > 8 {
        return Err(GcloudError::CommandError {
            command: "gcloud".into(),
            message: "Maximum --flags-file nesting depth exceeded.".into(),
        });
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let tok = &raw[i];
        if tok == "--" {
            out.push(tok.clone());
            i += 1;
            continue;
        }
        let fpath = if let Some(p) = tok.strip_prefix("--flags-file=") {
            Some(p.to_string())
        } else if tok == "--flags-file" {
            if i + 1 >= raw.len() {
                return Err(GcloudError::InvalidArgument {
                    command: "gcloud".into(),
                    flag: "--flags-file".into(),
                    message: "expected one argument".into(),
                });
            }
            i += 1;
            Some(raw[i].clone())
        } else {
            None
        };
        if let Some(p) = fpath {
            let content = if p == "-" {
                use std::io::Read;
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf).map_err(|e| {
                    GcloudError::CommandError {
                        command: "gcloud".into(),
                        message: format!("Failed to read --flags-file from stdin: {e}"),
                    }
                })?;
                buf
            } else {
                std::fs::read_to_string(&p).map_err(|_| GcloudError::CommandError {
                    command: "gcloud".into(),
                    message: format!("--flags-file [{p}] not found."),
                })?
            };
            if content.trim().is_empty() {
                return Err(GcloudError::CommandError {
                    command: "gcloud".into(),
                    message: format!("--flags-file [{p}] is empty."),
                });
            }
            let doc: serde_yaml_ng::Value =
                serde_yaml_ng::from_str(&content).map_err(|e| GcloudError::CommandError {
                    command: "gcloud".into(),
                    message: format!("Failed to parse YAML: {e}"),
                })?;
            if doc.is_null() {
                return Err(GcloudError::CommandError {
                    command: "gcloud".into(),
                    message: format!("--flags-file [{p}] is empty."),
                });
            }
            fn format_yaml_scalar(v: &serde_yaml_ng::Value) -> Option<String> {
                v.as_str()
                    .map(|s| s.to_string())
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
                    .or_else(|| v.as_f64().map(|f| f.to_string()))
                    .or_else(|| v.as_bool().map(|b| b.to_string()))
            }
            fn join_with_safe_delim(items: &[String]) -> String {
                let starts_with_caret = items.first().is_some_and(|s| s.starts_with('^'));
                if !items.iter().any(|s| s.contains(',')) {
                    if starts_with_caret {
                        return format!("^,^{}", items.join(","));
                    }
                    return items.join(",");
                }
                for delim in [":", "|", ";", "@", "\x1f", "::", "||"] {
                    if !items.iter().any(|s| s.contains(delim)) {
                        return format!("^{delim}^{}", items.join(delim));
                    }
                }
                items.join(",")
            }
            fn yaml_to_json_value(v: &serde_yaml_ng::Value) -> serde_json::Value {
                match v {
                    serde_yaml_ng::Value::Null => serde_json::Value::Null,
                    serde_yaml_ng::Value::Bool(b) => serde_json::Value::Bool(*b),
                    serde_yaml_ng::Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            serde_json::Value::Number(i.into())
                        } else if let Some(u) = n.as_u64() {
                            serde_json::Value::Number(u.into())
                        } else if let Some(f) = n.as_f64() {
                            serde_json::Number::from_f64(f)
                                .map(serde_json::Value::Number)
                                .unwrap_or(serde_json::Value::Null)
                        } else {
                            serde_json::Value::Null
                        }
                    }
                    serde_yaml_ng::Value::String(s) => serde_json::Value::String(s.clone()),
                    serde_yaml_ng::Value::Sequence(seq) => {
                        serde_json::Value::Array(seq.iter().map(yaml_to_json_value).collect())
                    }
                    serde_yaml_ng::Value::Mapping(map) => {
                        let mut obj = serde_json::Map::new();
                        for (mk, mv) in map {
                            if let Some(ks) = format_yaml_scalar(mk) {
                                obj.insert(ks, yaml_to_json_value(mv));
                            }
                        }
                        serde_json::Value::Object(obj)
                    }
                    serde_yaml_ng::Value::Tagged(t) => yaml_to_json_value(&t.value),
                }
            }
            fn push_yaml_kv(
                out: &mut Vec<String>,
                ks: &str,
                v: &serde_yaml_ng::Value,
            ) -> gcloud_core::Result<()> {
                if v.is_null() || v.is_bool() {
                    // Upstream `calliope/cli.py:130-139` injects `arg` verbatim for both YAML null
                    // and YAML bool values (negation is written `--no-flag:` in flags-file).
                    out.push(ks.to_string());
                } else if let Some(vs) = v.as_str() {
                    out.push(format!("{ks}={vs}"));
                } else if let Some(n) = v.as_i64() {
                    out.push(format!("{ks}={n}"));
                } else if let Some(u) = v.as_u64() {
                    out.push(format!("{ks}={u}"));
                } else if let Some(f) = v.as_f64() {
                    out.push(format!("{ks}={f}"));
                } else if let Some(seq) = v.as_sequence() {
                    if ks == "--flags-file" {
                        for item in seq {
                            let Some(s) = item.as_str() else {
                                return Err(GcloudError::InvalidArgument {
                                    command: "gcloud".into(),
                                    flag: ks.to_string(),
                                    message: "Invalid non-string path in --flags-file list.".into(),
                                });
                            };
                            out.push(format!("--flags-file={s}"));
                        }
                        return Ok(());
                    }
                    if seq
                        .iter()
                        .any(|item| item.is_mapping() || item.is_sequence())
                    {
                        let json_str = serde_json::to_string(&yaml_to_json_value(v))
                            .unwrap_or_else(|_| "[]".to_string());
                        out.push(format!("{ks}={json_str}"));
                        return Ok(());
                    }
                    let mut joined = Vec::with_capacity(seq.len());
                    for item in seq {
                        if item.is_null() {
                            return Err(GcloudError::InvalidArgument {
                                command: "gcloud".into(),
                                flag: ks.to_string(),
                                message: "Invalid null value in --flags-file list.".into(),
                            });
                        }
                        let Some(s) = format_yaml_scalar(item) else {
                            return Err(GcloudError::InvalidArgument {
                                command: "gcloud".into(),
                                flag: ks.to_string(),
                                message: "Invalid item in --flags-file list.".into(),
                            });
                        };
                        joined.push(s);
                    }
                    if joined.is_empty() {
                        out.push(format!("{ks}="));
                    } else {
                        out.push(format!("{ks}={}", join_with_safe_delim(&joined)));
                    }
                } else if let Some(nested) = v.as_mapping() {
                    for (nk, _) in nested {
                        if nk.as_str().is_none() {
                            return Err(GcloudError::InvalidArgument {
                                command: "gcloud".into(),
                                flag: ks.to_string(),
                                message: "Invalid non-string key in --flags-file dictionary."
                                    .into(),
                            });
                        }
                    }
                    if nested
                        .iter()
                        .any(|(_, nv)| nv.is_mapping() || nv.is_sequence())
                    {
                        let json_str = serde_json::to_string(&yaml_to_json_value(v))
                            .unwrap_or_else(|_| "{}".to_string());
                        out.push(format!("{ks}={json_str}"));
                        return Ok(());
                    }
                    let mut pairs = Vec::with_capacity(nested.len());
                    for (nk, nv) in nested {
                        let nks = nk.as_str().unwrap();
                        if nv.is_null() {
                            return Err(GcloudError::InvalidArgument {
                                command: "gcloud".into(),
                                flag: ks.to_string(),
                                message: format!(
                                    "Invalid null value for key [{nks}] in --flags-file."
                                ),
                            });
                        }
                        let Some(nvs) = format_yaml_scalar(nv) else {
                            return Err(GcloudError::InvalidArgument {
                                command: "gcloud".into(),
                                flag: ks.to_string(),
                                message: format!("Invalid value for key [{nks}] in --flags-file."),
                            });
                        };
                        pairs.push(format!("{nks}={nvs}"));
                    }
                    if pairs.is_empty() {
                        out.push(format!("{ks}="));
                    } else {
                        out.push(format!("{ks}={}", join_with_safe_delim(&pairs)));
                    }
                }
                Ok(())
            }
            if let Some(map) = doc.as_mapping() {
                for (k, v) in map {
                    let Some(ks) = k.as_str() else {
                        return Err(GcloudError::InvalidArgument {
                            command: "gcloud".into(),
                            flag: "--flags-file".into(),
                            message: "Invalid non-string flag name in --flags-file.".into(),
                        });
                    };
                    push_yaml_kv(&mut out, ks, v)?;
                }
            } else if let Some(seq) = doc.as_sequence() {
                for entry in seq {
                    if let Some(map) = entry.as_mapping() {
                        for (k, v) in map {
                            let Some(ks) = k.as_str() else {
                                return Err(GcloudError::InvalidArgument {
                                    command: "gcloud".into(),
                                    flag: "--flags-file".into(),
                                    message: "Invalid non-string flag name in --flags-file.".into(),
                                });
                            };
                            push_yaml_kv(&mut out, ks, v)?;
                        }
                    } else {
                        return Err(GcloudError::CommandError {
                            command: "gcloud".into(),
                            message: "--flags-file file must contain a dictionary or list of dictionaries of flags.".into(),
                        });
                    }
                }
            } else if !doc.is_null() {
                return Err(GcloudError::CommandError {
                    command: "gcloud".into(),
                    message: format!(
                        "Flags file [{p}] must contain a YAML mapping or sequence of flags."
                    ),
                });
            }
            // Recursively expand any nested `--flags-file` entries inside YAML
            if out
                .iter()
                .any(|t| t == "--flags-file" || t.starts_with("--flags-file="))
            {
                let nested = expand_flags_files_depth(&out, depth + 1)?;
                out = nested;
            }
        } else {
            out.push(tok.clone());
        }
        i += 1;
    }
    Ok(out)
}

fn split_gcloud_list(raw: &str) -> Vec<String> {
    if let Some(rest) = raw.strip_prefix('^')
        && let Some(end) = rest.find('^')
        && end > 0
    {
        let delim = &rest[..end];
        let body = &rest[end + 1..];
        return body
            .split(delim)
            .filter(|p| !p.is_empty())
            .map(|p| p.to_string())
            .collect();
    }
    raw.split(',')
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .collect()
}

/// Map upstream single-character short flags across non-storage commands and groups
/// (extracted from SDK 594.0.0 `surface/` and `command_lib/`). Returns `(long_name, is_bool)`.
fn lookup_non_storage_short_flag(
    cmd: &[String],
    track: ReleaseTrack,
    ch: char,
) -> Option<(&'static str, bool)> {
    let top = cmd.first().map(|s| s.as_str())?;
    let second = cmd.get(1).map(|s| s.as_str());
    let third = cmd.get(2).map(|s| s.as_str());
    let accepts_flag = |flag_name: &str| -> bool {
        lookup_native_flag_is_bool(cmd, track, flag_name).is_some()
            || lookup_declarative_flag_is_bool(cmd, track, flag_name).is_some()
            || (1..=cmd.len()).any(|k| is_group_level_flag(&cmd[..k].join(" "), flag_name))
    };
    match (top, ch) {
        ("compute", 'r')
            if lookup_declarative_flag_is_bool(cmd, track, "regexp") == Some(false) =>
        {
            Some(("regexp", false))
        }
        ("dns", 'z') if accepts_flag("zone") => Some(("zone", false)),
        ("container", 'z') if accepts_flag("zone") => Some(("zone", false)),
        ("container", 'm') if accepts_flag("machine-type") => Some(("machine-type", false)),
        ("container", 'u') if accepts_flag("username") => Some(("username", false)),
        ("sql", 'i') if accepts_flag("instance") => Some(("instance", false)),
        ("sql", 'd') if second == Some("connect") || accepts_flag("database") => {
            Some(("database", false))
        }
        ("sql", 'u') if second == Some("connect") || accepts_flag("user") => Some(("user", false)),
        ("sql", 'p') if second == Some("instances") && third == Some("patch") => {
            Some(("pricing-plan", false))
        }
        ("sql", 't') if second == Some("export") || third == Some("export") => {
            Some(("table", false))
        }
        ("sql", 't') if accepts_flag("tier") => Some(("tier", false)),
        ("app", 's') if second == Some("logs") || accepts_flag("service") => {
            Some(("service", false))
        }
        ("app", 'v')
            if second == Some("deploy")
                || second == Some("browse")
                || second == Some("logs")
                || second == Some("open-console")
                || second == Some("instances")
                || (second == Some("services") && third == Some("browse"))
                || accepts_flag("version") =>
        {
            Some(("version", false))
        }
        ("app", 'l') if second == Some("open-console") => Some(("logs", true)),
        ("dataproc", 'z') if accepts_flag("zone") => Some(("zone", false)),
        ("dataproc", 'e') if second == Some("jobs") && third == Some("submit") => {
            Some(("execute", false))
        }
        ("dataproc", 'f') if second == Some("jobs") && third == Some("submit") => {
            Some(("file", false))
        }
        ("builds", 't') if second == Some("submit") || accepts_flag("tag") => Some(("tag", false)),
        ("alloydb", 'd') if second == Some("connect") || accepts_flag("database") => {
            Some(("database", false))
        }
        ("alloydb", 'u') if second == Some("connect") || accepts_flag("user") => {
            Some(("user", false))
        }
        ("docker", 'a') => Some(("authorize-only", true)),
        ("docker", 's') => Some(("server", false)),
        ("endpoints", 'f') if second == Some("services") && third == Some("deploy") => {
            Some(("force", true))
        }
        ("run", 'd') if accepts_flag("debug") => Some(("debug", true)),
        (_, 'v') if lookup_declarative_flag_is_bool(cmd, track, "version") == Some(false) => {
            Some(("version", false))
        }
        _ => None,
    }
}

/// Pre-scan non-flag tokens so declarative boolean flags appearing before command tokens
/// (including via `--flags-file`) can still look up their schema arity without swallowing the group token.
fn prescan_cmd_tokens(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut track = ReleaseTrack::Ga;
    let mut saw_track = false;
    while i < args.len() {
        let tok = &args[i];
        if tok == "--" {
            break;
        }
        if let Some(rest) = tok.strip_prefix("--") {
            if !rest.contains('=') {
                let native_bool = lookup_native_flag_is_bool(&out, track, rest);
                let takes_val = match native_bool {
                    Some(is_b) => !is_b,
                    None => {
                        matches!(
                            rest,
                            "project"
                                | "account"
                                | "access-token-file"
                                | "billing-project"
                                | "configuration"
                                | "impersonate-service-account"
                                | "format"
                                | "filter"
                                | "flatten"
                                | "sort-by"
                                | "limit"
                                | "page-size"
                                | "verbosity"
                                | "trace-token"
                                | "flags-file"
                                | "universe-domain"
                                | "http-timeout"
                                | "credential-file-override"
                                | "authority-selector"
                                | "authorization-token-file"
                        ) || (!out.is_empty()
                            && (is_known_value_flag(rest) || is_group_level_value_flag(&out, rest)))
                    }
                };
                if takes_val {
                    i += 2;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        if tok.starts_with('-') && tok.len() >= 2 {
            let short_non_storage_takes_val = !tok.contains('=')
                && tok.len() == 2
                && lookup_non_storage_short_flag(&out, track, tok.as_bytes()[1] as char)
                    .is_some_and(|(_, is_bool)| !is_bool);
            let takes_short_val = short_non_storage_takes_val
                || (!tok.contains('=')
                    && ((tok == "-r"
                        && out.len() >= 2
                        && out[0] == "compute"
                        && out.last().map(|s| s.as_str()) == Some("list"))
                        || (tok == "-r"
                            && out.len() >= 2
                            && out[0] == "storage"
                            && out[1] == "cat")
                        || (matches!(tok.as_str(), "-l" | "-c" | "-s" | "-k")
                            && out.len() >= 3
                            && out[0] == "storage"
                            && out[1] == "buckets"
                            && out[2] == "create")
                        || (matches!(tok.as_str(), "-e" | "-X")
                            && out.len() >= 2
                            && out[0] == "storage"
                            && out[1] == "du")
                        || (tok == "-x"
                            && out.len() >= 2
                            && out[0] == "storage"
                            && out[1] == "rsync")
                        || (tok == "-s"
                            && out.len() >= 3
                            && out[0] == "storage"
                            && out[1] == "objects"
                            && out[2] == "update")
                        || (matches!(tok.as_str(), "-s" | "-a" | "-z" | "-j" | "-L")
                            && out.len() >= 2
                            && out[0] == "storage"
                            && matches!(out[1].as_str(), "cp" | "mv"))
                        || (tok == "-u"
                            && out.len() >= 3
                            && out[0] == "storage"
                            && out[1] == "hmac"
                            && out[2] == "list")
                        || (tok == "-e"
                            && out.len() >= 3
                            && out[0] == "storage"
                            && out[1] == "hmac"
                            && out[2] == "update")
                        || (matches!(tok.as_str(), "-d" | "-m" | "-p" | "-r")
                            && out.len() >= 2
                            && out[0] == "storage"
                            && out[1] == "sign-url")
                        || (matches!(tok.as_str(), "-m" | "-e" | "-p" | "-f" | "-t")
                            && out.len() >= 4
                            && out[0] == "storage"
                            && out[1] == "buckets"
                            && out[2] == "notifications"
                            && out[3] == "create")
                        || (tok == "-e"
                            && out.len() >= 3
                            && out[0] == "storage"
                            && matches!(
                                out[1].as_str(),
                                "buckets" | "objects" | "managed-folders"
                            )
                            && out[2] == "set-iam-policy")));
            if takes_short_val {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if !saw_track && out.is_empty() {
            match tok.as_str() {
                "alpha" => {
                    track = ReleaseTrack::Alpha;
                    saw_track = true;
                    i += 1;
                    continue;
                }
                "beta" => {
                    track = ReleaseTrack::Beta;
                    saw_track = true;
                    i += 1;
                    continue;
                }
                "preview" => {
                    track = ReleaseTrack::Preview;
                    saw_track = true;
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        out.push(tok.clone());
        i += 1;
    }
    out
}

fn parse_argv(
    args: &[String],
) -> gcloud_core::Result<(
    GlobalFlags,
    ReleaseTrack,
    Vec<String>,
    ParsedCmdArgs,
    ParseMeta,
)> {
    let prescanned = prescan_cmd_tokens(args);
    let mut global = GlobalFlags::default();
    let mut meta = ParseMeta::default();
    let mut cmd_tokens: Vec<String> = Vec::new();
    let mut cmd_args = ParsedCmdArgs::default();
    let mut track = ReleaseTrack::Ga;
    let mut after_double_dash = false;
    let mut i = 0;

    while i < args.len() {
        let tok = &args[i];
        if after_double_dash {
            cmd_args.positionals.push(tok.clone());
            i += 1;
            continue;
        }
        if tok == "--" {
            after_double_dash = true;
            meta.saw_double_dash = true;
            i += 1;
            continue;
        }

        if tok == "-h" {
            global.short_help = true;
            if meta.first_exit_action.is_none() {
                meta.first_exit_action = Some(ImmediateExitAction::ShortHelp);
                meta.exit_track = Some(track);
                meta.exit_cmd_tokens = Some(cmd_tokens.clone());
                meta.projects_before_exit = meta.raw_projects.clone();
                meta.verbosities_before_exit = meta.raw_verbosities.clone();
                meta.user_output_before_exit = global.user_output_enabled;
            }
            break;
        }
        if let Some(val) = tok.strip_prefix("-h=") {
            return Err(GcloudError::InvalidArgument {
                command: current_cmd_dot_path(track, &cmd_tokens),
                flag: "-h".to_string(),
                message: format!("ignored explicit argument '{val}'"),
            });
        }
        if tok == "--help" {
            global.help = true;
            if meta.first_exit_action.is_none() {
                meta.first_exit_action = Some(ImmediateExitAction::FullHelp);
                meta.exit_track = Some(track);
                meta.exit_cmd_tokens = Some(cmd_tokens.clone());
                meta.projects_before_exit = meta.raw_projects.clone();
                meta.verbosities_before_exit = meta.raw_verbosities.clone();
                meta.user_output_before_exit = global.user_output_enabled;
            }
            break;
        }
        if let Some(val) = tok.strip_prefix("-q=") {
            return Err(GcloudError::InvalidArgument {
                command: current_cmd_dot_path(track, &cmd_tokens),
                flag: "--quiet/-q".to_string(),
                message: format!("ignored explicit argument '{val}'"),
            });
        }
        if cmd_tokens.is_empty()
            && track == ReleaseTrack::Ga
            && let Some(val) = tok.strip_prefix("-v=")
        {
            return Err(GcloudError::InvalidArgument {
                command: "gcloud".to_string(),
                flag: "-v/--version".to_string(),
                message: format!("ignored explicit argument '{val}'"),
            });
        }
        let is_storage_cp_mv_toks = cmd_tokens.len() >= 2
            && cmd_tokens[0] == "storage"
            && matches!(cmd_tokens[1].as_str(), "cp" | "mv");
        let short_v_is_cmd_flag = tok == "-v"
            && !cmd_tokens.is_empty()
            && lookup_non_storage_short_flag(&cmd_tokens, track, 'v')
                .or_else(|| lookup_non_storage_short_flag(&prescanned, track, 'v'))
                .is_some();
        if (tok == "-v" && !is_storage_cp_mv_toks && !short_v_is_cmd_flag) || tok == "--version" {
            let version_is_value_param = !cmd_tokens.is_empty()
                && lookup_declarative_flag_is_bool(&cmd_tokens, track, "version")
                    .or_else(|| lookup_declarative_flag_is_bool(&prescanned, track, "version"))
                    == Some(false);
            if !version_is_value_param {
                global.version = true;
                if meta.version_flag_raw.is_none() {
                    meta.version_flag_raw = Some(tok.clone());
                }
                if cmd_tokens.is_empty() && track == ReleaseTrack::Ga {
                    meta.version_before_cmd = true;
                    if meta.first_exit_action.is_none() {
                        meta.first_exit_action = Some(ImmediateExitAction::Version);
                        meta.exit_track = Some(track);
                        meta.exit_cmd_tokens = Some(cmd_tokens.clone());
                        meta.projects_before_exit = meta.raw_projects.clone();
                        meta.verbosities_before_exit = meta.raw_verbosities.clone();
                        meta.user_output_before_exit = global.user_output_enabled;
                    }
                    break;
                }
                i += 1;
                continue;
            }
        }
        if tok == "-q" || tok == "--quiet" {
            global.quiet = true;
            i += 1;
            continue;
        }
        if tok == "--uri" {
            let uri_is_value_param = if !cmd_tokens.is_empty() {
                lookup_declarative_flag_is_bool(&cmd_tokens, track, "uri")
                    .or_else(|| lookup_declarative_flag_is_bool(&prescanned, track, "uri"))
            } else {
                lookup_declarative_flag_is_bool(&prescanned, track, "uri")
            } == Some(false);
            if !uri_is_value_param {
                global.uri = true;
                meta.uri_flag_seen = Some("--uri");
                meta.cmd_flag_positions
                    .push((cmd_tokens.len(), "uri".to_string()));
                i += 1;
                continue;
            }
        }
        if tok == "--no-uri" {
            global.uri = false;
            meta.uri_flag_seen = Some("--no-uri");
            meta.cmd_flag_positions
                .push((cmd_tokens.len(), "no-uri".to_string()));
            i += 1;
            continue;
        }
        if tok == "--log-http" {
            global.log_http = Some(true);
            i += 1;
            continue;
        }
        if tok == "--no-log-http" {
            global.log_http = Some(false);
            i += 1;
            continue;
        }
        if tok == "--user-output-enabled" {
            global.user_output_enabled = Some(true);
            i += 1;
            continue;
        }
        if tok == "--no-user-output-enabled" {
            global.user_output_enabled = Some(false);
            i += 1;
            continue;
        }

        if let Some(rest) = tok.strip_prefix("--") {
            let (name, inline_val) = match rest.split_once('=') {
                Some((k, v)) => (k, Some(v.to_string())),
                None => (rest, None),
            };

            // Global value flags — attribute parser errors to the parser level reached so far
            // (`current_cmd_dot_path`), matching Calliope per-level argparse.
            let err_cmd_dot = || current_cmd_dot_path(track, &cmd_tokens);
            let list_flag_supported = |flag_name: &str| -> bool {
                let eff = if cmd_tokens.is_empty() {
                    &prescanned
                } else {
                    &cmd_tokens
                };
                if eff.is_empty() {
                    return true;
                }
                let ga_dot = format!("gcloud.{}", eff.join("."));
                if let Some(nm) = native_cli_meta::lookup_native_meta_by_dot(&ga_dot) {
                    let bit = match flag_name {
                        "limit" => native_cli_meta::LF_LIMIT,
                        "page-size" => native_cli_meta::LF_PAGE_SIZE,
                        "filter" => native_cli_meta::LF_FILTER,
                        "sort-by" => native_cli_meta::LF_SORT_BY,
                        _ => 0,
                    };
                    return (nm.list_flags & bit) != 0;
                }
                let reg = get_registry();
                if let Some(c) = reg.get_command(&eff.join(" "))
                    && let Some(ref s) = c.declarative
                {
                    if s.params
                        .iter()
                        .any(|p| p.arg_name == flag_name && !p.is_positional)
                    {
                        return true;
                    }
                    if s.disable_paging_flags || s.excluded_flags.iter().any(|e| e == flag_name) {
                        return false;
                    }
                    return s.is_list
                        || matches!(s.command_type.as_deref(), Some("LIST" | "GET_IAM_POLICY"));
                }
                true
            };
            match name {
                "project" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    meta.raw_projects.push(v.clone());
                    global.project = Some(v);
                    i += 1;
                    continue;
                }
                "account" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.account = Some(v);
                    i += 1;
                    continue;
                }
                "access-token-file" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.access_token_file = Some(v);
                    i += 1;
                    continue;
                }
                "billing-project" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.billing_project = Some(v);
                    i += 1;
                    continue;
                }
                "configuration" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.configuration = Some(v);
                    i += 1;
                    continue;
                }
                "impersonate-service-account" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.impersonate_service_account = Some(v);
                    i += 1;
                    continue;
                }
                "format" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.format = Some(v);
                    i += 1;
                    continue;
                }
                "filter" if inline_val.is_some() || list_flag_supported("filter") => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), "filter".to_string()));
                    global.filter = Some(v);
                    i += 1;
                    continue;
                }
                "flatten" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    for part in split_gcloud_list(&v) {
                        global.flatten.push(part);
                    }
                    i += 1;
                    continue;
                }
                "sort-by" if inline_val.is_some() || list_flag_supported("sort-by") => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), "sort-by".to_string()));
                    meta.raw_sort_by = Some(v.clone());
                    global.sort_by = split_gcloud_list(&v);
                    i += 1;
                    continue;
                }
                "limit" if inline_val.is_some() || list_flag_supported("limit") => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), "limit".to_string()));
                    meta.raw_limits.push(v.clone());
                    global.limit =
                        gcloud_core::parse_py_int(&v).and_then(|n| usize::try_from(n).ok());
                    i += 1;
                    continue;
                }
                "page-size" if inline_val.is_some() || list_flag_supported("page-size") => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), "page-size".to_string()));
                    meta.raw_page_sizes.push(v.clone());
                    global.page_size =
                        gcloud_core::parse_py_int(&v).and_then(|n| usize::try_from(n).ok());
                    i += 1;
                    continue;
                }
                "verbosity" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    meta.raw_verbosities.push((cmd_tokens.len(), v.clone()));
                    global.verbosity = Some(v);
                    i += 1;
                    continue;
                }
                "trace-token" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.trace_token = Some(v);
                    i += 1;
                    continue;
                }
                "universe-domain" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.universe_domain = Some(v);
                    i += 1;
                    continue;
                }
                "http-timeout" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.http_timeout = Some(v);
                    i += 1;
                    continue;
                }
                "credential-file-override" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.credential_file_override = Some(v);
                    i += 1;
                    continue;
                }
                "authority-selector" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.authority_selector = Some(v);
                    i += 1;
                    continue;
                }
                "authorization-token-file" => {
                    let v = take_flag_val(&err_cmd_dot(), name, inline_val, args, &mut i)?;
                    global.authorization_token_file = Some(v);
                    i += 1;
                    continue;
                }
                "quiet"
                | "log-http"
                | "no-log-http"
                | "user-output-enabled"
                | "no-user-output-enabled"
                | "no-uri"
                | "help" => {
                    if let Some(v) = inline_val {
                        let canonical_flag = if name == "quiet" {
                            "--quiet/-q".to_string()
                        } else {
                            format!("--{name}")
                        };
                        return Err(GcloudError::InvalidArgument {
                            command: err_cmd_dot(),
                            flag: canonical_flag,
                            message: format!("ignored explicit argument '{v}'"),
                        });
                    }
                    i += 1;
                    continue;
                }
                "version"
                    if inline_val.is_some()
                        && cmd_tokens.is_empty()
                        && track == ReleaseTrack::Ga =>
                {
                    let v = inline_val.unwrap();
                    return Err(GcloudError::InvalidArgument {
                        command: err_cmd_dot(),
                        flag: "-v/--version".into(),
                        message: format!("ignored explicit argument '{v}'"),
                    });
                }
                "uri"
                    if inline_val.is_some() && {
                        let eff_ref = if cmd_tokens.is_empty() {
                            &prescanned
                        } else {
                            &cmd_tokens
                        };
                        if eff_ref.is_empty()
                            || lookup_declarative_flag_is_bool(eff_ref, track, "uri") == Some(false)
                        {
                            false
                        } else {
                            let ga_dot = format!("gcloud.{}", eff_ref.join("."));
                            if let Some(nm) = native_cli_meta::lookup_native_meta_by_dot(&ga_dot) {
                                (nm.list_flags & native_cli_meta::LF_URI) != 0
                            } else {
                                let reg = get_registry();
                                reg.get_command(&eff_ref.join(" "))
                                    .and_then(|c| c.declarative)
                                    .is_some_and(|s| {
                                        !s.disable_paging_flags
                                            && s.is_list
                                            && s.response_id_field.is_some()
                                    })
                            }
                        }
                    } =>
                {
                    let v = inline_val.unwrap();
                    return Err(GcloudError::InvalidArgument {
                        command: err_cmd_dot(),
                        flag: "--uri".into(),
                        message: format!("ignored explicit argument '{v}'"),
                    });
                }
                _ => {
                    // Command-specific flag: check boolean arity before accepting `=value`
                    // so known boolean flags on this command reject `--flag=val` with exit 2.
                    // For unregistered `--flag=val` tokens (e.g. `--no-bogus=123`, `--all=123`
                    // on commands that don't declare `--all`), do NOT guess boolean arity — let
                    // command flag validation report `unrecognized arguments` matching upstream argparse.
                    let eff_cmd_ref = if !cmd_tokens.is_empty() {
                        &cmd_tokens
                    } else {
                        &prescanned
                    };
                    let native_is_bool = lookup_native_flag_is_bool(eff_cmd_ref, track, name);
                    let decl_is_bool = if !cmd_tokens.is_empty() {
                        lookup_declarative_flag_is_bool(&cmd_tokens, track, name)
                            .or_else(|| lookup_declarative_flag_is_bool(&prescanned, track, name))
                    } else {
                        lookup_declarative_flag_is_bool(&prescanned, track, name)
                    };
                    let known_cmd_bool = native_is_bool.or(decl_is_bool);
                    let has_validated_schema = !eff_cmd_ref.is_empty() && {
                        let ga_dot = format!("gcloud.{}", eff_cmd_ref.join("."));
                        native_cli_meta::lookup_native_meta_by_dot(&ga_dot).is_some()
                            || get_registry()
                                .get_command(&eff_cmd_ref.join(" "))
                                .is_some_and(|c| {
                                    c.kind == gcloud_registry::CommandKind::DeclarativeYaml
                                        || c.declarative
                                            .as_ref()
                                            .is_some_and(|d| d.tree_flags_validated)
                                })
                    };
                    let next_is_structural = i + 1 < args.len() && {
                        let nxt = &args[i + 1];
                        if cmd_tokens.is_empty()
                            || matches!(
                                nxt.as_str(),
                                "alpha" | "beta" | "preview" | "help" | "topic"
                            )
                        {
                            true
                        } else {
                            let reg = get_registry();
                            let prefix = cmd_tokens.join(" ");
                            reg.get_group(&prefix).is_some_and(|g| {
                                g.subgroups.iter().any(|s| s == nxt)
                                    || g.subcommands.iter().any(|s| s == nxt)
                            })
                        }
                    };
                    let is_bool = match known_cmd_bool {
                        Some(b) => b,
                        None => is_known_bool_flag(name),
                    };
                    let val = if let Some(v) = inline_val {
                        if known_cmd_bool == Some(true) {
                            return Err(GcloudError::InvalidArgument {
                                command: err_cmd_dot(),
                                flag: format!("--{name}"),
                                message: format!("ignored explicit argument '{v}'"),
                            });
                        }
                        v
                    } else if is_bool {
                        "true".to_string()
                    } else if known_cmd_bool == Some(false)
                        || is_group_level_value_flag(&cmd_tokens, name)
                        || (!cmd_tokens.is_empty()
                            && !has_validated_schema
                            && !next_is_structural
                            && is_known_value_flag(name))
                    {
                        if i + 1 < args.len() && is_flag_value_token(&args[i + 1]) {
                            i += 1;
                            args[i].clone()
                        } else {
                            return Err(GcloudError::InvalidArgument {
                                command: err_cmd_dot(),
                                flag: format!("--{name}"),
                                message: "expected one argument".into(),
                            });
                        }
                    } else {
                        if !next_is_structural
                            && !has_validated_schema
                            && i + 1 < args.len()
                            && is_flag_value_token(&args[i + 1])
                        {
                            i += 1;
                            args[i].clone()
                        } else {
                            "true".to_string()
                        }
                    };
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), name.to_string()));
                    meta.raw_flag_tokens
                        .entry(name.to_string())
                        .or_insert_with(|| tok.clone());
                    cmd_args.push_flag(name.to_string(), val);
                    i += 1;
                    continue;
                }
            }
        }

        // Handle documented single-char command-level short flags (upstream calliope rejects
        // combined short-flag clusters like `-la`, `-rL`, `-ra`, `-rc` with exit 2).
        // Match Python `argparse._negative_number_matcher` (`^-\d+$|^-\d*\.\d+$`):
        // negative numeric literals like `-5` or `-1.5` are positional arguments, not short flags.
        let is_neg_number = is_argparse_negative_number(tok);
        if tok.starts_with('-') && tok.len() >= 2 && !tok.starts_with("--") && !is_neg_number {
            // Subcommand short flags are only valid AFTER the command tokens have been parsed
            // (never before the subcommand path, matching upstream Calliope argparse).
            let effective_tokens = &cmd_tokens;
            let is_storage_ls = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "ls";
            let is_storage_rm = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "rm";
            let is_storage_cat = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "cat";
            let is_storage_buckets_create = effective_tokens.len() >= 3
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "buckets"
                && effective_tokens[2] == "create";
            let is_storage_du = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "du";
            let is_storage_rsync = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "rsync";
            let is_storage_objects_update = effective_tokens.len() >= 3
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "objects"
                && effective_tokens[2] == "update";
            let is_storage_cp = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "cp";
            let is_storage_mv = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "mv";
            let is_storage_cp_mv = is_storage_cp || is_storage_mv;
            let is_storage_hmac_list = effective_tokens.len() >= 3
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "hmac"
                && effective_tokens[2] == "list";
            let is_storage_hmac_update = effective_tokens.len() >= 3
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "hmac"
                && effective_tokens[2] == "update";
            let is_storage_sign_url = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "sign-url";
            let is_storage_restore = effective_tokens.len() >= 2
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "restore";
            let is_storage_notif_create = effective_tokens.len() >= 4
                && effective_tokens[0] == "storage"
                && effective_tokens[1] == "buckets"
                && effective_tokens[2] == "notifications"
                && effective_tokens[3] == "create";
            let is_storage_set_iam_policy = effective_tokens.len() >= 3
                && effective_tokens[0] == "storage"
                && matches!(
                    effective_tokens[1].as_str(),
                    "buckets" | "objects" | "managed-folders"
                )
                && effective_tokens[2] == "set-iam-policy";
            let is_storage_objects_set_iam_policy =
                is_storage_set_iam_policy && effective_tokens[1] == "objects";
            let is_app_versions_list = effective_tokens.len() >= 3
                && effective_tokens[0] == "app"
                && effective_tokens[1] == "versions"
                && effective_tokens[2] == "list";
            // Non-storage command/group short flags (`-z`, `-i`, `-d`, `-t`, `-u`, `-p`, `-m`, `-s`, `-v`, `-l`, `-e`, `-f`, `-a`, `-r`)
            let (short_head, short_eq_val) = match tok.split_once('=') {
                Some((h, v)) => (h, Some(v)),
                None => (tok.as_str(), None),
            };
            if short_head.len() == 2
                && let Some((long_name, is_bool)) = lookup_non_storage_short_flag(
                    effective_tokens,
                    track,
                    short_head.as_bytes()[1] as char,
                )
            {
                let err_cmd = resolve_command_dot_path(track, &cmd_tokens, &prescanned);
                if is_bool {
                    if let Some(v) = short_eq_val {
                        return Err(GcloudError::InvalidArgument {
                            command: err_cmd,
                            flag: short_head.to_string(),
                            message: format!("ignored explicit argument '{v}'"),
                        });
                    }
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), long_name.to_string()));
                    cmd_args.push_flag(long_name.to_string(), "true".to_string());
                } else {
                    let v = match short_eq_val {
                        Some(v) => v.to_string(),
                        None => take_flag_val(&err_cmd, long_name, None, args, &mut i)?,
                    };
                    meta.cmd_flag_positions
                        .push((cmd_tokens.len(), long_name.to_string()));
                    cmd_args.push_flag(long_name.to_string(), v);
                }
                i += 1;
                continue;
            }
            // Value-taking single-char short flags (`-x VAL` or `-x=VAL`)
            let is_compute_list_with_regexp = effective_tokens.len() >= 2
                && effective_tokens[0] == "compute"
                && lookup_declarative_flag_is_bool(effective_tokens, track, "regexp")
                    == Some(false);
            let short_val_flag: Option<(&'static str, Option<&str>)> =
                if is_compute_list_with_regexp && (tok == "-r" || tok.starts_with("-r=")) {
                    if tok == "-r" {
                        Some(("regexp", None))
                    } else {
                        tok.strip_prefix("-r=").map(|v| ("regexp", Some(v)))
                    }
                } else if is_storage_cat {
                    if tok == "-r" {
                        Some(("range", None))
                    } else {
                        tok.strip_prefix("-r=").map(|v| ("range", Some(v)))
                    }
                } else if is_storage_buckets_create {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-l" => Some(("location", eq_val)),
                        "-c" | "-s" => Some(("default-storage-class", eq_val)),
                        "-k" => Some(("default-encryption-key", eq_val)),
                        _ => None,
                    }
                } else if is_storage_du {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-e" => Some(("exclude-name-pattern", eq_val)),
                        "-X" => Some(("exclude-name-pattern-file", eq_val)),
                        _ => None,
                    }
                } else if is_app_versions_list {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-s" => Some(("service", eq_val)),
                        _ => None,
                    }
                } else if is_storage_rsync {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-x" => Some(("exclude", eq_val)),
                        _ => None,
                    }
                } else if is_storage_objects_update {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-s" => Some(("storage-class", eq_val)),
                        _ => None,
                    }
                } else if is_storage_cp_mv {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-s" => Some(("storage-class", eq_val)),
                        "-a" => Some(("predefined-acl", eq_val)),
                        "-j" => Some(("gzip-in-flight", eq_val)),
                        "-z" => Some(("gzip-local", eq_val)),
                        "-L" => Some(("manifest-path", eq_val)),
                        _ => None,
                    }
                } else if is_storage_hmac_list {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-u" => Some(("service-account", eq_val)),
                        _ => None,
                    }
                } else if is_storage_hmac_update || is_storage_set_iam_policy {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-e" => Some(("etag", eq_val)),
                        _ => None,
                    }
                } else if is_storage_sign_url {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-d" => Some(("duration", eq_val)),
                        "-m" => Some(("http-verb", eq_val)),
                        "-p" => Some(("private-key-password", eq_val)),
                        "-r" => Some(("region", eq_val)),
                        _ => None,
                    }
                } else if is_storage_notif_create {
                    let (head, eq_val) = match tok.split_once('=') {
                        Some((h, v)) => (h, Some(v)),
                        None => (tok.as_str(), None),
                    };
                    match head {
                        "-m" => Some(("custom-attributes", eq_val)),
                        "-e" => Some(("event-types", eq_val)),
                        "-p" => Some(("object-prefix", eq_val)),
                        "-f" => Some(("payload-format", eq_val)),
                        "-t" => Some(("topic", eq_val)),
                        _ => None,
                    }
                } else {
                    None
                };
            if let Some((long_name, eq_val)) = short_val_flag {
                let err_cmd = resolve_command_dot_path(track, &cmd_tokens, &prescanned);
                let v = match eq_val {
                    Some(v) => v.to_string(),
                    None => take_flag_val(&err_cmd, long_name, None, args, &mut i)?,
                };
                meta.cmd_flag_positions
                    .push((cmd_tokens.len(), tok.clone()));
                cmd_args.push_flag(long_name.to_string(), v);
                i += 1;
                continue;
            }
            if is_storage_cat && tok == "-d" {
                meta.cmd_flag_positions
                    .push((cmd_tokens.len(), tok.clone()));
                cmd_args.push_flag("display-url".to_string(), "true".to_string());
                i += 1;
                continue;
            }
            let mapped = if tok.len() == 2 {
                let ch = tok.as_bytes()[1] as char;
                if is_storage_ls {
                    match ch {
                        'r' | 'R' => Some("recursive"),
                        'a' => Some("all-versions"),
                        'b' => Some("buckets"),
                        'e' => Some("etag"),
                        'j' => Some("json"),
                        'I' => Some("read-paths-from-stdin"),
                        'l' => Some("long"),
                        'L' => Some("full"),
                        _ => None,
                    }
                } else if is_storage_rm {
                    match ch {
                        'r' | 'R' => Some("recursive"),
                        'a' => Some("all-versions"),
                        'c' => Some("continue-on-error"),
                        'I' => Some("read-paths-from-stdin"),
                        _ => None,
                    }
                } else if is_storage_buckets_create {
                    match ch {
                        'b' => Some("uniform-bucket-level-access"),
                        _ => None,
                    }
                } else if is_storage_du {
                    match ch {
                        'a' => Some("all-versions"),
                        'c' => Some("total"),
                        's' => Some("summarize"),
                        '0' => Some("zero-terminator"),
                        'r' => Some("readable-sizes"),
                        _ => None,
                    }
                } else if is_storage_rsync {
                    match ch {
                        'r' | 'R' => Some("recursive"),
                        'c' => Some("checksums-only"),
                        'n' => Some("dry-run"),
                        'u' => Some("skip-if-dest-has-newer-mtime"),
                        _ => None,
                    }
                } else if is_storage_objects_update {
                    match ch {
                        'r' | 'R' => Some("recursive"),
                        'a' => Some("all-versions"),
                        'I' => Some("read-paths-from-stdin"),
                        _ => None,
                    }
                } else if is_storage_cp_mv {
                    match ch {
                        'r' | 'R' if is_storage_cp => Some("recursive"),
                        'n' => Some("no-clobber"),
                        'I' => Some("read-paths-from-stdin"),
                        'c' => Some("continue-on-error"),
                        'J' => Some("gzip-in-flight-all"),
                        'Z' => Some("gzip-local-all"),
                        'v' => Some("print-created-message"),
                        'P' => Some("preserve-posix"),
                        'U' => Some("skip-unsupported"),
                        'A' => Some("all-versions"),
                        'D' => Some("daisy-chain"),
                        _ => None,
                    }
                } else if is_storage_hmac_list {
                    match ch {
                        'a' => Some("all"),
                        'l' => Some("long"),
                        _ => None,
                    }
                } else if is_storage_restore {
                    match ch {
                        'a' => Some("all-versions"),
                        _ => None,
                    }
                } else if is_storage_notif_create {
                    match ch {
                        's' => Some("skip-topic-setup"),
                        _ => None,
                    }
                } else if is_storage_objects_set_iam_policy {
                    match ch {
                        'r' | 'R' => Some("recursive"),
                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(long_flag) = mapped {
                meta.cmd_flag_positions
                    .push((cmd_tokens.len(), tok.clone()));
                cmd_args.push_flag(long_flag.to_string(), "true".to_string());
            } else {
                meta.unknown_short_flags.push(tok.clone());
            }
            i += 1;
            continue;
        }

        // First non-flag token may be release track alpha/beta/preview
        if cmd_tokens.is_empty() && track == ReleaseTrack::Ga {
            if tok == "alpha" {
                track = ReleaseTrack::Alpha;
                i += 1;
                continue;
            } else if tok == "beta" {
                track = ReleaseTrack::Beta;
                i += 1;
                continue;
            } else if tok == "preview" {
                track = ReleaseTrack::Preview;
                i += 1;
                continue;
            }
        }

        cmd_tokens.push(tok.clone());
        i += 1;
    }

    Ok((global, track, cmd_tokens, cmd_args, meta))
}

fn is_argparse_negative_number(tok: &str) -> bool {
    tok.strip_prefix('-').is_some_and(|rest| {
        !rest.is_empty()
            && rest.bytes().any(|b| b.is_ascii_digit())
            && rest.bytes().filter(|&b| b == b'.').count() <= 1
            && rest.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && !rest.ends_with('.')
    })
}

fn is_flag_value_token(tok: &str) -> bool {
    if !tok.starts_with('-') || tok == "-" {
        return true;
    }
    is_argparse_negative_number(tok)
}

/// Exact table of Calliope group-level flags across SDK 594.0.0 so flags placed on their
/// owning ancestor group remain valid while subcommand flags placed before the leaf are rejected.
const GROUP_LEVEL_FLAGS: &[(&str, &[&str])] = &[
    (
        "components",
        &[
            "architecture-override",
            "operating-system-override",
            "sdk-root-override",
            "snapshot-url-override",
        ],
    ),
    (
        "container accelerator-network-profiles",
        &["location", "region", "zone"],
    ),
    ("container clusters", &["location", "region", "zone"]),
    ("container clusters config", &["location", "region", "zone"]),
    ("container node-pools", &["location", "region", "zone"]),
    (
        "container node-pools config",
        &["location", "region", "zone"],
    ),
    ("container operations", &["location", "region", "zone"]),
    (
        "dataproc batches submit",
        &[
            "async",
            "batch",
            "container-image",
            "history-server-cluster",
            "kms-key",
            "labels",
            "metastore-service",
            "network",
            "properties",
            "region",
            "request-id",
            "resource-manager-tag",
            "service-account",
            "staging-bucket",
            "subnet",
            "tags",
            "ttl",
            "user-workload-authentication-type",
        ],
    ),
    (
        "dataproc-gdc service-instances spark-applications submit",
        &["dependency-images"],
    ),
    ("dataproc jobs submit", &["async", "bucket", "id", "region"]),
    (
        "dataproc sessions create",
        &[
            "async",
            "container-image",
            "history-server-cluster",
            "kernel",
            "kms-key",
            "labels",
            "max-idle",
            "metastore-service",
            "network",
            "property",
            "request-id",
            "resource-manager-tag",
            "service-account",
            "session_template",
            "staging-bucket",
            "subnet",
            "tags",
            "ttl",
            "user-workload-authentication-type",
        ],
    ),
    ("deployment-manager resources", &["deployment"]),
    ("dns record-sets transaction", &["transaction-file"]),
    ("emulators datastore", &["data-dir"]),
    ("emulators pubsub", &["data-dir"]),
    (
        "run configurations",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    (
        "run domain-mappings",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    ("run instances", &["region"]),
    ("run instances dev", &["region"]),
    ("run instances logs", &["region"]),
    ("run jobs", &["region"]),
    ("run jobs executions", &["region"]),
    ("run jobs executions logs", &["region"]),
    ("run jobs executions tasks", &["region"]),
    ("run jobs logs", &["region"]),
    (
        "run multi-region-services",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    (
        "run presets",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    ("run regions", &["platform"]),
    (
        "run revisions",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    ("run revisions logs", &["region"]),
    (
        "run routes",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    (
        "run services",
        &[
            "cluster",
            "cluster-location",
            "context",
            "kubeconfig",
            "namespace",
            "platform",
            "region",
        ],
    ),
    ("run services logs", &["region"]),
    ("run worker-pools logs", &["region"]),
];

fn is_group_level_flag(prefix: &str, flag_name: &str) -> bool {
    // Only boolean group-level flags (`--async`) accept a `--no-` negation; value flags never do.
    GROUP_LEVEL_FLAGS
        .iter()
        .find(|(g, _)| *g == prefix)
        .is_some_and(|(_, flags)| {
            flags.contains(&flag_name) || (flag_name == "no-async" && flags.contains(&"async"))
        })
}

fn is_group_level_value_flag(cmd_prefix: &[String], flag_name: &str) -> bool {
    if flag_name == "async" || flag_name == "no-async" {
        return false;
    }
    (1..=cmd_prefix.len()).any(|k| is_group_level_flag(&cmd_prefix[..k].join(" "), flag_name))
}

fn reject_misplaced_flags(
    track: ReleaseTrack,
    token_refs: &[&str],
    cmd_len: usize,
    meta: &ParseMeta,
) -> gcloud_core::Result<()> {
    for (pos, flag_name) in &meta.cmd_flag_positions {
        if *pos < cmd_len {
            let prefix = token_refs[..*pos].join(" ");
            if *pos > 0
                && (1..=*pos).any(|k| is_group_level_flag(&token_refs[..k].join(" "), flag_name))
            {
                continue;
            }
            let group_dot = if prefix.is_empty() {
                match track {
                    ReleaseTrack::Ga => "gcloud".to_string(),
                    ReleaseTrack::Beta => "gcloud.beta".to_string(),
                    ReleaseTrack::Alpha => "gcloud.alpha".to_string(),
                    ReleaseTrack::Preview => "gcloud.preview".to_string(),
                }
            } else {
                let dotted = token_refs[..*pos].join(".");
                match track {
                    ReleaseTrack::Ga => format!("gcloud.{dotted}"),
                    ReleaseTrack::Beta => format!("gcloud.beta.{dotted}"),
                    ReleaseTrack::Alpha => format!("gcloud.alpha.{dotted}"),
                    ReleaseTrack::Preview => format!("gcloud.preview.{dotted}"),
                }
            };
            let raw_tok = meta
                .raw_flag_tokens
                .get(flag_name)
                .cloned()
                .unwrap_or_else(|| format!("--{flag_name}"));
            return Err(GcloudError::UnrecognizedArguments {
                command: group_dot,
                args: format_unrecognized_flags_with_suggestions(&[raw_tok], &[]),
            });
        }
    }
    Ok(())
}

fn lookup_native_flag_is_bool(
    cmd_tokens: &[String],
    track: ReleaseTrack,
    flag_name: &str,
) -> Option<bool> {
    if cmd_tokens.is_empty() {
        return None;
    }
    let refs: Vec<&str> = cmd_tokens.iter().map(|s| s.as_str()).collect();
    let track_bit = track_to_bit(track);
    let max_end = refs.len().min(6);
    for split in (1..=max_end).rev() {
        if let Some(meta) = native_cli_meta::lookup_native_meta(&refs[..split]) {
            if let Some(f) = meta.find_flag(flag_name, track_bit) {
                return Some(f.is_bool);
            }
            return None;
        }
    }
    None
}

fn lookup_declarative_flag_is_bool(
    cmd_tokens: &[String],
    track: ReleaseTrack,
    flag_name: &str,
) -> Option<bool> {
    if cmd_tokens.is_empty() {
        return None;
    }
    if let Some(b) = lookup_native_flag_is_bool(cmd_tokens, track, flag_name) {
        return Some(b);
    }
    let reg = get_registry();
    for start in 0..cmd_tokens.len() {
        let max_end = (start + 6).min(cmd_tokens.len());
        for split in ((start + 1)..=max_end).rev() {
            let candidate = cmd_tokens[start..split].join(" ");
            if let Some(entry) = reg.get_command(&candidate)
                && let Some(spec) = &entry.declarative
            {
                if (flag_name == "async" || flag_name == "no-async")
                    && (spec.async_collection.is_some()
                        || spec.track_async_collections.contains_key(&track))
                    && spec.command_type.as_deref() != Some("WAIT")
                {
                    return Some(true);
                }
                let matches_track = |p: &gcloud_registry::DeclarativeParam| {
                    p.release_tracks.is_empty() || p.release_tracks.contains(&track)
                };
                if let Some(pos_name) = flag_name.strip_prefix("no-")
                    && spec.params.iter().any(|p| {
                        matches_track(p) && p.arg_name == pos_name && p.param_type == "bool"
                    })
                {
                    return Some(true);
                }
                if let Some(p) = spec
                    .params
                    .iter()
                    .find(|p| matches_track(p) && p.arg_name == flag_name)
                {
                    return Some(p.param_type == "bool");
                }
                // Resource attribute flags (per-track first, then default) always take a value
                if let Some(rs) = spec.track_resource_inlines.get(&track)
                    && rs
                        .attributes
                        .iter()
                        .any(|a| a.attribute_name.replace('_', "-") == flag_name)
                {
                    return Some(false);
                }
                if let Some(rref) = spec.track_resource_refs.get(&track)
                    && let Some(rs) = reg.get_resource_spec(rref)
                    && rs
                        .attributes
                        .iter()
                        .any(|a| a.attribute_name.replace('_', "-") == flag_name)
                {
                    return Some(false);
                }
                if let Some(ref rref) = spec.resource_ref
                    && let Some(rs) = reg.get_resource_spec(rref)
                    && rs
                        .attributes
                        .iter()
                        .any(|a| a.attribute_name.replace('_', "-") == flag_name)
                {
                    return Some(false);
                }
                if let Some(ref rs) = spec.resource_inline
                    && rs
                        .attributes
                        .iter()
                        .any(|a| a.attribute_name.replace('_', "-") == flag_name)
                {
                    return Some(false);
                }
                return None;
            }
        }
    }
    None
}

fn current_cmd_dot_path(track: ReleaseTrack, cmd_tokens: &[String]) -> String {
    let base = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    if cmd_tokens.is_empty() {
        base.to_string()
    } else {
        format!("{base}.{}", cmd_tokens.join("."))
    }
}

const GLOBAL_SUGGESTION_FLAGS: &[&str] = &[
    "account",
    "access-token-file",
    "billing-project",
    "configuration",
    "flags-file",
    "flatten",
    "format",
    "help",
    "impersonate-service-account",
    "log-http",
    "no-log-http",
    "no-user-output-enabled",
    "project",
    "quiet",
    "trace-token",
    "user-output-enabled",
    "verbosity",
    "version",
];

fn difflib_similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    // Exact Python `difflib.SequenceMatcher.ratio()` via recursive longest contiguous matching block.
    fn match_len(
        ab: &[u8],
        a_lo: usize,
        a_hi: usize,
        bb: &[u8],
        b_lo: usize,
        b_hi: usize,
    ) -> usize {
        if a_lo >= a_hi || b_lo >= b_hi {
            return 0;
        }
        let mut best_i = a_lo;
        let mut best_j = b_lo;
        let mut best_size = 0usize;
        let mut j2len = vec![0usize; b_hi - b_lo];
        for (i, &ac) in ab.iter().enumerate().take(a_hi).skip(a_lo) {
            let mut new_j2len = vec![0usize; b_hi - b_lo];
            for (j, &bc) in bb.iter().enumerate().take(b_hi).skip(b_lo) {
                if ac == bc {
                    let prev = if j > b_lo { j2len[j - b_lo - 1] } else { 0 };
                    let k = prev + 1;
                    new_j2len[j - b_lo] = k;
                    if k > best_size {
                        best_i = i + 1 - k;
                        best_j = j + 1 - k;
                        best_size = k;
                    }
                }
            }
            j2len = new_j2len;
        }
        if best_size == 0 {
            return 0;
        }
        best_size
            + match_len(ab, a_lo, best_i, bb, b_lo, best_j)
            + match_len(ab, best_i + best_size, a_hi, bb, best_j + best_size, b_hi)
    }
    let matches = match_len(ab, 0, ab.len(), bb, 0, bb.len());
    (2.0 * matches as f64) / ((ab.len() + bb.len()) as f64)
}

fn format_unrecognized_flags_with_suggestions(
    raw_flags: &[String],
    extra_candidates: &[String],
) -> String {
    let mut pool: Vec<String> = GLOBAL_SUGGESTION_FLAGS
        .iter()
        .map(|s| format!("--{s}"))
        .collect();
    for c in extra_candidates {
        let f = if c.starts_with("--") {
            c.clone()
        } else {
            format!("--{c}")
        };
        if !pool.contains(&f) {
            pool.push(f);
        }
    }
    let mut parts: Vec<String> = Vec::with_capacity(raw_flags.len());
    for tok in raw_flags {
        let flag_only = tok.split_once('=').map(|(k, _)| k).unwrap_or(tok.as_str());
        if flag_only.starts_with("--") && flag_only.len() > 2 {
            // Match upstream `calliope/parser_extensions.py` suggestion heuristic:
            // check negated `--no-X` -> `--X`, prefix/similarity >= 0.6 against pool.
            let stripped_no = flag_only.strip_prefix("--no-").map(|r| format!("--{r}"));
            let best = if let Some(ref pos_form) = stripped_no
                && pool.iter().any(|c| c == pos_form)
            {
                Some(pos_form.clone())
            } else {
                let mut best_cand: Option<(f64, String)> = None;
                for cand in &pool {
                    if cand == flag_only {
                        continue;
                    }
                    let a_cmp = flag_only.trim_start_matches('-');
                    let b_cmp = cand.trim_start_matches('-');
                    let mut score = difflib_similarity(a_cmp, b_cmp);
                    // Boost prefix matches like `--proj` -> `--project`, `--al` -> `--all`
                    if cand.starts_with(flag_only) {
                        score = score.max(0.75);
                    }
                    if score >= 0.6 {
                        let better = match &best_cand {
                            None => true,
                            Some((bs, bc)) => {
                                score > *bs + 1e-9 || ((score - *bs).abs() <= 1e-9 && cand < bc)
                            }
                        };
                        if better {
                            best_cand = Some((score, cand.clone()));
                        }
                    }
                }
                best_cand.map(|(_, c)| c)
            };
            if let Some(sugg) = best {
                parts.push(format!("{tok} (did you mean '{sugg}'?)"));
                continue;
            }
        }
        parts.push(tok.clone());
    }
    parts.join(" ")
}

fn resolve_command_dot_path(
    track: ReleaseTrack,
    cmd_tokens: &[String],
    prescanned: &[String],
) -> String {
    let base = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    let toks = if !cmd_tokens.is_empty() {
        cmd_tokens
    } else {
        prescanned
    };
    if toks.is_empty() {
        return base.to_string();
    }
    let reg = get_registry();
    for len in (1..=toks.len()).rev() {
        let candidate = toks[..len].join(" ");
        let dot_cand = format!("gcloud.{}", toks[..len].join("."));
        if reg.get_command(&candidate).is_some()
            || reg.get_group(&candidate).is_some()
            || native_cli_meta::lookup_native_meta_by_dot(&dot_cand).is_some()
        {
            return format!("{base}.{}", toks[..len].join("."));
        }
    }
    format!("{base}.{}", toks.join("."))
}

fn take_flag_val(
    command: &str,
    name: &str,
    inline: Option<String>,
    args: &[String],
    i: &mut usize,
) -> gcloud_core::Result<String> {
    if let Some(v) = inline {
        return Ok(v);
    }
    if *i + 1 < args.len() && is_flag_value_token(&args[*i + 1]) {
        *i += 1;
        return Ok(args[*i].clone());
    }
    Err(GcloudError::InvalidArgument {
        command: command.to_string(),
        flag: format!("--{name}"),
        message: "expected one argument".into(),
    })
}

fn is_known_value_flag(name: &str) -> bool {
    matches!(
        name,
        "new-name"
            | "key-file"
            | "key-file-type"
            | "filter-account"
            | "zone"
            | "zones"
            | "region"
            | "regions"
            | "location"
            | "locations"
            | "instance"
            | "instances"
            | "topic"
            | "topic-project"
            | "secret"
            | "out-file"
            | "database"
            | "iam-account"
            | "managed-by"
            | "created-before"
            | "member"
            | "role"
            | "condition"
            | "condition-from-file"
            | "display-name"
            | "config"
            | "description"
            | "nodes"
            | "processing-units"
            | "edition"
            | "billing-account"
            | "organization"
            | "folder"
            | "keyring"
            | "cluster"
            | "service"
            | "scope"
            | "scopes"
            | "lifetime"
            | "query"
            | "asset-types"
            | "push-endpoint"
            | "ack-deadline"
            | "expiration-period"
            | "message-retention-duration"
            | "max-messages"
            | "message"
            | "attribute"
            | "ordering-key"
            | "labels"
            | "regexp"
            | "network"
            | "default-storage-class"
            | "bucket"
            | "view"
            | "range"
            | "tags"
            | "order-by"
            | "read-mask"
            | "password-file"
            | "check-certs"
            | "ddl"
            | "ddl-file"
            | "database-dialect"
            | "order"
            | "freshness"
            | "resource-names"
            | "name"
            | "type"
            | "status"
            | "platform"
            | "namespace"
            | "dir"
            | "host-port"
            | "data-dir"
    )
}

fn is_known_bool_flag(name: &str) -> bool {
    if name.starts_with("no-") {
        return true;
    }
    matches!(
        name,
        "all"
            | "activate"
            | "installation"
            | "available"
            | "enabled"
            | "async"
            | "show-log"
            | "run-diagnostics"
            | "show-versions"
            | "show-platform"
            | "only-local-state"
            | "recursive"
            | "force"
            | "uniform-bucket-level-access"
            | "public-access-prevention"
            | "pap"
            | "anonymize"
            | "display-url"
            | "enable-cloud-apis"
            | "prompt-for-password"
            | "auto-ack"
            | "return-immediately"
            | "enable-message-ordering"
            | "retain-acked-messages"
            | "all-versions"
            | "continue-on-error"
            | "full"
            | "long"
            | "readable-sizes"
            | "internal-ip"
            | "set-as-default"
            | "gen2"
            | "v2"
            | "global"
            | "ongoing"
            | "hide-no-traffic"
            | "show-deleted"
            | "show-unset"
            | "show-edition"
            | "show-sql-network-architecture"
            | "show-transactional-log-storage-state"
    )
}

fn format_alternate_tracks(tokens: &[String], tracks: &[ReleaseTrack]) -> String {
    let mut lines = Vec::new();
    for t in [
        ReleaseTrack::Ga,
        ReleaseTrack::Alpha,
        ReleaseTrack::Beta,
        ReleaseTrack::Preview,
    ] {
        if tracks.contains(&t) {
            let suffix = if tokens.is_empty() {
                String::new()
            } else {
                format!(" {}", tokens.join(" "))
            };
            match t {
                ReleaseTrack::Ga => lines.push(format!("  gcloud{suffix}")),
                ReleaseTrack::Alpha => lines.push(format!("  gcloud alpha{suffix}")),
                ReleaseTrack::Beta => lines.push(format!("  gcloud beta{suffix}")),
                ReleaseTrack::Preview => lines.push(format!("  gcloud preview{suffix}")),
            }
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!(
            "\nThis command is available in one or more alternate release tracks.  Try:\n{}",
            lines.join("\n")
        )
    }
}

fn format_missing_subcommand_error(
    reg: &ShardedRegistryView<'_>,
    dot_path: &str,
    group_key: &str,
    track: ReleaseTrack,
    group: &gcloud_registry::GroupEntry,
) -> String {
    let prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud beta",
        ReleaseTrack::Alpha => "gcloud alpha",
        ReleaseTrack::Preview => "gcloud preview",
    };
    let cmd_str = if group_key.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {group_key}")
    };
    let mut out = format!("ERROR: ({dot_path}) Command name argument expected.\n");

    let (subgroups, subcommands) = filter_track_group_children(reg, group_key, group, track);

    if !subgroups.is_empty() {
        out.push_str(&format!("\nAvailable groups for {cmd_str}:\n\n"));
        let pairs: Vec<(String, String)> = subgroups
            .iter()
            .map(|name| {
                let full = format!("{group_key} {name}");
                let brief = reg.get_group(&full).map(|g| g.brief).unwrap_or_default();
                (name.clone(), brief)
            })
            .collect();
        out.push_str(&format_available_entries(&pairs));
    }

    if !subcommands.is_empty() {
        out.push_str(&format!("\nAvailable commands for {cmd_str}:\n\n"));
        let pairs: Vec<(String, String)> = subcommands
            .iter()
            .map(|name| {
                let full = format!("{group_key} {name}");
                let brief = reg.get_command(&full).map(|c| c.brief).unwrap_or_default();
                (name.clone(), brief)
            })
            .collect();
        out.push_str(&format_available_entries(&pairs));
    }

    out.push_str(&format!(
        "\nFor detailed information on this command and its flags, run:\n  {cmd_str} --help\n"
    ));
    out
}

fn format_available_entries(entries: &[(String, String)]) -> String {
    let max_name = entries.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
    let col_width = max_name.max(22) + 2;
    let desc_indent = 6 + col_width;
    let wrap_width = 80usize;
    let mut out = String::new();
    for (name, brief) in entries {
        if brief.is_empty() {
            out.push_str(&format!("      {name}\n"));
            continue;
        }
        let pad = " ".repeat(col_width.saturating_sub(name.len()));
        let mut line = format!("      {name}{pad}");
        let cont_pad = " ".repeat(desc_indent);
        let mut first_word = true;
        for word in brief.split_whitespace() {
            if first_word {
                line.push_str(word);
                first_word = false;
            } else if line.len() + 1 + word.len() <= wrap_width {
                line.push(' ');
                line.push_str(word);
            } else {
                out.push_str(&line);
                out.push('\n');
                line = format!("{cont_pad}{word}");
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn format_invalid_choice_usage(
    reg: &ShardedRegistryView<'_>,
    parent_key: &str,
    track: ReleaseTrack,
) -> String {
    let prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud beta",
        ReleaseTrack::Alpha => "gcloud alpha",
        ReleaseTrack::Preview => "gcloud preview",
    };
    if !parent_key.is_empty() {
        let cmd_str = format!("{prefix} {parent_key}");
        let mut children: Vec<String> = Vec::new();
        if let Some(g) = reg.get_group(parent_key) {
            if track == ReleaseTrack::Ga
                && (!g.public_ga_subgroups.is_empty() || !g.public_ga_subcommands.is_empty())
            {
                children.extend(g.public_ga_subgroups);
                children.extend(g.public_ga_subcommands);
            } else {
                for name in g.subgroups {
                    let full = format!("{parent_key} {name}");
                    if reg
                        .get_group(&full)
                        .map(|sg| {
                            sg.release_tracks.is_empty() || sg.release_tracks.contains(&track)
                        })
                        .unwrap_or(true)
                    {
                        children.push(name);
                    }
                }
                for name in g.subcommands {
                    let full = format!("{parent_key} {name}");
                    if reg
                        .get_command(&full)
                        .map(|sc| {
                            sc.release_tracks.is_empty() || sc.release_tracks.contains(&track)
                        })
                        .unwrap_or(true)
                    {
                        children.push(name);
                    }
                }
            }
        }
        children.sort();
        children.dedup();
        if !children.is_empty() {
            let mut out = String::from("\nMaybe you meant:");
            for c in &children {
                out.push_str(&format!("\n  {cmd_str} {c}"));
            }
            out.push_str(
                "\n\nTo search the help text of gcloud commands, run:\n  gcloud help -- SEARCH_TERMS",
            );
            return out;
        }
    }

    let cmd_str = if parent_key.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {parent_key}")
    };
    let mut out = format!("\nUsage: {cmd_str} [optional flags] <group | command>");
    if let Some(g) = reg.get_group(parent_key) {
        let (subgroups, subcommands) = filter_track_group_children(reg, parent_key, &g, track);
        if !subgroups.is_empty() {
            out.push_str(&format_wrapped_choices(
                "  group may be           ",
                &subgroups,
            ));
        }
        if !subcommands.is_empty() {
            out.push_str(&format_wrapped_choices(
                "  command may be         ",
                &subcommands,
            ));
        }
    }
    out.push_str(&format!(
        "\n\nFor detailed information on this command and its flags, run:\n  {cmd_str} --help"
    ));
    out
}

fn format_wrapped_choices(prefix: &str, items: &[String]) -> String {
    let indent = " ".repeat(prefix.len());
    let mut out = format!("\n{prefix}");
    let mut col = prefix.len();
    for (idx, item) in items.iter().enumerate() {
        let has_next = idx + 1 < items.len();
        let token = if has_next {
            format!("{item} |")
        } else {
            item.clone()
        };
        if idx > 0 {
            if col + 1 + token.len() > 80 {
                out.push_str(&format!("\n{indent}{token}"));
                col = indent.len() + token.len();
            } else {
                out.push(' ');
                out.push_str(&token);
                col += 1 + token.len();
            }
        } else {
            out.push_str(&token);
            col += token.len();
        }
    }
    out
}

fn wrap_indented(text: &str, indent: usize, width: usize) -> String {
    let pad = " ".repeat(indent);
    let mut out = String::new();
    for (p_idx, para) in text.split("\n\n").enumerate() {
        if p_idx > 0 {
            out.push('\n');
        }
        let trimmed = para.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Preserve indented code blocks / example commands verbatim
        if para
            .lines()
            .all(|l| l.trim().is_empty() || l.starts_with('$') || l.starts_with("  "))
        {
            for line in para.lines() {
                if line.trim().is_empty() {
                    out.push('\n');
                } else {
                    out.push_str(&format!("{pad}    {}\n", line.trim()));
                }
            }
            continue;
        }
        let mut line = String::new();
        for word in trimmed.split_whitespace() {
            if line.is_empty() {
                line.push_str(&pad);
                line.push_str(word);
            } else if line.len() + 1 + word.len() <= width {
                line.push(' ');
                line.push_str(word);
            } else {
                out.push_str(&line);
                out.push('\n');
                line.clear();
                line.push_str(&pad);
                line.push_str(word);
            }
        }
        if !line.is_empty() {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

const GCLOUD_WIDE_FLAGS_SECTION: &str = "\
GCLOUD WIDE FLAGS
    These flags are available to all commands: --access-token-file, --account,
    --billing-project, --configuration, --flags-file, --flatten, --format,
    --help, --impersonate-service-account, --log-http, --project, --quiet,
    --trace-token, --user-output-enabled, --verbosity.

    Run $ gcloud help for details.
";

const LIST_COMMAND_FLAGS_SECTION: &str = "\
LIST COMMAND FLAGS
     --filter=EXPRESSION
        Apply a Boolean filter EXPRESSION to each resource item to be listed.
        If the expression evaluates True, then that item is listed. For more
        details and examples of filter expressions, run $ gcloud topic filters.
        This flag interacts with other flags that are applied in this order:
        --flatten, --sort-by, --filter, --limit.

     --limit=LIMIT
        Maximum number of resources to list. The default is unlimited. This
        flag interacts with other flags that are applied in this order:
        --flatten, --sort-by, --filter, --limit.

     --page-size=PAGE_SIZE
        Some services group resource list output into pages. This flag
        specifies the maximum number of resources per page. The default is
        determined by the service if it supports paging, otherwise it is
        unlimited (no paging). Paging may be applied before or after --filter
        and --limit depending on the service.

     --sort-by=[FIELD,...]
        Comma-separated list of resource field key names to sort by. The
        default order is ascending. Prefix a field with ``~'' for descending
        order on that field. This flag interacts with other flags that are
        applied in this order: --flatten, --sort-by, --filter, --limit.

     --uri
        Print a list of resource URIs instead of the default output, and change
        the command output to a list of URIs. If this flag is used with
        --format, the formatting is applied on this URI list. To display URIs
        alongside other keys instead, use the uri() transform.
";

fn apply_console_bullets(page: String) -> String {
    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LC_CTYPE"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_else(|_| "UTF-8".to_string());
    let is_utf8 = locale.to_ascii_lowercase().contains("utf");
    if !is_utf8 {
        return page;
    }
    let mut out = String::with_capacity(page.len() + 64);
    for line in page.split_inclusive('\n') {
        let trimmed_start = line.trim_start_matches(' ');
        let spaces = line.len() - trimmed_start.len();
        if spaces >= 6 && spaces.is_multiple_of(2) {
            if let Some(rest) = trimmed_start.strip_prefix("o ") {
                out.push_str(&line[..spaces]);
                out.push_str("▪ ");
                out.push_str(rest);
                continue;
            }
            if spaces >= 8
                && let Some(rest) = trimmed_start.strip_prefix("* ")
                && !rest.starts_with(' ')
            {
                out.push_str(&line[..spaces]);
                out.push_str("◆ ");
                out.push_str(rest);
                continue;
            }
            if spaces >= 10
                && let Some(rest) = trimmed_start.strip_prefix("+ ")
            {
                out.push_str(&line[..spaces]);
                out.push_str("▸ ");
                out.push_str(rest);
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

fn resolve_help_target(cmd_tokens: &[String], track: ReleaseTrack) -> Vec<String> {
    if cmd_tokens.is_empty() {
        return Vec::new();
    }
    let reg = get_registry();
    let full_key = cmd_tokens.join(" ");
    if reg.get_group(&full_key).is_some() || reg.get_command(&full_key).is_some() {
        return cmd_tokens.to_vec();
    }
    let token_refs: Vec<&str> = cmd_tokens.iter().map(|s| s.as_str()).collect();
    if let Some((native_len, _)) = match_native_prefix(&token_refs, track) {
        return cmd_tokens[..native_len].to_vec();
    }
    // Only strip trailing positional args after a real leaf command (never after a group!)
    for split in (1..cmd_tokens.len()).rev() {
        let cand = cmd_tokens[..split].join(" ");
        if reg.get_command(&cand).is_some() {
            return cmd_tokens[..split].to_vec();
        }
    }
    cmd_tokens.to_vec()
}

fn filter_track_group_children(
    reg: &ShardedRegistryView<'_>,
    parent_key: &str,
    g: &gcloud_registry::GroupEntry,
    track: ReleaseTrack,
) -> (Vec<String>, Vec<String>) {
    // Prefer exact per-track public child lists from `STATIC_COMPLETION_CLI_TREE` (never fall back
    // to hidden commands when the track is present in `public_track_*`!).
    if let (Some(pub_sg), Some(pub_sc)) = (
        g.public_track_subgroups.get(&track),
        g.public_track_subcommands.get(&track),
    ) {
        let subgroups: Vec<String> = pub_sg
            .iter()
            .filter(|s| {
                if parent_key.is_empty() {
                    if track != ReleaseTrack::Ga {
                        if matches!(
                            s.as_str(),
                            "alpha" | "beta" | "preview" | "components" | "info" | "version"
                        ) {
                            return false;
                        }
                    } else if s.as_str() == "preview" {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        let subcommands: Vec<String> = pub_sc
            .iter()
            .filter(|s| {
                !(parent_key.is_empty()
                    && track != ReleaseTrack::Ga
                    && matches!(s.as_str(), "components" | "info" | "version"))
            })
            .cloned()
            .collect();
        return (subgroups, subcommands);
    }

    let raw_subgroups = if track == ReleaseTrack::Ga && !g.public_ga_subgroups.is_empty() {
        &g.public_ga_subgroups
    } else {
        &g.subgroups
    };
    let subgroups: Vec<String> = raw_subgroups
        .iter()
        .filter(|s| {
            if parent_key.is_empty() {
                if track != ReleaseTrack::Ga {
                    if matches!(
                        s.as_str(),
                        "alpha" | "beta" | "preview" | "components" | "info" | "version"
                    ) {
                        return false;
                    }
                } else if s.as_str() == "preview" {
                    return false;
                }
            }
            if track == ReleaseTrack::Ga && !g.public_ga_subgroups.is_empty() {
                return true;
            }
            let full = if parent_key.is_empty() {
                (*s).clone()
            } else {
                format!("{parent_key} {s}")
            };
            reg.get_group(&full)
                .map(|sg| sg.public_tracks.contains(&track))
                .unwrap_or(false)
        })
        .cloned()
        .collect();

    let raw_subcommands = if track == ReleaseTrack::Ga && !g.public_ga_subcommands.is_empty() {
        &g.public_ga_subcommands
    } else {
        &g.subcommands
    };
    let subcommands: Vec<String> = raw_subcommands
        .iter()
        .filter(|s| {
            if parent_key.is_empty()
                && track != ReleaseTrack::Ga
                && matches!(s.as_str(), "components" | "info" | "version")
            {
                return false;
            }
            if track == ReleaseTrack::Ga && !g.public_ga_subcommands.is_empty() {
                return true;
            }
            let full = if parent_key.is_empty() {
                (*s).clone()
            } else {
                format!("{parent_key} {s}")
            };
            reg.get_command(&full)
                .map(|sc| sc.public_tracks.contains(&track))
                .unwrap_or(false)
        })
        .cloned()
        .collect();

    (subgroups, subcommands)
}

fn format_invalid_help_choice_output(cmd_tokens: &[String], track: ReleaseTrack) -> CommandOutput {
    let reg = get_registry();
    let track_prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    let mut deepest_valid = 0usize;
    for split in 1..cmd_tokens.len() {
        let cand = cmd_tokens[..split].join(" ");
        if let Some(grp) = reg.get_group(&cand)
            && (grp.release_tracks.is_empty() || grp.release_tracks.contains(&track))
        {
            deepest_valid = split;
        } else {
            break;
        }
    }
    let parent_key = if deepest_valid > 0 {
        cmd_tokens[..deepest_valid].join(" ")
    } else {
        String::new()
    };
    let parent = if deepest_valid > 0 {
        format!("{track_prefix}.{}", cmd_tokens[..deepest_valid].join("."))
    } else {
        track_prefix.to_string()
    };
    let bad = cmd_tokens
        .get(deepest_valid)
        .map(|s| s.as_str())
        .unwrap_or("");
    let usage = format_invalid_choice_usage(reg, &parent_key, track);
    CommandOutput {
        stdout: String::new(),
        stdout_bytes: None,
        stderr: format!("ERROR: ({parent}) Invalid choice: '{bad}'.{usage}\n"),
        exit_code: 2,
    }
}

fn validate_help_track(
    reg: &ShardedRegistryView<'_>,
    cmd_tokens: &[String],
    key: &str,
    track: ReleaseTrack,
) -> Option<CommandOutput> {
    if key.is_empty() {
        return None;
    }
    let track_prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud.beta",
        ReleaseTrack::Alpha => "gcloud.alpha",
        ReleaseTrack::Preview => "gcloud.preview",
    };
    if track != ReleaseTrack::Ga
        && matches!(
            cmd_tokens.first().map(|s| s.as_str()),
            Some("version" | "info" | "components")
        )
    {
        let alt = format_alternate_tracks(cmd_tokens, &[ReleaseTrack::Ga]);
        return Some(CommandOutput {
            stdout: String::new(),
            stdout_bytes: None,
            stderr: format!(
                "ERROR: ({track_prefix}) Invalid choice: '{}'.{alt}\n",
                cmd_tokens[0]
            ),
            exit_code: 2,
        });
    }
    // Check intermediate ancestor groups shallowest-first (matches execute_parsed & upstream gcloud)
    for split in 1..cmd_tokens.len() {
        let candidate = cmd_tokens[..split].join(" ");
        if let Some(grp) = reg.get_group(&candidate)
            && !grp.release_tracks.is_empty()
            && !grp.release_tracks.contains(&track)
        {
            let parent = if split > 1 {
                format!("{track_prefix}.{}", cmd_tokens[..split - 1].join("."))
            } else {
                track_prefix.to_string()
            };
            let leaf = &cmd_tokens[split - 1];
            let alt = format_alternate_tracks(&cmd_tokens[..split], &grp.public_tracks);
            return Some(CommandOutput {
                stdout: String::new(),
                stdout_bytes: None,
                stderr: format!("ERROR: ({parent}) Invalid choice: '{leaf}'.{alt}\n"),
                exit_code: 2,
            });
        }
    }
    if let Some(entry) = reg.get_command(key)
        && !entry.release_tracks.is_empty()
        && !entry.release_tracks.contains(&track)
    {
        let parent = if cmd_tokens.len() > 1 {
            format!(
                "{track_prefix}.{}",
                cmd_tokens[..cmd_tokens.len() - 1].join(".")
            )
        } else {
            track_prefix.to_string()
        };
        let leaf = cmd_tokens.last().map(|s| s.as_str()).unwrap_or("");
        let alt = format_alternate_tracks(cmd_tokens, &entry.public_tracks);
        return Some(CommandOutput {
            stdout: String::new(),
            stdout_bytes: None,
            stderr: format!("ERROR: ({parent}) Invalid choice: '{leaf}'.{alt}\n"),
            exit_code: 2,
        });
    }
    if let Some(group) = reg.get_group(key)
        && !group.release_tracks.is_empty()
        && !group.release_tracks.contains(&track)
    {
        let parent = if cmd_tokens.len() > 1 {
            format!(
                "{track_prefix}.{}",
                cmd_tokens[..cmd_tokens.len() - 1].join(".")
            )
        } else {
            track_prefix.to_string()
        };
        let leaf = cmd_tokens.last().map(|s| s.as_str()).unwrap_or("");
        let alt = format_alternate_tracks(cmd_tokens, &group.public_tracks);
        return Some(CommandOutput {
            stdout: String::new(),
            stdout_bytes: None,
            stderr: format!("ERROR: ({parent}) Invalid choice: '{leaf}'.{alt}\n"),
            exit_code: 2,
        });
    }
    None
}

fn render_short_help(cmd_tokens: &[String], track: ReleaseTrack) -> CommandOutput {
    let resolved = resolve_help_target(cmd_tokens, track);
    let cmd_tokens = resolved.as_slice();
    let reg = get_registry();
    let key = cmd_tokens.join(" ");
    if key == "__bare__" {
        return format_invalid_help_choice_output(cmd_tokens, track);
    }
    if let Some(err_out) = validate_help_track(reg, cmd_tokens, &key, track) {
        return err_out;
    }
    let prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud beta",
        ReleaseTrack::Alpha => "gcloud alpha",
        ReleaseTrack::Preview => "gcloud preview",
    };
    let full_cmd = if key.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {key}")
    };

    // Group short help: `Usage: gcloud <group> [optional flags] <group | command>`
    if let Some(g) = reg.get_group(&key) {
        let (subgroups, subcommands) = filter_track_group_children(reg, &key, &g, track);
        let target_label = match (!subgroups.is_empty(), !subcommands.is_empty()) {
            (true, true) => "<group | command>",
            (true, false) => "<group>",
            (false, true) => "<command>",
            (false, false) => "",
        };
        let mut out = if target_label.is_empty() {
            format!("Usage: {full_cmd} [optional flags]")
        } else {
            format!("Usage: {full_cmd} [optional flags] {target_label}")
        };
        if !subgroups.is_empty() {
            out.push_str(&format_wrapped_choices(
                "  group may be           ",
                &subgroups,
            ));
        }
        if !subcommands.is_empty() {
            out.push_str(&format_wrapped_choices(
                "  command may be         ",
                &subcommands,
            ));
        }
        out.push_str(&format!(
            "\n\nFor detailed information on this command and its flags, run:\n  {full_cmd} --help\n"
        ));
        return CommandOutput::ok(out);
    }

    // Command short help: extract optional flags & required args directly from the exact SYNOPSIS
    // in `ShardedHelpView` (falling back to GA page for beta/alpha tracks) so all 7,616 commands
    // render exact upstream `-h` usage.
    let mut opt_flags: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    opt_flags.insert("--help".to_string());
    let mut req_tokens: Vec<String> = Vec::new();
    let help_page_opt = if key == "__bare__" {
        None
    } else {
        get_help_archive().get_page(&key)
    };
    let token_refs_short: Vec<&str> = cmd_tokens.iter().map(|s| s.as_str()).collect();
    if !key.is_empty()
        && help_page_opt.is_none()
        && reg.get_command(&key).is_none()
        && reg.get_group(&key).is_none()
        && match_native_prefix(&token_refs_short, track).is_none()
    {
        return format_invalid_help_choice_output(cmd_tokens, track);
    }
    if let Some(page) = help_page_opt
        && let Some(syn_start) = page.find("SYNOPSIS\n")
    {
        let after = &page[syn_start + "SYNOPSIS\n".len()..];
        let syn_end = after.find("\n\n").unwrap_or(after.len());
        // R28-S2-4: Collapse multi-line continuation indentation inside SYNOPSIS.
        let syn_text = after[..syn_end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let ga_cmd = if key.is_empty() {
            "gcloud".to_string()
        } else {
            format!("gcloud {key}")
        };
        let syn_rest = syn_text
            .trim()
            .strip_prefix(&full_cmd)
            .or_else(|| syn_text.trim().strip_prefix(&ga_cmd))
            .unwrap_or(&syn_text)
            .trim();
        // Bracket/paren-depth-aware SYNOPSIS parser:
        // 1. Harvest all `--flag` names anywhere in SYNOPSIS (trimming trailing `,` from short aliases).
        // 2. Keep ONLY leading positional / required flag segments (depth 0 tokens, plus top-level
        //    optional positional blocks like `[NAME ...]` or `[PATH ...]` that don't start with `-`).
        let mut cur_bracket = String::new();
        let mut hit_opt_flag_section = false;
        let bytes = syn_rest.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() {
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx >= bytes.len() {
                break;
            }
            if bytes[idx] == b'[' {
                // Capture balanced [...] block
                let start = idx;
                let mut depth: usize = 1;
                idx += 1;
                while idx < bytes.len() && depth > 0 {
                    if bytes[idx] == b'[' {
                        depth += 1;
                    } else if bytes[idx] == b']' {
                        depth -= 1;
                    }
                    idx += 1;
                }
                let block = syn_rest[start..idx].trim();
                // Extract any `--flag` tokens inside this optional block
                for tok in block.split_whitespace() {
                    let clean =
                        tok.trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | ',' | ':'));
                    if let Some(flag_body) = clean.strip_prefix("--") {
                        let flag_name = flag_body
                            .split('=')
                            .next()
                            .unwrap_or(flag_body)
                            .trim_end_matches(',');
                        if !flag_name.is_empty()
                            && flag_name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                        {
                            opt_flags.insert(format!("--{flag_name}"));
                        }
                    }
                }
                let inner = block.trim_start_matches('[').trim_end_matches(']').trim();
                if inner == "GCLOUD_WIDE_FLAG ..." || inner == "GCLOUD_WIDE_FLAG" {
                    hit_opt_flag_section = true;
                } else if !hit_opt_flag_section
                    && !inner.contains("--")
                    && !inner.starts_with('-')
                    && !inner.is_empty()
                    && !inner.contains('=')
                {
                    // Optional positional like `[NAME ...]` or `[PATH ...]`
                    cur_bracket.clear();
                    cur_bracket.push_str(block);
                    req_tokens.push(cur_bracket.clone());
                } else {
                    hit_opt_flag_section = true;
                }
            } else {
                // Top-level (required) token or parenthesized required group `(...)`
                let start = idx;
                if bytes[idx] == b'(' {
                    let mut pdepth = 1usize;
                    idx += 1;
                    while idx < bytes.len() && pdepth > 0 {
                        if bytes[idx] == b'(' {
                            pdepth += 1;
                        } else if bytes[idx] == b')' {
                            pdepth -= 1;
                        }
                        idx += 1;
                    }
                } else {
                    let mut bdepth = 0usize;
                    while idx < bytes.len() && (bdepth > 0 || !bytes[idx].is_ascii_whitespace()) {
                        if bytes[idx] == b'[' {
                            if bdepth == 0 && idx > start && bytes[idx - 1] != b'=' {
                                break;
                            }
                            bdepth += 1;
                        } else if bytes[idx] == b']' && bdepth > 0 {
                            bdepth -= 1;
                        }
                        idx += 1;
                    }
                }
                let tok = syn_rest[start..idx].trim();
                if tok.is_empty() || tok == "|" || tok == ":" || tok == "GCLOUD_WIDE_FLAG" {
                    continue;
                }
                if tok.contains("--") {
                    let is_required_flag =
                        !hit_opt_flag_section && !tok.starts_with('[') && !tok.contains('(');
                    let is_required_concept_group =
                        !hit_opt_flag_section && tok.starts_with('(') && tok.ends_with(')');
                    if is_required_flag {
                        req_tokens.push(tok.trim_end_matches(',').to_string());
                    } else {
                        if is_required_concept_group {
                            req_tokens.push(tok.to_string());
                        }
                        for sub in tok.split_whitespace() {
                            let clean = sub
                                .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | ',' | ':'));
                            if let Some(flag_body) = clean.strip_prefix("--") {
                                let flag_name = flag_body
                                    .split('=')
                                    .next()
                                    .unwrap_or(flag_body)
                                    .trim_end_matches(',');
                                if !flag_name.is_empty()
                                    && flag_name.bytes().all(|b| {
                                        b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
                                    })
                                {
                                    opt_flags.insert(format!("--{flag_name}"));
                                }
                            }
                        }
                    }
                } else if !hit_opt_flag_section {
                    req_tokens.push(tok.to_string());
                }
            }
        }
    }
    // Merge track-specific flags from `native_cli_meta` or compiled `DeclarativeCommandSpec`
    // so non-GA tracks (e.g. `beta ai endpoints list -h`, `alpha resource-manager liens list -h`,
    // `beta emulators pubsub start -h`) include all track-available flags and list flags.
    let track_bit = track_to_bit(track);
    if let Some(nm) = native_cli_meta::lookup_native_meta(&token_refs_short) {
        if track != ReleaseTrack::Ga {
            opt_flags.clear();
            opt_flags.insert("--help".to_string());
        }
        for f in nm.flags {
            if (f.tracks & track_bit) != 0 {
                opt_flags.insert(format!("--{}", f.name));
            }
        }
        if (nm.list_flags & native_cli_meta::LF_FILTER) != 0 {
            opt_flags.insert("--filter".to_string());
        }
        if (nm.list_flags & native_cli_meta::LF_LIMIT) != 0 {
            opt_flags.insert("--limit".to_string());
        }
        if (nm.list_flags & native_cli_meta::LF_PAGE_SIZE) != 0 {
            opt_flags.insert("--page-size".to_string());
        }
        if (nm.list_flags & native_cli_meta::LF_SORT_BY) != 0 {
            opt_flags.insert("--sort-by".to_string());
        }
        if (nm.list_flags & native_cli_meta::LF_URI) != 0 {
            opt_flags.insert("--uri".to_string());
        }
    } else if let Some(entry) = reg.get_command(&key)
        && let Some(ref spec) = entry.declarative
    {
        // R28-S2-5: On non-GA tracks backed by a GA help archive page, clear GA-only scraped
        // optional flags when the compiled declarative spec knows this track's exact flags.
        if track != ReleaseTrack::Ga && (!spec.params.is_empty() || spec.tree_flags_validated) {
            opt_flags.clear();
            opt_flags.insert("--help".to_string());
        }
        let had_ga_reqs = !req_tokens.is_empty();
        for p in &spec.params {
            if !p.hidden && (p.release_tracks.is_empty() || p.release_tracks.contains(&track)) {
                if p.is_positional {
                    if !had_ga_reqs && p.required {
                        req_tokens.push(p.arg_name.to_uppercase().replace('-', "_"));
                    }
                } else if p.required {
                    if !had_ga_reqs {
                        req_tokens.push(format!(
                            "--{}={}",
                            p.arg_name,
                            p.arg_name.to_uppercase().replace('-', "_")
                        ));
                    }
                } else {
                    opt_flags.insert(format!("--{}", p.arg_name));
                }
            }
        }
        if let Some(rs) = spec
            .track_resource_inlines
            .get(&track)
            .cloned()
            .or_else(|| {
                spec.track_resource_refs
                    .get(&track)
                    .and_then(|r| reg.get_resource_spec(r))
            })
            .or_else(|| spec.resource_inline.clone())
            .or_else(|| {
                spec.resource_ref
                    .as_ref()
                    .and_then(|r| reg.get_resource_spec(r))
            })
        {
            for (idx, attr) in rs.attributes.iter().enumerate() {
                let is_leaf = rs
                    .leaf_attribute
                    .as_deref()
                    .map(|l| l == attr.attribute_name)
                    .unwrap_or(idx + 1 == rs.attributes.len());
                let fname = attr.attribute_name.replace('_', "-");
                if is_leaf {
                    if spec.resource_is_positional {
                        if !had_ga_reqs {
                            req_tokens.push(attr.attribute_name.to_uppercase());
                        }
                        continue;
                    }
                    if !spec.is_list
                        && attr.property.is_none()
                        && attr.default_value.is_none()
                        && fname != "project"
                        && !spec.removed_flags.contains(&fname)
                    {
                        if !had_ga_reqs {
                            req_tokens
                                .push(format!("--{fname}={}", attr.attribute_name.to_uppercase()));
                        }
                        continue;
                    }
                }
                if fname != "project" && !spec.removed_flags.contains(&fname) {
                    opt_flags.insert(format!("--{fname}"));
                }
            }
        }
        if spec.command_type.as_deref() != Some("WAIT")
            && (spec.async_collection.is_some()
                || spec.track_async_collections.contains_key(&track))
        {
            opt_flags.insert("--async".to_string());
        }
        if spec.is_list && !spec.disable_paging_flags {
            opt_flags.insert("--filter".to_string());
            opt_flags.insert("--limit".to_string());
            opt_flags.insert("--page-size".to_string());
            opt_flags.insert("--sort-by".to_string());
            if spec.response_id_field.is_some() {
                opt_flags.insert("--uri".to_string());
            }
        }
    }
    let req_part = if req_tokens.is_empty() {
        String::new()
    } else {
        format!(" {}", req_tokens.join(" "))
    };
    let flags_vec: Vec<String> = opt_flags.into_iter().collect();
    let mut out = format!("Usage: {full_cmd}{req_part} [optional flags]");
    out.push_str(&format_wrapped_choices(
        "  optional flags may be  ",
        &flags_vec,
    ));
    out.push_str(&format!(
        "\n\nFor detailed information on this command and its flags, run:\n  {full_cmd} --help\n"
    ));
    CommandOutput::ok(out)
}

fn strip_ansi_csi(s: &str) -> String {
    if !s.contains('\x1b') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if ('@'..='~').contains(&nc) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn render_help(cmd_tokens: &[String], track: ReleaseTrack) -> CommandOutput {
    render_help_with_universe(cmd_tokens, track, "googleapis.com")
}

fn prepend_universe_information_banner(
    out: CommandOutput,
    full_cmd: &str,
    universe_domain: &str,
) -> CommandOutput {
    if out.exit_code != 0 || universe_domain.is_empty() || universe_domain == "googleapis.com" {
        return out;
    }
    let para = wrap_help_paragraph(
        &format!(
            "{full_cmd} is supported in universe domain {universe_domain}; however, some of the values used in the help text may not be available. Command examples may not work as-is and may requires changes before execution."
        ),
        4,
        80,
    );
    let mut next = out;
    next.stdout = format!("INFORMATION\n{para}\n\n{}", next.stdout);
    next
}

fn wrap_help_paragraph(text: &str, indent: usize, width: usize) -> String {
    let pad = " ".repeat(indent);
    let mut out = String::new();
    let mut cur = pad.clone();
    let mut first = true;
    for word in text.split_whitespace() {
        if first {
            cur.push_str(word);
            first = false;
        } else if cur.len() + 1 + word.len() <= width {
            cur.push(' ');
            cur.push_str(word);
        } else {
            out.push_str(&cur);
            out.push('\n');
            cur = format!("{pad}{word}");
        }
    }
    out.push_str(&cur);
    out
}

fn render_help_with_universe(
    cmd_tokens: &[String],
    track: ReleaseTrack,
    universe_domain: &str,
) -> CommandOutput {
    let resolved = resolve_help_target(cmd_tokens, track);
    let cmd_tokens = resolved.as_slice();
    let key = cmd_tokens.join(" ");
    let reg = get_registry();
    if key == "__bare__" {
        return format_invalid_help_choice_output(cmd_tokens, track);
    }
    if let Some(err_out) = validate_help_track(reg, cmd_tokens, &key, track) {
        return err_out;
    }
    // Fast-path: return exact upstream help page from sharded zstd help archive (~0.3ms!).
    // For non-GA tracks (`beta`/`alpha`/`preview`) whose command also exists in the GA archive,
    // reuse the clean GA help text rewritten for the track instead of dumping raw Python docstrings.
    let archive_key = match track {
        ReleaseTrack::Ga => Some(key.clone()),
        ReleaseTrack::Alpha if key.is_empty() => Some("alpha".to_string()),
        ReleaseTrack::Beta if key.is_empty() => Some("beta".to_string()),
        _ if key.starts_with("topic ") => Some(key.clone()),
        _ => None,
    };
    let prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud beta",
        ReleaseTrack::Alpha => "gcloud alpha",
        ReleaseTrack::Preview => "gcloud preview",
    };
    let full_cmd = if key.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {key}")
    };
    if let Some(ak) = archive_key
        && let Some(page) = get_help_archive().get_page(&ak)
    {
        let clean = strip_ansi_csi(&page);
        return prepend_universe_information_banner(
            CommandOutput::ok(apply_console_bullets(clean)),
            &full_cmd,
            universe_domain,
        );
    }

    if track != ReleaseTrack::Ga
        && !key.is_empty()
        && let Some(ga_page) = get_help_archive().get_page(&key)
    {
        let clean = strip_ansi_csi(&ga_page);
        let ga_cmd = format!("gcloud {key}");
        let track_tag = match track {
            ReleaseTrack::Beta => "(BETA) ",
            ReleaseTrack::Alpha => "(ALPHA) ",
            ReleaseTrack::Preview => "(PREVIEW) ",
            ReleaseTrack::Ga => "",
        };
        // R28-S2-3 + R29-S2-4: Split off `NOTES` before rewriting `gcloud <key>` -> `gcloud <track> <key>`,
        // regenerate `NOTES` with true alternate public tracks, and wrap to 80 columns.
        let body_part = if let Some(notes_pos) = clean.rfind("\nNOTES\n") {
            &clean[..notes_pos]
        } else {
            clean.as_str()
        };
        let mut rewritten = body_part.replace(&ga_cmd, &full_cmd);
        if let Some(desc_pos) = rewritten.find("\nDESCRIPTION\n    ") {
            let insert_at = desc_pos + "\nDESCRIPTION\n    ".len();
            if !rewritten[insert_at..].starts_with(track_tag) {
                rewritten.insert_str(insert_at, track_tag);
            }
        }
        let track_note = match track {
            ReleaseTrack::Alpha => {
                "This command is currently in alpha and might change without notice. If this command fails with API permission errors despite specifying the correct project, you might be trying to access an API with an invitation-only early access allowlist."
            }
            ReleaseTrack::Beta => {
                "This command is currently in beta and might change without notice."
            }
            ReleaseTrack::Preview => {
                "This command is currently in preview and might change without notice."
            }
            ReleaseTrack::Ga => "",
        };
        let pub_tracks: Vec<ReleaseTrack> = reg
            .get_command(&key)
            .map(|e| e.public_tracks.clone())
            .or_else(|| reg.get_group(&key).map(|g| g.public_tracks.clone()))
            .unwrap_or_else(|| vec![ReleaseTrack::Ga, ReleaseTrack::Beta, ReleaseTrack::Alpha]);
        let mut alt_cmds: Vec<String> = Vec::new();
        for t in [ReleaseTrack::Ga, ReleaseTrack::Beta, ReleaseTrack::Alpha] {
            if t != track && pub_tracks.contains(&t) {
                let cmd_s = match t {
                    ReleaseTrack::Ga => format!("gcloud {key}"),
                    ReleaseTrack::Beta => format!("gcloud beta {key}"),
                    ReleaseTrack::Alpha => format!("gcloud alpha {key}"),
                    ReleaseTrack::Preview => continue,
                };
                alt_cmds.push(cmd_s);
            }
        }
        rewritten = rewritten.trim_end_matches('\n').to_string();
        rewritten.push_str("\n\nNOTES\n");
        let full_note = if alt_cmds.is_empty() {
            track_note.to_string()
        } else if alt_cmds.len() == 1 {
            format!("{track_note} This variant is also available:")
        } else {
            format!("{track_note} These variants are also available:")
        };
        rewritten.push_str(&wrap_help_paragraph(&full_note, 4, 80));
        rewritten.push('\n');
        if !alt_cmds.is_empty() {
            for ac in alt_cmds {
                rewritten.push_str(&format!("\n        $ {ac}\n"));
            }
            rewritten.push('\n');
        } else {
            rewritten.push('\n');
        }
        return prepend_universe_information_banner(
            CommandOutput::ok(apply_console_bullets(rewritten)),
            &full_cmd,
            universe_domain,
        );
    }

    if let Some(entry) = reg.get_command(&key) {
        let is_list = entry
            .declarative
            .as_ref()
            .map(|s| s.is_list)
            .unwrap_or_else(|| cmd_tokens.last().map(|s| s.as_str()) == Some("list"));
        let mut out = format!("NAME\n    {full_cmd}");
        if !entry.brief.is_empty() {
            let clean_brief = entry
                .brief
                .replace("\\ *{command}*", &full_cmd)
                .replace("{command}", &full_cmd)
                .replace("{0}", "resources");
            out.push_str(&format!(" - {clean_brief}"));
        }
        out.push_str("\n\nSYNOPSIS\n    ");
        out.push_str(&full_cmd);
        if let Some(spec) = &entry.declarative
            && let Some(rs) = spec
                .track_resource_inlines
                .get(&track)
                .cloned()
                .or_else(|| {
                    spec.track_resource_refs
                        .get(&track)
                        .and_then(|r| reg.get_resource_spec(r))
                })
                .or_else(|| spec.resource_inline.clone())
                .or_else(|| {
                    spec.resource_ref
                        .as_deref()
                        .and_then(|r| reg.get_resource_spec(r))
                })
        {
            for (idx, attr) in rs.attributes.iter().enumerate() {
                let is_leaf = rs
                    .leaf_attribute
                    .as_deref()
                    .map(|l| l == attr.attribute_name)
                    .unwrap_or(idx + 1 == rs.attributes.len());
                let fname = attr.attribute_name.replace('_', "-");
                let up = attr.attribute_name.to_uppercase();
                if is_leaf && spec.resource_is_positional {
                    out.push_str(&format!(" {up}"));
                } else if fname != "project" && !spec.removed_flags.contains(&fname) {
                    out.push_str(&format!(" [--{fname}={up}]"));
                }
            }
        }
        if is_list {
            out.push_str(
                " [--filter=EXPRESSION] [--limit=LIMIT]\n        [--page-size=PAGE_SIZE] [--sort-by=[FIELD,...]] [--uri]\n        [GCLOUD_WIDE_FLAG ...]\n\n",
            );
        } else {
            if let Some(spec) = &entry.declarative {
                let track_params: Vec<&gcloud_registry::DeclarativeParam> = spec
                    .params
                    .iter()
                    .filter(|p| {
                        !p.hidden
                            && (p.release_tracks.is_empty() || p.release_tracks.contains(&track))
                    })
                    .collect();
                for p in track_params.iter().filter(|p| p.is_positional) {
                    let up = p.arg_name.to_uppercase().replace('-', "_");
                    if p.required {
                        out.push_str(&format!(" {up}"));
                    } else {
                        out.push_str(&format!(" [{up}]"));
                    }
                }
                for p in track_params
                    .iter()
                    .filter(|p| !p.is_positional && p.required)
                {
                    out.push_str(&format!(
                        " --{}={}",
                        p.arg_name,
                        p.arg_name.to_uppercase().replace('-', "_")
                    ));
                }
                if spec.command_type.as_deref() != Some("WAIT")
                    && (spec.async_collection.is_some()
                        || spec.track_async_collections.contains_key(&track))
                {
                    out.push_str(" [--async]");
                }
            }
            out.push_str(" [GCLOUD_WIDE_FLAG ...]\n\n");
        }

        if !entry.description.is_empty() {
            let norm = entry.description.replace("{command}", &full_cmd);
            out.push_str("DESCRIPTION\n");
            out.push_str(&wrap_indented(&norm, 4, 78));
            out.push('\n');
        }
        if !entry.examples.is_empty() {
            let norm = entry.examples.replace("{command}", &full_cmd);
            out.push_str("EXAMPLES\n");
            out.push_str(&wrap_indented(&norm, 4, 78));
            out.push('\n');
        }
        if let Some(spec) = &entry.declarative {
            let track_params: Vec<&gcloud_registry::DeclarativeParam> = spec
                .params
                .iter()
                .filter(|p| {
                    !p.hidden && (p.release_tracks.is_empty() || p.release_tracks.contains(&track))
                })
                .collect();
            let pos_params: Vec<&gcloud_registry::DeclarativeParam> = track_params
                .iter()
                .copied()
                .filter(|p| p.is_positional)
                .collect();
            let flag_params: Vec<&gcloud_registry::DeclarativeParam> = track_params
                .iter()
                .copied()
                .filter(|p| !p.is_positional)
                .collect();
            if !pos_params.is_empty() {
                out.push_str("POSITIONAL ARGUMENTS\n");
                for p in &pos_params {
                    let up = p.arg_name.to_uppercase().replace('-', "_");
                    out.push_str(&format!("     {up}\n"));
                    if !p.help_text.is_empty() {
                        let norm = p.help_text.replace("{command}", &full_cmd);
                        out.push_str(&wrap_indented(&norm, 8, 78));
                    }
                    out.push('\n');
                }
            }
            let has_async = spec.command_type.as_deref() != Some("WAIT")
                && (spec.async_collection.is_some()
                    || spec.track_async_collections.contains_key(&track));
            if !flag_params.is_empty() || has_async {
                out.push_str("FLAGS\n");
                if has_async {
                    out.push_str("     --async\n        Return immediately, without waiting for the operation in progress to complete.\n\n");
                }
                for p in &flag_params {
                    let req = if p.required { " (REQUIRED)" } else { "" };
                    out.push_str(&format!("     --{}{}\n", p.arg_name, req));
                    if !p.help_text.is_empty() {
                        let norm = p.help_text.replace("{command}", &full_cmd);
                        out.push_str(&wrap_indented(&norm, 8, 78));
                    }
                    out.push('\n');
                }
            }
        }
        if is_list {
            out.push_str(LIST_COMMAND_FLAGS_SECTION);
            out.push('\n');
        }
        out.push_str(GCLOUD_WIDE_FLAGS_SECTION);

        let alt_tracks: Vec<&str> = [
            ReleaseTrack::Ga,
            ReleaseTrack::Alpha,
            ReleaseTrack::Beta,
            ReleaseTrack::Preview,
        ]
        .into_iter()
        .filter(|t| *t != track && entry.public_tracks.contains(t))
        .map(|t| match t {
            ReleaseTrack::Ga => "",
            ReleaseTrack::Alpha => "alpha",
            ReleaseTrack::Beta => "beta",
            ReleaseTrack::Preview => "preview",
        })
        .collect();
        if !alt_tracks.is_empty() {
            out.push_str("\nNOTES\n    These variants are also available:\n");
            for t in alt_tracks {
                if t.is_empty() {
                    out.push_str(&format!("\n        $ gcloud {key}\n"));
                } else {
                    out.push_str(&format!("\n        $ gcloud {t} {key}\n"));
                }
            }
        }
        return CommandOutput::ok(out);
    }

    if let Some(group) = reg.get_group(&key) {
        let title = if key.is_empty() {
            format!("{prefix} - manage Google Cloud Platform resources and developer workflow")
        } else if !group.brief.is_empty() {
            format!("{full_cmd} - {}", group.brief)
        } else {
            full_cmd.clone()
        };
        let mut out = format!(
            "NAME\n    {title}\n\nSYNOPSIS\n    {full_cmd} GROUP | COMMAND [GCLOUD_WIDE_FLAG ...]\n\n"
        );
        let (subgroups, subcommands) = filter_track_group_children(reg, &key, &group, track);
        if !subgroups.is_empty() {
            out.push_str("GROUPS\n    GROUP is one of the following:\n\n");
            for g in &subgroups {
                out.push_str(&format!("     {g}\n"));
                let sub_key = if key.is_empty() {
                    g.clone()
                } else {
                    format!("{key} {g}")
                };
                if let Some(sub_g) = reg.get_group(&sub_key)
                    && !sub_g.brief.is_empty()
                {
                    out.push_str(&format!("        {}\n", sub_g.brief));
                }
                out.push('\n');
            }
        }
        if !subcommands.is_empty() {
            out.push_str("COMMANDS\n    COMMAND is one of the following:\n\n");
            for c in &subcommands {
                out.push_str(&format!("     {c}\n"));
                let sub_key = if key.is_empty() {
                    c.clone()
                } else {
                    format!("{key} {c}")
                };
                if let Some(sub_c) = reg.get_command(&sub_key)
                    && !sub_c.brief.is_empty()
                {
                    out.push_str(&format!("        {}\n", sub_c.brief));
                }
                out.push('\n');
            }
        }
        out.push_str(GCLOUD_WIDE_FLAGS_SECTION);
        return CommandOutput::ok(out);
    }

    if !key.is_empty() {
        return format_invalid_help_choice_output(cmd_tokens, track);
    }
    CommandOutput::ok(format!("No help available for `{full_cmd}`.\n"))
}

fn search_help_terms(terms: &[String]) -> CommandOutput {
    let reg = get_registry();
    let needles: Vec<String> = terms.iter().map(|t| t.to_ascii_lowercase()).collect();
    let mut matches: Vec<String> = Vec::new();
    for top in reg.index.cmd_shards.keys() {
        for k in reg.list_shard_commands(top) {
            let kl = k.to_ascii_lowercase();
            if needles.iter().all(|n| kl.contains(n)) {
                matches.push(format!("gcloud {k}"));
                if matches.len() >= 30 {
                    break;
                }
            }
        }
        if matches.len() >= 30 {
            break;
        }
    }
    if matches.is_empty() {
        return CommandOutput::with_stderr(String::new(), "Listed 0 items.\n".into());
    }
    let mut out = String::from("COMMAND\n");
    for m in matches {
        out.push_str(&m);
        out.push('\n');
    }
    CommandOutput::ok(out)
}
