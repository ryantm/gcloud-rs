use gcloud_commands::{CommandOutput, dispatch_native};
use gcloud_core::{GcloudError, GlobalFlags, RuntimeContext};
use gcloud_declarative::{ParsedCmdArgs, execute_declarative};
use gcloud_registry::{ReleaseTrack, ShardedRegistryView};
use std::io::Write;
use std::sync::OnceLock;

static EMBEDDED_SHARDED_REGISTRY: &[u8] =
    include_bytes!("../../../registry/compiled/gcloud-registry.sharded.bin");

static LOADED_REGISTRY: OnceLock<ShardedRegistryView<'static>> = OnceLock::new();

pub fn get_registry() -> &'static ShardedRegistryView<'static> {
    LOADED_REGISTRY.get_or_init(|| {
        ShardedRegistryView::open(EMBEDDED_SHARDED_REGISTRY)
            .expect("embedded sharded gcloud registry is corrupted")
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

    if global_flags.version && cmd_tokens.is_empty() {
        let ctx = RuntimeContext::new(global_flags, "gcloud.version".into());
        return gcloud_commands::meta::cmd_version(&ctx);
    }

    if global_flags.help || cmd_tokens.is_empty() {
        return Ok(render_help(&cmd_tokens, track));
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
                return Ok(CommandOutput::ok(stdout));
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
    if reg.get_group(&full_key).is_some() {
        let help = render_help(&cmd_tokens, track);
        return Ok(CommandOutput {
            stdout: String::new(),
            stderr: format!(
                "ERROR: ({dot_path}) Command name argument expected.\n\n{}",
                help.stdout
            ),
            exit_code: 2,
        });
    }

    Err(GcloudError::InvalidArgument {
        command: "gcloud".into(),
        flag: "command".into(),
        message: format!("Invalid choice: '{}'.", token_refs.join(" ")),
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
        return Err(GcloudError::InvalidArgument {
            command: dot_path.to_string(),
            flag: unknown.join(" "),
            message: format!("unrecognized arguments: {}", unknown.join(" ")),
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
            allowed.insert(a.parameter_name.replace('_', "-"));
        }
        // Standard location/region/zone aliases accepted by concept parsers
        for k in [
            "location",
            "locations",
            "region",
            "regions",
            "zone",
            "zones",
        ] {
            if allowed.iter().any(|x| x.contains(k.trim_end_matches('s'))) {
                allowed.insert(k.to_string());
            }
        }
    }

    let mut unknown = Vec::new();
    for flag in args.flags.keys() {
        if !allowed.contains(flag.as_str()) {
            unknown.push(format!("--{flag}"));
        }
    }
    if !unknown.is_empty() {
        return Err(GcloudError::InvalidArgument {
            command: dot_path.to_string(),
            flag: unknown.join(" "),
            message: format!("unrecognized arguments: {}", unknown.join(" ")),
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

        if tok == "-h" || tok == "--help" {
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

fn render_help(cmd_tokens: &[String], track: ReleaseTrack) -> CommandOutput {
    let reg = get_registry();
    let key = cmd_tokens.join(" ");
    let prefix = match track {
        ReleaseTrack::Ga => "gcloud",
        ReleaseTrack::Beta => "gcloud beta",
        ReleaseTrack::Alpha => "gcloud alpha",
        ReleaseTrack::Preview => "gcloud preview",
    };

    if let Some(entry) = reg.get_command(&key) {
        let mut out = format!("NAME\n    {prefix} {key}");
        if !entry.brief.is_empty() {
            out.push_str(&format!(" - {}", entry.brief));
        }
        out.push_str("\n\n");
        if !entry.description.is_empty() {
            out.push_str(&format!("DESCRIPTION\n    {}\n\n", entry.description));
        }
        if let Some(spec) = &entry.declarative
            && !spec.params.is_empty()
        {
            out.push_str("FLAGS\n");
            for p in &spec.params {
                let req = if p.required { " (REQUIRED)" } else { "" };
                out.push_str(&format!("    --{}{}\n", p.arg_name, req));
                if !p.help_text.is_empty() {
                    out.push_str(&format!(
                        "        {}\n",
                        p.help_text.lines().next().unwrap_or("")
                    ));
                }
            }
            out.push('\n');
        }
        if !entry.examples.is_empty() {
            out.push_str(&format!("EXAMPLES\n    {}\n", entry.examples));
        }
        return CommandOutput::ok(out);
    }

    if let Some(group) = reg.get_group(&key) {
        let title = if key.is_empty() {
            format!("{prefix} - manage Google Cloud Platform resources and developer workflow")
        } else {
            format!("{prefix} {key}")
        };
        let mut out = format!(
            "NAME\n    {title}\n\nSYNOPSIS\n    {prefix}{} GROUP | COMMAND [GCLOUD_WIDE_FLAG ...]\n\n",
            if key.is_empty() {
                String::new()
            } else {
                format!(" {key}")
            }
        );
        if !group.subgroups.is_empty() {
            out.push_str("GROUPS\n");
            for g in &group.subgroups {
                out.push_str(&format!("    {g}\n"));
            }
            out.push('\n');
        }
        if !group.subcommands.is_empty() {
            out.push_str("COMMANDS\n");
            for c in &group.subcommands {
                out.push_str(&format!("    {c}\n"));
            }
            out.push('\n');
        }
        out.push_str(&format!(
            "GCLOUD-RS REGISTRY\n    Compiled from Google Cloud SDK {} ({} APIs, {} API methods, {} declarative + {} synthesized = {} executable commands, {} total commands)\n",
            reg.index.sdk_version,
            reg.index.stats.total_apis,
            reg.index.stats.total_api_methods,
            reg.index.stats.total_declarative_commands,
            reg.index.stats.total_synthesized_python_commands,
            reg.index.stats.total_declarative_commands
                + reg.index.stats.total_synthesized_python_commands,
            reg.index.stats.total_declarative_commands
                + reg.index.stats.total_synthesized_python_commands
                + reg.index.stats.total_python_commands
        ));
        return CommandOutput::ok(out);
    }

    CommandOutput::ok(format!("No help available for `{prefix} {key}`.\n"))
}
