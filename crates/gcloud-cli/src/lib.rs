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
            if !out.stdout.is_empty() {
                let _ = std::io::stdout().write_all(out.stdout.as_bytes());
            }
            if !out.stderr.is_empty() {
                let _ = std::io::stderr().write_all(out.stderr.as_bytes());
            }
            out.exit_code
        }
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "{err}");
            err.exit_code()
        }
    }
}

fn execute_args(raw: &[String]) -> gcloud_core::Result<CommandOutput> {
    // Expand --flags-file if present
    let expanded = expand_flags_files(raw)?;
    let (global_flags, track, cmd_tokens, cmd_args) = parse_argv(&expanded)?;
    let suppress_output = global_flags.user_output_enabled == Some(false);
    let mut out = execute_parsed(global_flags, track, cmd_tokens, cmd_args)?;
    if suppress_output {
        out.stdout.clear();
        out.stderr.clear();
    }
    Ok(out)
}

fn execute_parsed(
    global_flags: GlobalFlags,
    track: ReleaseTrack,
    cmd_tokens: Vec<String>,
    cmd_args: ParsedCmdArgs,
) -> gcloud_core::Result<CommandOutput> {
    if global_flags.version && cmd_tokens.is_empty() {
        let ctx = RuntimeContext::new(global_flags, "gcloud.version".into());
        return gcloud_commands::meta::cmd_version(&ctx);
    }

    if global_flags.short_help {
        return Ok(render_short_help(&cmd_tokens, track));
    }
    if global_flags.help {
        return Ok(render_help(&cmd_tokens, track));
    }
    if cmd_tokens.is_empty() {
        // Bare `gcloud` (no args) exits 2 with exact upstream stderr listing.
        if track == ReleaseTrack::Ga
            && let Some(bare) = get_help_archive().get_page("__bare__")
        {
            return Ok(CommandOutput {
                stdout: String::new(),
                stderr: bare,
                exit_code: 2,
            });
        }
        let help = render_help(&cmd_tokens, track);
        return Ok(CommandOutput {
            stdout: String::new(),
            stderr: format!(
                "ERROR: (gcloud) Command name argument expected.\n\n{}",
                help.stdout
            ),
            exit_code: 2,
        });
    }
    if cmd_tokens.first().map(|s| s.as_str()) == Some("topic") {
        let key = cmd_tokens.join(" ");
        if let Some(page) = get_help_archive().get_page(&key) {
            return Ok(CommandOutput::ok(apply_console_bullets(page)));
        }
    }
    if cmd_tokens.first().map(|s| s.as_str()) == Some("help") {
        let mut rest = &cmd_tokens[1..];
        let mut help_track = track;
        if help_track == ReleaseTrack::Ga
            && let Some(first) = rest.first().map(|s| s.as_str())
        {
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
        validate_native_flags(&effective_dot, &token_refs[..native_len], &full_args)?;
        if let Some(out) = dispatch_native(&ctx, &token_refs[..native_len], &full_args)? {
            return Ok(out);
        }
    }

    // Fallback: load compiled SDK registry (all 7,919 commands, 3,373 declarative YAML, 210 APIs)
    let reg = get_registry();

    // Find longest prefix matching a command in the sharded registry (~0.1ms!)
    for split in (1..=token_refs.len()).rev() {
        let candidate = token_refs[..split].join(" ");
        if let Some(entry) = reg.get_command(&candidate)
            && (entry.release_tracks.contains(&track) || track != ReleaseTrack::Ga)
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
                validate_declarative_flags(&effective_dot, spec, reg, &full_args)?;
                let stdout = execute_declarative(&ctx, reg, spec, &full_args)?;
                let is_list = token_refs.get(split - 1).copied() == Some("list");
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
                return Err(GcloudError::CommandError {
                    command: dot_path,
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
    if let Some(group) = reg.get_group(&full_key) {
        if track == ReleaseTrack::Ga && !group.release_tracks.contains(&ReleaseTrack::Ga) {
            let alt = format_alternate_tracks(&cmd_tokens, &group.release_tracks);
            let parent = if token_refs.len() > 1 {
                format!("gcloud.{}", token_refs[..token_refs.len() - 1].join("."))
            } else {
                "gcloud".to_string()
            };
            let leaf = token_refs.last().copied().unwrap_or("");
            return Err(GcloudError::InvalidChoice {
                command: parent,
                choice: leaf.to_string(),
                detail: alt,
            });
        }
        return Ok(CommandOutput {
            stdout: String::new(),
            stderr: format_missing_subcommand_error(reg, &dot_path, &full_key, &group),
            exit_code: 2,
        });
    }

    // Check if this command exists in another release track (alpha/beta/preview)
    for split in (1..=token_refs.len()).rev() {
        let candidate = token_refs[..split].join(" ");
        if let Some(entry) = reg.get_command(&candidate)
            && track == ReleaseTrack::Ga
            && !entry.release_tracks.contains(&ReleaseTrack::Ga)
        {
            let parent = if split > 1 {
                format!("gcloud.{}", token_refs[..split - 1].join("."))
            } else {
                "gcloud".to_string()
            };
            let leaf = token_refs[split - 1];
            let alt = format_alternate_tracks(&cmd_tokens[..split], &entry.release_tracks);
            return Err(GcloudError::InvalidChoice {
                command: parent,
                choice: leaf.to_string(),
                detail: alt,
            });
        }
    }

    // Build authentic Usage block for invalid choice (exit code 2)
    let parent_key = if token_refs.len() > 1 {
        token_refs[..token_refs.len() - 1].join(" ")
    } else {
        String::new()
    };
    let parent_dot = if parent_key.is_empty() {
        "gcloud".to_string()
    } else {
        format!("gcloud.{}", parent_key.replace(' ', "."))
    };
    let bad_choice = token_refs.last().copied().unwrap_or("");
    let usage = format_invalid_choice_usage(reg, &parent_key);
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
        &["topic", "formats"],
        &["topic", "filters"],
        &["topic", "projections"],
        &["topic", "configurations"],
        &["topic", "escaping"],
        &["topic"],
        &["config", "configurations", "list"],
        &["config", "configurations", "create"],
        &["config", "configurations", "activate"],
        &["config", "configurations", "describe"],
        &["config", "configurations", "delete"],
        &["config", "configurations", "rename"],
        &["config", "list"],
        &["config", "get"],
        &["config", "get-value"],
        &["config", "set"],
        &["config", "unset"],
        &["auth", "application-default", "print-access-token"],
        &["auth", "list"],
        &["auth", "print-access-token"],
        &["auth", "activate-service-account"],
        &["auth", "configure-docker"],
        &["auth", "revoke"],
        &["components", "repositories", "list"],
        &["components", "install-links"],
        &["components", "list"],
        &["components", "install"],
        &["components", "remove"],
        &["components", "update"],
        &["emulators", "pubsub", "env-init"],
        &["emulators", "pubsub", "start"],
        &["emulators", "firestore", "env-init"],
        &["emulators", "firestore", "start"],
        &["emulators", "datastore", "env-init"],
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
        &["spanner", "databases", "list"],
        &["spanner", "databases", "describe"],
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
        &["ai", "datasets", "list"],
        &["ai", "custom-jobs", "list"],
        &["asset", "search-all-resources"],
        &["org-policies", "list"],
        &["privateca", "pools", "list"],
        &["endpoints", "services", "list"],
        &["api-gateway", "apis", "list"],
    ];

    for pat in NATIVE_PATHS {
        if tokens.len() >= pat.len() && &tokens[..pat.len()] == *pat {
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

fn validate_native_flags(
    dot_path: &str,
    cmd: &[&str],
    args: &ParsedCmdArgs,
) -> gcloud_core::Result<()> {
    if args.flags.is_empty() {
        return Ok(());
    }
    let allowed: &[&str] = match cmd {
        ["info"] => &["run-diagnostics", "show-log"],
        ["config", "list"] => &["all"],
        ["config", "configurations", "create"] => &["activate", "no-activate"],
        ["auth", "activate-service-account"] => &["key-file"],
        ["auth", "revoke"] => &["all"],
        ["components", "list"] => &["only-local-state", "show-platform", "show-versions"],
        ["components", "install-links"] => &["dir"],
        ["emulators", _, "env-init" | "start"] => &["host-port", "data-dir"],
        ["projects", "create"] => &["name", "organization", "folder", "labels", "set-as-default"],
        ["resource-manager", "folders", "list"] => &["organization", "folder"],
        ["compute", "instances", "list"] => &["zones", "zone", "regexp"],
        [
            "compute",
            "instances",
            "describe" | "start" | "stop" | "reset" | "delete",
        ] => &["zone"],
        ["compute", "disks", "list"] => &["zones", "zone", "regions", "region", "regexp"],
        ["compute", "disks", "describe"] => &["zone", "region"],
        ["compute", "networks", "subnets", "list"] => &["regions", "region", "network", "regexp"],
        ["compute", "addresses", "list"] => &["regions", "region", "global", "regexp"],
        ["compute", "routers", "list"] => &["regions", "region", "regexp"],
        ["compute", "machine-types", "list"] => &["zones", "zone", "regexp"],
        [
            "compute",
            "zones" | "regions" | "networks" | "firewall-rules" | "operations",
            "list",
        ] => &["regexp"],
        ["storage", "buckets", "create"] => &[
            "location",
            "default-storage-class",
            "uniform-bucket-level-access",
            "public-access-prevention",
        ],
        ["storage", "rm"] => &["recursive", "all-versions", "continue-on-error"],
        ["storage", "ls"] => &[
            "recursive",
            "all-versions",
            "full",
            "long",
            "readable-sizes",
        ],
        ["iam", "service-accounts", "create"] => &["display-name", "description"],
        ["iam", "service-accounts", "keys", "list"] => {
            &["iam-account", "managed-by", "created-before"]
        }
        ["iam", "roles", "list"] => &["organization", "show-deleted"],
        ["services", "list"] => &["enabled", "available"],
        ["billing", "projects", "list"] => &["billing-account"],
        ["run", "services", "list" | "describe"] | ["run", "jobs", "list"] => {
            &["region", "platform", "namespace"]
        }
        [
            "container",
            "clusters",
            "list" | "describe" | "get-credentials",
        ] => &["zone", "region", "location", "internal-ip"],
        ["pubsub", "topics", "publish"] => &["message", "attribute", "ordering-key"],
        ["secrets", "versions", "access"] => &["secret"],
        ["logging", "read"] => &[
            "order",
            "freshness",
            "resource-names",
            "organization",
            "folder",
        ],
        ["dns", "record-sets", "list"] => &["zone", "name", "type"],
        ["kms", "keyrings", "list"] => &["location"],
        ["kms", "keys", "list"] => &["location", "keyring"],
        ["sql", "instances", "list"] => &[
            "show-edition",
            "show-sql-network-architecture",
            "show-transactional-log-storage-state",
        ],
        ["sql", "databases", "list"] => &["instance"],
        ["artifacts", "repositories", "list" | "describe"] => &["location"],
        ["builds", "list" | "describe"] => &["region", "ongoing"],
        ["functions", "list" | "describe"] => &["region", "regions", "gen2", "v2"],
        ["spanner", "databases", "list" | "describe"] => &["instance"],
        ["bigtable", "clusters", "list"] => &["instances", "instance"],
        ["firestore", "databases", "describe"] => &["database"],
        ["alloydb", "clusters", "list" | "describe"] => &["region"],
        ["alloydb", "instances", "list"] => &["region", "cluster"],
        ["dataproc", "clusters" | "jobs", "list" | "describe"] => &["region", "cluster"],
        ["dataflow", "jobs", "list" | "show" | "describe"] => &["region", "status", "full"],
        ["composer", "environments", "list" | "describe"] => &["locations", "location"],
        [
            "scheduler",
            "jobs",
            "list" | "describe" | "pause" | "resume",
        ] => &["location"],
        ["tasks", "queues", "list" | "describe"] => &["location"],
        ["deploy", "delivery-pipelines" | "targets", "list"] => &["region"],
        ["eventarc", "triggers" | "channels", "list"] => &["location"],
        ["redis", "instances", "list" | "describe"] => &["region"],
        ["memcache", "instances", "list"] => &["region"],
        ["filestore", "instances", "list" | "describe"] => &["location", "zone", "region"],
        [
            "ai",
            "models" | "endpoints" | "datasets" | "custom-jobs",
            "list",
        ] => &["region"],
        ["asset", "search-all-resources"] => &["scope", "asset-types", "query"],
        ["org-policies", "list"] => &["organization", "folder", "show-unset"],
        ["privateca", "pools", "list"] => &["location"],
        _ => &[],
    };

    let mut unknown = Vec::new();
    for flag in args.flags.keys() {
        if !allowed.contains(&flag.as_str()) {
            unknown.push(format!("--{flag}"));
        }
    }
    if !unknown.is_empty() {
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: unknown.join(" "),
        });
    }
    Ok(())
}

fn validate_declarative_flags(
    dot_path: &str,
    spec: &gcloud_registry::DeclarativeCommandSpec,
    reg: &ShardedRegistryView<'_>,
    args: &ParsedCmdArgs,
) -> gcloud_core::Result<()> {
    if args.flags.is_empty() {
        return Ok(());
    }
    let mut allowed: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    allowed.insert("async".into());
    for p in &spec.params {
        let norm = p.arg_name.trim_start_matches('-').to_string();
        allowed.insert(norm.clone());
        allowed.insert(format!("no-{norm}"));
    }
    let res_spec = spec.resource_inline.clone().or_else(|| {
        spec.resource_ref
            .as_deref()
            .and_then(|r| reg.get_resource_spec(r))
    });
    if let Some(rs) = res_spec {
        for a in &rs.attributes {
            allowed.insert(a.attribute_name.replace('_', "-"));
        }
    }

    let mut unknown = Vec::new();
    for flag in args.flags.keys() {
        if !allowed.contains(flag.as_str()) {
            unknown.push(format!("--{flag}"));
        }
    }
    if !unknown.is_empty() {
        return Err(GcloudError::UnrecognizedArguments {
            command: dot_path.to_string(),
            args: unknown.join(" "),
        });
    }
    Ok(())
}

fn expand_flags_files(raw: &[String]) -> gcloud_core::Result<Vec<String>> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let tok = &raw[i];
        let fpath = if let Some(p) = tok.strip_prefix("--flags-file=") {
            Some(p.to_string())
        } else if tok == "--flags-file" && i + 1 < raw.len() {
            i += 1;
            Some(raw[i].clone())
        } else {
            None
        };
        if let Some(p) = fpath {
            let content = std::fs::read_to_string(&p)?;
            if let Ok(doc) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&content)
                && let Some(map) = doc.as_mapping()
            {
                for (k, v) in map {
                    if let Some(ks) = k.as_str() {
                        if let Some(vs) = v.as_str() {
                            out.push(format!("{ks}={vs}"));
                        } else if let Some(b) = v.as_bool() {
                            if b {
                                out.push(ks.to_string());
                            }
                        } else if let Some(n) = v.as_i64() {
                            out.push(format!("{ks}={n}"));
                        }
                    }
                }
            }
        } else {
            out.push(tok.clone());
        }
        i += 1;
    }
    Ok(out)
}

fn parse_argv(
    args: &[String],
) -> gcloud_core::Result<(GlobalFlags, ReleaseTrack, Vec<String>, ParsedCmdArgs)> {
    let mut global = GlobalFlags::default();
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
            i += 1;
            continue;
        }

        if tok == "-h" {
            global.short_help = true;
            i += 1;
            continue;
        }
        if tok == "--help" {
            global.help = true;
            i += 1;
            continue;
        }
        if tok == "-v" || tok == "--version" {
            global.version = true;
            i += 1;
            continue;
        }
        if tok == "-q" || tok == "--quiet" {
            global.quiet = true;
            i += 1;
            continue;
        }
        if tok == "--uri" {
            global.uri = true;
            i += 1;
            continue;
        }
        if tok == "--log-http" {
            global.log_http = true;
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

            // Global value flags
            match name {
                "project" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.project = Some(v);
                    i += 1;
                    continue;
                }
                "account" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.account = Some(v);
                    i += 1;
                    continue;
                }
                "billing-project" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.billing_project = Some(v);
                    i += 1;
                    continue;
                }
                "configuration" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.configuration = Some(v);
                    i += 1;
                    continue;
                }
                "impersonate-service-account" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.impersonate_service_account = Some(v);
                    i += 1;
                    continue;
                }
                "format" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.format = Some(v);
                    i += 1;
                    continue;
                }
                "filter" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.filter = Some(v);
                    i += 1;
                    continue;
                }
                "flatten" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    for part in v.split(',') {
                        if !part.is_empty() {
                            global.flatten.push(part.to_string());
                        }
                    }
                    i += 1;
                    continue;
                }
                "sort-by" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    for part in v.split(',') {
                        if !part.is_empty() {
                            global.sort_by.push(part.to_string());
                        }
                    }
                    i += 1;
                    continue;
                }
                "limit" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.limit = v.parse().ok();
                    i += 1;
                    continue;
                }
                "page-size" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.page_size = v.parse().ok();
                    i += 1;
                    continue;
                }
                "verbosity" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.verbosity = Some(v);
                    i += 1;
                    continue;
                }
                "trace-token" => {
                    let v = take_flag_val(name, inline_val, args, &mut i)?;
                    global.trace_token = Some(v);
                    i += 1;
                    continue;
                }
                _ => {
                    // Command-specific flag
                    let val = if let Some(v) = inline_val {
                        v
                    } else if is_known_bool_flag(name) {
                        "true".to_string()
                    } else if i + 1 < args.len() && !args[i + 1].starts_with('-') {
                        i += 1;
                        args[i].clone()
                    } else {
                        "true".to_string()
                    };
                    cmd_args
                        .flags
                        .entry(name.to_string())
                        .or_default()
                        .push(val);
                    i += 1;
                    continue;
                }
            }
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

    Ok((global, track, cmd_tokens, cmd_args))
}

fn take_flag_val(
    name: &str,
    inline: Option<String>,
    args: &[String],
    i: &mut usize,
) -> gcloud_core::Result<String> {
    if let Some(v) = inline {
        return Ok(v);
    }
    if *i + 1 < args.len() {
        *i += 1;
        return Ok(args[*i].clone());
    }
    Err(GcloudError::InvalidArgument {
        command: "gcloud".into(),
        flag: format!("--{name}"),
        message: "expected one argument".into(),
    })
}

fn is_known_bool_flag(name: &str) -> bool {
    matches!(
        name,
        "all"
            | "no-activate"
            | "available"
            | "enabled"
            | "async"
            | "show-log"
            | "recursive"
            | "force"
    )
}

fn format_alternate_tracks(tokens: &[String], tracks: &[ReleaseTrack]) -> String {
    let mut lines = Vec::new();
    for t in [
        ReleaseTrack::Alpha,
        ReleaseTrack::Beta,
        ReleaseTrack::Preview,
    ] {
        if tracks.contains(&t) {
            let tname = match t {
                ReleaseTrack::Alpha => "alpha",
                ReleaseTrack::Beta => "beta",
                ReleaseTrack::Preview => "preview",
                ReleaseTrack::Ga => continue,
            };
            lines.push(format!("  gcloud {tname} {}", tokens.join(" ")));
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
    group: &gcloud_registry::GroupEntry,
) -> String {
    let cmd_str = format!("gcloud {group_key}");
    let mut out = format!("ERROR: ({dot_path}) Command name argument expected.\n");

    let subgroups: &[String] = if !group.public_ga_subgroups.is_empty() {
        &group.public_ga_subgroups
    } else {
        &group.subgroups
    };
    let subcommands: &[String] = if !group.public_ga_subcommands.is_empty() {
        &group.public_ga_subcommands
    } else {
        &group.subcommands
    };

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

fn format_invalid_choice_usage(reg: &ShardedRegistryView<'_>, parent_key: &str) -> String {
    if !parent_key.is_empty() {
        let cmd_str = format!("gcloud {parent_key}");
        let mut children: Vec<String> = Vec::new();
        if let Some(g) = reg.get_group(parent_key) {
            if !g.public_ga_subgroups.is_empty() || !g.public_ga_subcommands.is_empty() {
                children.extend(g.public_ga_subgroups);
                children.extend(g.public_ga_subcommands);
            } else {
                children.extend(g.subgroups);
                children.extend(g.subcommands);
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
        "gcloud".to_string()
    } else {
        format!("gcloud {parent_key}")
    };
    let mut out = format!("\nUsage: {cmd_str} [optional flags] <group | command>");
    if let Some(g) = reg.get_group(parent_key) {
        let raw_subgroups = if !g.public_ga_subgroups.is_empty() {
            &g.public_ga_subgroups
        } else {
            &g.subgroups
        };
        let subgroups: Vec<String> = raw_subgroups
            .iter()
            .filter(|s| !(parent_key.is_empty() && s.as_str() == "preview"))
            .cloned()
            .collect();
        let subcommands = if !g.public_ga_subcommands.is_empty() {
            &g.public_ga_subcommands
        } else {
            &g.subcommands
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
                subcommands,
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

fn render_short_help(cmd_tokens: &[String], track: ReleaseTrack) -> CommandOutput {
    let reg = get_registry();
    let key = cmd_tokens.join(" ");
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
        let raw_subgroups = if !g.public_ga_subgroups.is_empty() {
            &g.public_ga_subgroups
        } else {
            &g.subgroups
        };
        let subgroups: Vec<String> = raw_subgroups
            .iter()
            .filter(|s| !(key.is_empty() && s.as_str() == "preview"))
            .cloned()
            .collect();
        let subcommands = if !g.public_ga_subcommands.is_empty() {
            &g.public_ga_subcommands
        } else {
            &g.subcommands
        };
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
                subcommands,
            ));
        }
        out.push_str(&format!(
            "\n\nFor detailed information on this command and its flags, run:\n  {full_cmd} --help\n"
        ));
        return CommandOutput::ok(out);
    }

    // Command short help: extract optional flags & required args directly from the exact SYNOPSIS
    // in `ShardedHelpView` so all 7,616 commands render exact upstream `-h` usage.
    let archive_key = match track {
        ReleaseTrack::Ga => Some(key.clone()),
        _ => None,
    };
    let mut opt_flags: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    opt_flags.insert("--help".to_string());
    let mut req_tokens: Vec<String> = Vec::new();
    if let Some(ak) = archive_key
        && let Some(page) = get_help_archive().get_page(&ak)
        && let Some(syn_start) = page.find("SYNOPSIS\n")
    {
        let after = &page[syn_start + "SYNOPSIS\n".len()..];
        let syn_end = after.find("\n\n").unwrap_or(after.len());
        let syn_text = after[..syn_end].replace('\n', " ");
        let syn_rest = syn_text
            .trim()
            .strip_prefix(&full_cmd)
            .unwrap_or(&syn_text)
            .trim();
        for tok in syn_rest.split_whitespace() {
            let clean = tok.trim_matches(|c| c == '[' || c == ']' || c == '(' || c == ')');
            if clean == "GCLOUD_WIDE_FLAG" || clean == "..." || clean.is_empty() {
                continue;
            }
            if let Some(flag_body) = clean.strip_prefix("--") {
                let flag_name = flag_body.split('=').next().unwrap_or(flag_body);
                if !flag_name.is_empty() {
                    opt_flags.insert(format!("--{flag_name}"));
                }
            } else if !tok.starts_with('[') && !tok.starts_with('-') {
                req_tokens.push(tok.to_string());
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

fn render_help(cmd_tokens: &[String], track: ReleaseTrack) -> CommandOutput {
    let key = cmd_tokens.join(" ");
    // Fast-path: return exact upstream help page from sharded zstd help archive (~0.3ms!)
    let archive_key = match track {
        ReleaseTrack::Ga => Some(key.clone()),
        ReleaseTrack::Alpha if key.is_empty() => Some("alpha".to_string()),
        ReleaseTrack::Beta if key.is_empty() => Some("beta".to_string()),
        _ => None,
    };
    if let Some(ak) = archive_key
        && let Some(page) = get_help_archive().get_page(&ak)
    {
        return CommandOutput::ok(apply_console_bullets(page));
    }

    let reg = get_registry();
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

    if let Some(entry) = reg.get_command(&key) {
        let is_list = cmd_tokens.last().map(|s| s.as_str()) == Some("list");
        let mut out = format!("NAME\n    {full_cmd}");
        if !entry.brief.is_empty() {
            out.push_str(&format!(" - {}", entry.brief.to_lowercase()));
        }
        out.push_str("\n\nSYNOPSIS\n    ");
        out.push_str(&full_cmd);
        if is_list {
            out.push_str(
                " [--filter=EXPRESSION] [--limit=LIMIT]\n        [--page-size=PAGE_SIZE] [--sort-by=[FIELD,...]] [--uri]\n        [GCLOUD_WIDE_FLAG ...]\n\n",
            );
        } else {
            if let Some(spec) = &entry.declarative {
                for p in &spec.params {
                    if p.required {
                        out.push_str(&format!(
                            " --{}={}",
                            p.arg_name,
                            p.arg_name.to_uppercase().replace('-', "_")
                        ));
                    }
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
        if let Some(spec) = &entry.declarative
            && !spec.params.is_empty()
        {
            out.push_str("FLAGS\n");
            for p in &spec.params {
                let req = if p.required { " (REQUIRED)" } else { "" };
                out.push_str(&format!("     --{}{}\n", p.arg_name, req));
                if !p.help_text.is_empty() {
                    let norm = p.help_text.replace("{command}", &full_cmd);
                    out.push_str(&wrap_indented(&norm, 8, 78));
                }
                out.push('\n');
            }
        }
        if is_list {
            out.push_str(LIST_COMMAND_FLAGS_SECTION);
            out.push('\n');
        }
        out.push_str(GCLOUD_WIDE_FLAGS_SECTION);

        let alt_tracks: Vec<&str> = [
            ReleaseTrack::Alpha,
            ReleaseTrack::Beta,
            ReleaseTrack::Preview,
        ]
        .into_iter()
        .filter(|t| *t != track && entry.release_tracks.contains(t))
        .map(|t| match t {
            ReleaseTrack::Alpha => "alpha",
            ReleaseTrack::Beta => "beta",
            ReleaseTrack::Preview => "preview",
            ReleaseTrack::Ga => "",
        })
        .collect();
        if !alt_tracks.is_empty() {
            out.push_str("\nNOTES\n    These variants are also available:\n");
            for t in alt_tracks {
                out.push_str(&format!("\n        $ gcloud {t} {key}\n"));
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
        if !group.subgroups.is_empty() {
            out.push_str("GROUPS\n    GROUP is one of the following:\n\n");
            for g in &group.subgroups {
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
        if !group.subcommands.is_empty() {
            out.push_str("COMMANDS\n    COMMAND is one of the following:\n\n");
            for c in &group.subcommands {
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

    CommandOutput::ok(format!("No help available for `{full_cmd}`.\n"))
}
