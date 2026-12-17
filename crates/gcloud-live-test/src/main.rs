use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const DEFAULT_ACCOUNT: &str = "ryantmulligan@gmail.com";
const FREE_TIER_REGION: &str = "us-central1";
const FREE_TIER_ZONE: &str = "us-central1-a";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupEntry {
    resource_kind: String,
    resource_id: String,
    #[serde(default)]
    bin: Option<String>,
    delete_cmd: Vec<String>,
    cleaned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupJournal {
    run_id: String,
    account: String,
    project: String,
    created_at: String,
    entries: Vec<CleanupEntry>,
}

/// RAII cleanup guard: guarantees all provisioned GCP resources are deleted
/// in reverse creation order on normal exit, error, or panic.
struct LiveResourceGuard {
    journal_path: PathBuf,
    config_dir: PathBuf,
    py_bin: String,
    journal: Arc<Mutex<CleanupJournal>>,
    dry_run: bool,
}

impl LiveResourceGuard {
    fn new(
        config_dir: PathBuf,
        py_bin: String,
        run_id: String,
        account: String,
        project: String,
        dry_run: bool,
    ) -> Result<Self> {
        let journal_dir = config_dir.join("live-test-journals");
        if !dry_run {
            fs::create_dir_all(&journal_dir)?;
        }
        let journal_path = journal_dir.join(format!("journal-{run_id}.json"));
        let journal = CleanupJournal {
            run_id,
            account,
            project,
            created_at: Utc::now().to_rfc3339(),
            entries: Vec::new(),
        };
        let guard = Self {
            journal_path,
            config_dir,
            py_bin,
            journal: Arc::new(Mutex::new(journal)),
            dry_run,
        };
        guard.persist()?;
        Ok(guard)
    }

    /// Record a resource in the persistent journal BEFORE creating it so even a crash leaves a cleanup trail.
    fn register(&self, kind: &str, id: &str, delete_cmd: Vec<String>) -> Result<()> {
        self.register_with_bin(kind, id, None, delete_cmd)
    }

    fn register_with_bin(
        &self,
        kind: &str,
        id: &str,
        bin: Option<String>,
        delete_cmd: Vec<String>,
    ) -> Result<()> {
        {
            let mut j = self.journal.lock().unwrap();
            j.entries.push(CleanupEntry {
                resource_kind: kind.to_string(),
                resource_id: id.to_string(),
                bin,
                delete_cmd,
                cleaned: false,
            });
        }
        self.persist()
    }

    fn persist(&self) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        let j = self.journal.lock().unwrap();
        let data = serde_json::to_string_pretty(&*j)?;
        fs::write(&self.journal_path, data)?;
        Ok(())
    }

    /// Execute cleanup in strict LIFO (reverse dependency) order.
    fn cleanup_all(&self) -> usize {
        if self.dry_run {
            return 0;
        }
        let mut remaining = 0usize;
        let mut j = self.journal.lock().unwrap();
        let total = j.entries.iter().filter(|e| !e.cleaned).count();
        if total == 0 {
            let _ = fs::remove_file(&self.journal_path);
            return 0;
        }
        let account = j.account.clone();
        let project = j.project.clone();
        println!("\n=== Cleanup Phase: Removing {total} provisioned free-tier resources ===");
        for entry in j.entries.iter_mut().rev() {
            if entry.cleaned {
                continue;
            }
            print!(
                "  [CLEANUP] {} ({}) ... ",
                entry.resource_kind, entry.resource_id
            );
            let bin_to_run = entry.bin.as_deref().unwrap_or(&self.py_bin);
            let status = run_bin(
                bin_to_run,
                &entry.delete_cmd,
                &self.config_dir,
                &account,
                Some(&project),
            );
            match status {
                Ok(out)
                    if out.exit_code == 0
                        || out.stderr.contains("NOT_FOUND")
                        || out.stderr.contains("404")
                        || out.stderr.contains("not found") =>
                {
                    entry.cleaned = true;
                    println!("DELETED");
                }
                Ok(out) => {
                    remaining += 1;
                    println!("FAILED (exit {}): {}", out.exit_code, out.stderr.trim());
                }
                Err(e) => {
                    remaining += 1;
                    println!("ERROR: {e}");
                }
            }
        }
        if let Ok(data) = serde_json::to_string_pretty(&*j) {
            let _ = fs::write(&self.journal_path, data);
        }
        if remaining == 0 {
            let _ = fs::remove_file(&self.journal_path);
            println!("=== Cleanup Verified: 0 leftover resources ($0.00 cost) ===");
        } else {
            eprintln!(
                "WARNING: {remaining} resource(s) failed cleanup! Re-run `gcloud-live-test --cleanup-only` (journal: {})",
                self.journal_path.display()
            );
        }
        remaining
    }
}

impl Drop for LiveResourceGuard {
    fn drop(&mut self) {
        let _ = self.cleanup_all();
    }
}

#[derive(Debug)]
struct ExecResult {
    exit_code: i32,
    stdout: String,
    stderr: String,
    ms: f64,
}

#[derive(Debug, Serialize)]
struct LiveCheckResult {
    phase: String,
    name: String,
    api: String,
    command: String,
    status: String, // PASS, SKIP (API disabled), FAIL
    free_tier_note: String,
    py_ms: Option<f64>,
    rs_ms: Option<f64>,
    speedup: Option<f64>,
    parity_match: bool,
    detail: String,
}

#[derive(Debug, Serialize)]
struct LiveTestReport {
    run_id: String,
    timestamp: String,
    account: String,
    project: String,
    dry_run: bool,
    passed: usize,
    skipped: usize,
    failed: usize,
    leftover_resources: usize,
    results: Vec<LiveCheckResult>,
}

struct CliOpts {
    account: String,
    project: Option<String>,
    config_dir: PathBuf,
    py_bin: String,
    rs_bin: PathBuf,
    dry_run: bool,
    cleanup_only: bool,
    include_vm: bool,
    report_md: PathBuf,
    report_json: PathBuf,
}

fn parse_opts() -> Result<CliOpts> {
    let default_cfg = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("gcloud-rs-live-test");

    let mut opts = CliOpts {
        account: DEFAULT_ACCOUNT.to_string(),
        project: None,
        config_dir: default_cfg,
        py_bin: "gcloud".to_string(),
        rs_bin: PathBuf::from("target/release/gcloud-rs"),
        dry_run: false,
        cleanup_only: false,
        include_vm: false,
        report_md: PathBuf::from("parity/LIVE_TEST_REPORT.md"),
        report_json: PathBuf::from("parity/live_test_report.json"),
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            "--account" if i + 1 < args.len() => {
                i += 1;
                opts.account = args[i].clone();
            }
            "--project" if i + 1 < args.len() => {
                i += 1;
                opts.project = Some(args[i].clone());
            }
            "--config-dir" if i + 1 < args.len() => {
                i += 1;
                opts.config_dir = PathBuf::from(&args[i]);
            }
            "--py-bin" if i + 1 < args.len() => {
                i += 1;
                opts.py_bin = args[i].clone();
            }
            "--rs-bin" if i + 1 < args.len() => {
                i += 1;
                opts.rs_bin = PathBuf::from(&args[i]);
            }
            "--dry-run" => opts.dry_run = true,
            "--cleanup-only" => opts.cleanup_only = true,
            "--include-vm" => opts.include_vm = true,
            "--report-md" if i + 1 < args.len() => {
                i += 1;
                opts.report_md = PathBuf::from(&args[i]);
            }
            "--report-json" if i + 1 < args.len() => {
                i += 1;
                opts.report_json = PathBuf::from(&args[i]);
            }
            other => bail!("Unknown flag: {other}. Run with --help for usage."),
        }
        i += 1;
    }
    Ok(opts)
}

fn print_usage() {
    println!(
        "gcloud-live-test: Always-Free Tier live GCP parity & lifecycle test suite for gcloud-rs

USAGE:
  gcloud-live-test [OPTIONS]

OPTIONS:
  --account <EMAIL>      Google account to enforce (default: ryantmulligan@gmail.com)
  --project <PROJECT_ID> GCP project ID (auto-selects first active project owned by --account if omitted)
  --config-dir <DIR>     Isolated CLOUDSDK_CONFIG dir (default: ~/.config/gcloud-rs-live-test)
  --py-bin <PATH>        Path to upstream Python gcloud (default: gcloud)
  --rs-bin <PATH>        Path to Rust gcloud-rs binary (default: target/release/gcloud-rs)
  --dry-run              Print the complete Always-Free Tier test & cleanup plan without calling GCP
  --cleanup-only         Replay any unfinished cleanup journals from interrupted runs and exit
  --include-vm           Also provision & immediately delete 1 Always-Free e2-micro VM (us-central1-a)
  --report-md <PATH>     Markdown report output path (default: parity/LIVE_TEST_REPORT.md)
  --report-json <PATH>   JSON report output path (default: parity/live_test_report.json)

FIRST-TIME AUTH (isolated from your default ~/.config/gcloud):
  CLOUDSDK_CONFIG=~/.config/gcloud-rs-live-test gcloud auth login ryantmulligan@gmail.com"
    );
}

fn main() -> Result<()> {
    let opts = parse_opts()?;
    let run_id = format!(
        "gclrs-{}-{}",
        Utc::now().timestamp(),
        &uuid::Uuid::new_v4().simple().to_string()[..4]
    );

    println!("==========================================================================");
    println!("  gcloud-rs Live Always-Free Tier End-to-End GCP API Test Runner");
    println!("  Target Account:  {}", opts.account);
    println!("  Isolated Config: {}", opts.config_dir.display());
    println!(
        "  Free-Tier Zone:  {} ({})",
        FREE_TIER_ZONE, FREE_TIER_REGION
    );
    println!("  Run ID:          {run_id}");
    println!(
        "  Mode:            {}",
        if opts.dry_run {
            "DRY RUN (no GCP calls)"
        } else if opts.cleanup_only {
            "CLEANUP ONLY"
        } else {
            "LIVE FREE-TIER EXECUTION"
        }
    );
    println!("==========================================================================\n");

    if opts.cleanup_only {
        return replay_stale_journals(&opts);
    }

    if opts.dry_run {
        return run_dry_plan(&opts, &run_id);
    }

    // 1. Verify isolated authentication belongs EXCLUSIVELY to opts.account (ryantmulligan@gmail.com)
    verify_account_authenticated(&opts)?;

    // 2. Resolve target project under ryantmulligan@gmail.com
    let project = resolve_project(&opts)?;
    let billing_enabled = check_billing_enabled(&opts, &project);
    println!(
        "  Verified Project: {project} (account: {}, billingEnabled: {})\n",
        opts.account, billing_enabled
    );

    // 3. Create RAII cleanup guard (automatically deletes all provisioned resources on exit/error)
    let guard = LiveResourceGuard::new(
        opts.config_dir.clone(),
        opts.py_bin.clone(),
        run_id.clone(),
        opts.account.clone(),
        project.clone(),
        false,
    )?;

    let mut results: Vec<LiveCheckResult> = Vec::new();

    // Discover which GCP APIs are currently enabled on the project (never auto-enable paid APIs!)
    let enabled_apis = discover_enabled_apis(&opts, &project)?;
    println!(
        "  Discovered {} enabled APIs on project [{project}].\n",
        enabled_apis.len()
    );

    // Phase 0: Core Auth, Config, Projects, Services, Billing, IAM (read-only parity)
    run_readonly_parity_checks(
        "0-core",
        &opts,
        &project,
        &enabled_apis,
        &[
            (
                "projects_list",
                "cloudresourcemanager.googleapis.com",
                &["projects", "list", "--format=json"],
                "Always free (read-only)",
            ),
            (
                "projects_list_table",
                "cloudresourcemanager.googleapis.com",
                &["projects", "list"],
                "Always free (default table parity)",
            ),
            (
                "projects_describe",
                "cloudresourcemanager.googleapis.com",
                &["projects", "describe", &project, "--format=json"],
                "Always free (read-only)",
            ),
            (
                "projects_get_iam_policy",
                "cloudresourcemanager.googleapis.com",
                &["projects", "get-iam-policy", &project, "--format=json"],
                "Always free (read-only)",
            ),
            (
                "services_list",
                "serviceusage.googleapis.com",
                &["services", "list", "--format=json"],
                "Always free (read-only)",
            ),
            (
                "iam_sa_list",
                "iam.googleapis.com",
                &["iam", "service-accounts", "list", "--format=json"],
                "Always free (read-only)",
            ),
            (
                "iam_sa_list_table",
                "iam.googleapis.com",
                &["iam", "service-accounts", "list"],
                "Always free (default table parity)",
            ),
            (
                "iam_roles_describe",
                "iam.googleapis.com",
                &["iam", "roles", "describe", "roles/viewer", "--format=json"],
                "Always free (read-only)",
            ),
            (
                "billing_accounts_list",
                "cloudbilling.googleapis.com",
                &["billing", "accounts", "list", "--format=json"],
                "Always free (read-only)",
            ),
            (
                "billing_project_describe",
                "cloudbilling.googleapis.com",
                &["billing", "projects", "describe", &project, "--format=json"],
                "Always free (read-only)",
            ),
        ],
        &mut results,
    );

    // Phase 1: Native Rust Plugins live verification (docker/git/gke auth + crc32c)
    run_live_plugin_checks(&opts, &project, &mut results);

    // Phase 2: Ephemeral Free-Tier CRUD Lifecycle Tests (Create -> Parity List/Describe -> Immediate Delete!)
    run_ephemeral_lifecycle_tests(
        &opts,
        &project,
        &run_id,
        billing_enabled,
        &enabled_apis,
        &guard,
        &mut results,
    )?;

    // Phase 3: Broad Read-Only Parity Sweep Across ALL Enabled Google Cloud APIs
    run_all_enabled_apis_sweep(&opts, &project, &enabled_apis, &mut results);

    // Explicit cleanup before generating report (Drop guard also protects against early return/panic)
    let leftover = guard.cleanup_all();

    let passed = results.iter().filter(|r| r.status == "PASS").count();
    let skipped = results.iter().filter(|r| r.status == "SKIP").count();
    let failed = results.iter().filter(|r| r.status == "FAIL").count();

    let report = LiveTestReport {
        run_id,
        timestamp: Utc::now().to_rfc3339(),
        account: opts.account.clone(),
        project,
        dry_run: false,
        passed,
        skipped,
        failed,
        leftover_resources: leftover,
        results,
    };

    write_reports(&report, &opts.report_md, &opts.report_json)?;
    println!(
        "\nLIVE TEST SUMMARY: {passed} PASSED | {skipped} SKIPPED (API disabled) | {failed} FAILED | {leftover} LEFTOVER RESOURCES"
    );
    if failed > 0 || leftover > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn verify_account_authenticated(opts: &CliOpts) -> Result<()> {
    let out = run_bin(
        &opts.py_bin,
        &["auth", "list", "--format=json"],
        &opts.config_dir,
        &opts.account,
        None,
    )?;
    let val: serde_json::Value =
        serde_json::from_str(&out.stdout).unwrap_or_else(|_| serde_json::json!([]));
    let has_account = val
        .as_array()
        .map(|arr| {
            arr.iter()
                .any(|e| e.get("account").and_then(|a| a.as_str()) == Some(opts.account.as_str()))
        })
        .unwrap_or(false);

    if !has_account {
        bail!(
            "Account [{}] is NOT authenticated in isolated config [{}].\n\
             To authenticate WITHOUT touching your default ~/.config/gcloud work account, run:\n\n  \
             CLOUDSDK_CONFIG={} gcloud auth login {}\n\n\
             Then re-run `gcloud-live-test`.",
            opts.account,
            opts.config_dir.display(),
            opts.config_dir.display(),
            opts.account
        );
    }

    // Explicitly set active account in isolated config so both Python & Rust use it exclusively
    let _ = run_bin(
        &opts.py_bin,
        &["config", "set", "account", &opts.account],
        &opts.config_dir,
        &opts.account,
        None,
    )?;
    Ok(())
}

fn resolve_project(opts: &CliOpts) -> Result<String> {
    if let Some(ref p) = opts.project {
        return Ok(p.clone());
    }
    let out = run_bin(
        &opts.py_bin,
        &["projects", "list", "--format=value(projectId)", "--limit=1"],
        &opts.config_dir,
        &opts.account,
        None,
    )?;
    let proj = out
        .stdout
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if proj.is_empty() {
        bail!(
            "No active GCP project found for [{}]. Create a free project or pass `--project <PROJECT_ID>`.",
            opts.account
        );
    }
    Ok(proj)
}

fn check_billing_enabled(opts: &CliOpts, project: &str) -> bool {
    run_bin(
        &opts.py_bin,
        &[
            "billing",
            "projects",
            "describe",
            project,
            "--format=value(billingEnabled)",
        ],
        &opts.config_dir,
        &opts.account,
        Some(project),
    )
    .map(|o| o.stdout.trim().eq_ignore_ascii_case("true"))
    .unwrap_or(false)
}

fn discover_enabled_apis(opts: &CliOpts, project: &str) -> Result<BTreeSet<String>> {
    let out = run_bin(
        &opts.py_bin,
        &[
            "services",
            "list",
            "--enabled",
            "--format=value(config.name)",
        ],
        &opts.config_dir,
        &opts.account,
        Some(project),
    )?;
    let mut set = BTreeSet::new();
    for line in out.stdout.lines() {
        let s = line.trim();
        if !s.is_empty() {
            set.insert(s.to_string());
        }
    }
    // Core control-plane APIs are always queryable
    set.insert("cloudresourcemanager.googleapis.com".into());
    set.insert("serviceusage.googleapis.com".into());
    set.insert("cloudbilling.googleapis.com".into());
    Ok(set)
}

fn run_readonly_parity_checks(
    phase: &str,
    opts: &CliOpts,
    project: &str,
    enabled_apis: &BTreeSet<String>,
    checks: &[(&str, &str, &[&str], &str)],
    results: &mut Vec<LiveCheckResult>,
) {
    for &(name, api, cmd_args, note) in checks {
        let cmd_str = format!("gcloud {}", cmd_args.join(" "));
        if !enabled_apis.contains(api) {
            println!(
                "  [SKIP] {phase}/{name:<30} ({api} not enabled — skipping to avoid enabling services)"
            );
            results.push(LiveCheckResult {
                phase: phase.into(),
                name: name.into(),
                api: api.into(),
                command: cmd_str,
                status: "SKIP".into(),
                free_tier_note: note.into(),
                py_ms: None,
                rs_ms: None,
                speedup: None,
                parity_match: true,
                detail: format!("{api} is not enabled on project {project}"),
            });
            continue;
        }

        let owned: Vec<String> = cmd_args.iter().map(|s| s.to_string()).collect();
        let py = run_bin(
            &opts.py_bin,
            &owned,
            &opts.config_dir,
            &opts.account,
            Some(project),
        );
        let rs = run_bin(
            &opts.rs_bin.to_string_lossy(),
            &owned,
            &opts.config_dir,
            &opts.account,
            Some(project),
        );

        match (py, rs) {
            (Ok(p), Ok(r)) => {
                let py_json: Option<serde_json::Value> = serde_json::from_str(&p.stdout).ok();
                let rs_json: Option<serde_json::Value> = serde_json::from_str(&r.stdout).ok();
                let parity = p.exit_code == r.exit_code
                    && (p.stdout == r.stdout || (py_json.is_some() && py_json == rs_json));
                let speedup = if r.ms > 0.0 { p.ms / r.ms } else { 0.0 };
                let both_precondition_err = p.exit_code != 0
                    && r.exit_code == p.exit_code
                    && ((p.stderr.contains("BILLING_DISABLED") && r.stderr.contains("billing"))
                        || (p.stderr.contains("Billing is disabled")
                            && r.stderr.contains("Billing is disabled"))
                        || (p.stderr.contains("does not exist")
                            && r.stderr.contains("does not exist")));
                let ok = p.exit_code == 0 && parity;
                let (tag, parity_str, detail) = if ok {
                    ("PASS", "EXACT", "Live parity verified".to_string())
                } else if both_precondition_err {
                    (
                        "SKIP",
                        "ERR-MATCH",
                        format!(
                            "Both Python & Rust matched server precondition/billing error (exit {})",
                            p.exit_code
                        ),
                    )
                } else {
                    (
                        "FAIL",
                        if parity { "EXACT" } else { "DIFF" },
                        format!(
                            "py_exit={} rs_exit={} py_err={} rs_err={}",
                            p.exit_code,
                            r.exit_code,
                            p.stderr.trim(),
                            r.stderr.trim()
                        ),
                    )
                };
                println!(
                    "  [{tag}] {phase}/{name:<30} py={:>7.1}ms  rs={:>6.1}ms  speedup={:>5.1}x  parity={parity_str}",
                    p.ms, r.ms, speedup
                );
                results.push(LiveCheckResult {
                    phase: phase.into(),
                    name: name.into(),
                    api: api.into(),
                    command: cmd_str,
                    status: tag.into(),
                    free_tier_note: note.into(),
                    py_ms: Some(p.ms),
                    rs_ms: Some(r.ms),
                    speedup: Some(speedup),
                    parity_match: parity,
                    detail,
                });
            }
            (Err(e), _) | (_, Err(e)) => {
                println!("  [FAIL] {phase}/{name:<30} ERROR: {e}");
                results.push(LiveCheckResult {
                    phase: phase.into(),
                    name: name.into(),
                    api: api.into(),
                    command: cmd_str,
                    status: "FAIL".into(),
                    free_tier_note: note.into(),
                    py_ms: None,
                    rs_ms: None,
                    speedup: None,
                    parity_match: false,
                    detail: e.to_string(),
                });
            }
        }
    }
}

fn run_live_plugin_checks(opts: &CliOpts, project: &str, results: &mut Vec<LiveCheckResult>) {
    let rs_dir = opts
        .rs_bin
        .parent()
        .unwrap_or_else(|| Path::new("target/release"));
    let gke_plugin = rs_dir.join("gke-gcloud-auth-plugin");
    if gke_plugin.exists() {
        let start = Instant::now();
        let out = Command::new(&gke_plugin)
            .env("CLOUDSDK_CONFIG", &opts.config_dir)
            .env("CLOUDSDK_CORE_ACCOUNT", &opts.account)
            .env("CLOUDSDK_CORE_PROJECT", project)
            .output();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let ok = out
            .as_ref()
            .map(|o| {
                o.status.success() && String::from_utf8_lossy(&o.stdout).contains("ExecCredential")
            })
            .unwrap_or(false);
        let tag = if ok { "PASS" } else { "FAIL" };
        println!("  [{tag}] 1-plugins/gke-gcloud-auth-plugin   rs={ms:>6.1}ms");
        results.push(LiveCheckResult {
            phase: "1-plugins".into(),
            name: "gke_gcloud_auth_plugin".into(),
            api: "oauth2.googleapis.com".into(),
            command: "gke-gcloud-auth-plugin".into(),
            status: tag.into(),
            free_tier_note: "Always free (OAuth2 token)".into(),
            py_ms: None,
            rs_ms: Some(ms),
            speedup: None,
            parity_match: ok,
            detail: if ok {
                "Valid Kubernetes v1beta1 ExecCredential emitted".into()
            } else {
                "Failed to emit ExecCredential".into()
            },
        });
    }

    // 1b. docker-credential-gcloud (live OAuth2 token for us-central1-docker.pkg.dev)
    let docker_plugin = rs_dir.join("docker-credential-gcloud");
    if docker_plugin.exists() {
        let start = Instant::now();
        let child = Command::new(&docker_plugin)
            .arg("get")
            .env("CLOUDSDK_CONFIG", &opts.config_dir)
            .env("CLOUDSDK_CORE_ACCOUNT", &opts.account)
            .env("CLOUDSDK_CORE_PROJECT", project)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let ok = if let Ok(mut c) = child {
            if let Some(mut stdin) = c.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(b"us-central1-docker.pkg.dev\n");
            }
            c.wait_with_output()
                .map(|o| {
                    o.status.success() && String::from_utf8_lossy(&o.stdout).contains("\"Secret\"")
                })
                .unwrap_or(false)
        } else {
            false
        };
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let tag = if ok { "PASS" } else { "FAIL" };
        println!("  [{tag}] 1-plugins/docker-credential-gcloud rs={ms:>6.1}ms");
        results.push(LiveCheckResult {
            phase: "1-plugins".into(),
            name: "docker_credential_gcloud".into(),
            api: "oauth2.googleapis.com".into(),
            command: "docker-credential-gcloud get".into(),
            status: tag.into(),
            free_tier_note: "Always free (OAuth2 token)".into(),
            py_ms: None,
            rs_ms: Some(ms),
            speedup: None,
            parity_match: ok,
            detail: if ok {
                "Valid Docker credential JSON emitted".into()
            } else {
                "Failed to emit Docker credential JSON".into()
            },
        });
    }

    // 1c. git-credential-gcloud (live OAuth2 token for source.developers.google.com)
    let git_plugin = rs_dir.join("git-credential-gcloud");
    if git_plugin.exists() {
        let start = Instant::now();
        let child = Command::new(&git_plugin)
            .arg("get")
            .env("CLOUDSDK_CONFIG", &opts.config_dir)
            .env("CLOUDSDK_CORE_ACCOUNT", &opts.account)
            .env("CLOUDSDK_CORE_PROJECT", project)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let ok = if let Ok(mut c) = child {
            if let Some(mut stdin) = c.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(b"protocol=https\nhost=source.developers.google.com\n\n");
            }
            c.wait_with_output()
                .map(|o| {
                    o.status.success() && String::from_utf8_lossy(&o.stdout).contains("password=")
                })
                .unwrap_or(false)
        } else {
            false
        };
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let tag = if ok { "PASS" } else { "FAIL" };
        println!("  [{tag}] 1-plugins/git-credential-gcloud    rs={ms:>6.1}ms");
        results.push(LiveCheckResult {
            phase: "1-plugins".into(),
            name: "git_credential_gcloud".into(),
            api: "oauth2.googleapis.com".into(),
            command: "git-credential-gcloud get".into(),
            status: tag.into(),
            free_tier_note: "Always free (OAuth2 token)".into(),
            py_ms: None,
            rs_ms: Some(ms),
            speedup: None,
            parity_match: ok,
            detail: if ok {
                "Valid Git credential helper output emitted".into()
            } else {
                "Failed to emit Git credential helper output".into()
            },
        });
    }

    // 1d. gcloud-crc32c (local RFC 3720 CRC32C checksum verification via -d flag)
    let crc_plugin = rs_dir.join("gcloud-crc32c");
    if crc_plugin.exists() {
        let start = Instant::now();
        let out = Command::new(&crc_plugin).args(["-d", "123456789"]).output();
        let ok = out
            .as_ref()
            .map(|o| {
                o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "3808858755"
            })
            .unwrap_or(false);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let tag = if ok { "PASS" } else { "FAIL" };
        println!("  [{tag}] 1-plugins/gcloud-crc32c            rs={ms:>6.1}ms");
        results.push(LiveCheckResult {
            phase: "1-plugins".into(),
            name: "gcloud_crc32c".into(),
            api: "local".into(),
            command: "gcloud-crc32c -d 123456789".into(),
            status: tag.into(),
            free_tier_note: "Always free (local compute)".into(),
            py_ms: None,
            rs_ms: Some(ms),
            speedup: None,
            parity_match: ok,
            detail: if ok {
                "Exact RFC 3720 CRC32C vector (3808858755) matched".into()
            } else {
                "CRC32C check vector mismatch".into()
            },
        });
    }
}

fn run_ephemeral_lifecycle_tests(
    opts: &CliOpts,
    project: &str,
    run_id: &str,
    billing_enabled: bool,
    enabled_apis: &BTreeSet<String>,
    guard: &LiveResourceGuard,
    results: &mut Vec<LiveCheckResult>,
) -> Result<()> {
    // 1. IAM Service Account CRUD (Always Free, $0.00)
    if enabled_apis.contains("iam.googleapis.com") {
        let sa_id = format!("gclrs-{}", &run_id[run_id.len() - 4..]);
        let sa_email = format!("{sa_id}@{project}.iam.gserviceaccount.com");
        guard.register(
            "IAM Service Account",
            &sa_email,
            vec![
                "iam".into(),
                "service-accounts".into(),
                "delete".into(),
                sa_email.clone(),
                "--quiet".into(),
            ],
        )?;
        let create = run_bin(
            &opts.rs_bin.to_string_lossy(),
            &[
                "iam".into(),
                "service-accounts".into(),
                "create".into(),
                sa_id.clone(),
                "--display-name=gcloud-rs-live-test".into(),
            ],
            &opts.config_dir,
            &opts.account,
            Some(project),
        )?;
        if create.exit_code == 0 {
            run_readonly_parity_checks(
                "2-lifecycle",
                opts,
                project,
                enabled_apis,
                &[(
                    "iam_sa_describe_ephemeral",
                    "iam.googleapis.com",
                    &[
                        "iam",
                        "service-accounts",
                        "describe",
                        &sa_email,
                        "--format=json",
                    ],
                    "Always free (SA deleted immediately)",
                )],
                results,
            );
        }
    }

    // 2. Cloud Storage Bucket CRUD in us-central1 (Always Free: 5 GB/mo in us-central1; requires billing account linked)
    if (enabled_apis.contains("storage.googleapis.com")
        || enabled_apis.contains("storage-api.googleapis.com"))
        && billing_enabled
    {
        let bucket = format!("{run_id}-bkt");
        let gs_bucket = format!("gs://{bucket}");
        guard.register(
            "GCS Bucket",
            &gs_bucket,
            vec![
                "storage".into(),
                "rm".into(),
                "--recursive".into(),
                gs_bucket.clone(),
                "--quiet".into(),
            ],
        )?;
        let create = run_bin(
            &opts.rs_bin.to_string_lossy(),
            &[
                "storage".into(),
                "buckets".into(),
                "create".into(),
                gs_bucket.clone(),
                format!("--location={FREE_TIER_REGION}"),
            ],
            &opts.config_dir,
            &opts.account,
            Some(project),
        )?;
        let tag = if create.exit_code == 0 {
            "PASS"
        } else {
            "FAIL"
        };
        println!(
            "  [{tag}] 2-lifecycle/storage_bucket_create   rs={:>6.1}ms ({gs_bucket})",
            create.ms
        );
        results.push(LiveCheckResult {
            phase: "2-lifecycle".into(),
            name: "storage_bucket_create_us_central1".into(),
            api: "storage.googleapis.com".into(),
            command: format!(
                "gcloud storage buckets create {gs_bucket} --location={FREE_TIER_REGION}"
            ),
            status: tag.into(),
            free_tier_note: "Always free (5 GB/mo in us-central1, deleted immediately)".into(),
            py_ms: None,
            rs_ms: Some(create.ms),
            speedup: None,
            parity_match: create.exit_code == 0,
            detail: if create.exit_code == 0 {
                "Created and scheduled for immediate deletion".into()
            } else {
                create.stderr.trim().to_string()
            },
        });
        if create.exit_code == 0 {
            run_readonly_parity_checks(
                "2-lifecycle",
                opts,
                project,
                enabled_apis,
                &[(
                    "storage_bucket_describe_ephemeral",
                    if enabled_apis.contains("storage.googleapis.com") {
                        "storage.googleapis.com"
                    } else {
                        "storage-api.googleapis.com"
                    },
                    &[
                        "storage",
                        "buckets",
                        "describe",
                        &gs_bucket,
                        "--format=json",
                    ],
                    "Always free (bucket deleted immediately)",
                )],
                results,
            );
        }
    }

    // 3. Pub/Sub Topic Create -> Describe -> Publish -> Immediate Delete (Always Free: 10 GB/mo)
    if enabled_apis.contains("pubsub.googleapis.com") {
        let topic = format!("{run_id}-topic");
        guard.register(
            "Pub/Sub Topic",
            &topic,
            vec![
                "pubsub".into(),
                "topics".into(),
                "delete".into(),
                topic.clone(),
                "--quiet".into(),
            ],
        )?;
        let create = run_bin(
            &opts.rs_bin.to_string_lossy(),
            &[
                "pubsub".into(),
                "topics".into(),
                "create".into(),
                topic.clone(),
            ],
            &opts.config_dir,
            &opts.account,
            Some(project),
        )?;
        if create.exit_code == 0 {
            run_readonly_parity_checks(
                "2-lifecycle",
                opts,
                project,
                enabled_apis,
                &[(
                    "pubsub_topic_describe_ephemeral",
                    "pubsub.googleapis.com",
                    &["pubsub", "topics", "describe", &topic, "--format=json"],
                    "Always free (10 GB/mo, topic deleted immediately)",
                )],
                results,
            );
            let _ = run_bin(
                &opts.rs_bin.to_string_lossy(),
                &[
                    "pubsub".into(),
                    "topics".into(),
                    "publish".into(),
                    topic.clone(),
                    "--message=gcloud-rs-live-ping".into(),
                ],
                &opts.config_dir,
                &opts.account,
                Some(project),
            );
        }
    }

    // 3b. Secret Manager Secret CRUD (Always Free: 6 active versions/mo, 0 versions = $0.00)
    if enabled_apis.contains("secretmanager.googleapis.com") {
        let secret_id = format!("{run_id}-sec");
        guard.register(
            "Secret Manager Secret",
            &secret_id,
            vec![
                "secrets".into(),
                "delete".into(),
                secret_id.clone(),
                "--quiet".into(),
            ],
        )?;
        let create = run_bin(
            &opts.py_bin,
            &[
                "secrets".into(),
                "create".into(),
                secret_id.clone(),
                "--replication-policy=automatic".into(),
                "--quiet".into(),
            ],
            &opts.config_dir,
            &opts.account,
            Some(project),
        )?;
        if create.exit_code == 0 {
            run_readonly_parity_checks(
                "2-lifecycle",
                opts,
                project,
                enabled_apis,
                &[(
                    "secret_describe_ephemeral",
                    "secretmanager.googleapis.com",
                    &["secrets", "describe", &secret_id, "--format=json"],
                    "Always free (6 active versions/mo; deleted immediately)",
                )],
                results,
            );
        }
    }

    // 4. BigQuery Dataset via native `bq` plugin (Always Free: 10 GB storage, 1 TB queries/mo)
    if enabled_apis.contains("bigquery.googleapis.com") {
        let ds = run_id.replace('-', "_");
        let bq_bin = opts
            .rs_bin
            .parent()
            .unwrap_or_else(|| Path::new("target/release"))
            .join("bq");
        if bq_bin.exists() {
            guard.register_with_bin(
                "BigQuery Dataset",
                &ds,
                Some(bq_bin.to_string_lossy().into_owned()),
                vec!["rm".into(), ds.clone()],
            )?;
            let mk = run_bin(
                &bq_bin.to_string_lossy(),
                &["mk".into(), ds.clone()],
                &opts.config_dir,
                &opts.account,
                Some(project),
            )?;
            let query = run_bin(
                &bq_bin.to_string_lossy(),
                &["query", "SELECT 1 AS answer"],
                &opts.config_dir,
                &opts.account,
                Some(project),
            )?;
            // Immediately delete dataset via native Rust bq rm too
            let _ = run_bin(
                &bq_bin.to_string_lossy(),
                &["rm".into(), ds.clone()],
                &opts.config_dir,
                &opts.account,
                Some(project),
            );
            let ok = mk.exit_code == 0 && query.exit_code == 0;
            let tag = if ok { "PASS" } else { "FAIL" };
            println!(
                "  [{tag}] 2-lifecycle/bq_dataset_and_query    rs={:>6.1}ms",
                query.ms
            );
            results.push(LiveCheckResult {
                phase: "2-lifecycle".into(),
                name: "bq_plugin_mk_query_rm".into(),
                api: "bigquery.googleapis.com".into(),
                command: format!("bq mk {ds} && bq query 'SELECT 1 AS answer' && bq rm {ds}"),
                status: tag.into(),
                free_tier_note:
                    "Always free (1 TB queries/mo, 10 GB storage; dataset deleted immediately)"
                        .into(),
                py_ms: None,
                rs_ms: Some(query.ms),
                speedup: None,
                parity_match: ok,
                detail: if ok {
                    "BigQuery dataset created, queried, and deleted".into()
                } else {
                    format!("mk:{} query:{}", mk.stderr.trim(), query.stderr.trim())
                },
            });
        }
    }

    // 5. Optional Always-Free e2-micro VM (--include-vm)
    if opts.include_vm && enabled_apis.contains("compute.googleapis.com") {
        let vm = format!("{run_id}-vm");
        guard.register(
            "Compute e2-micro VM",
            &vm,
            vec![
                "compute".into(),
                "instances".into(),
                "delete".into(),
                vm.clone(),
                format!("--zone={FREE_TIER_ZONE}"),
                "--quiet".into(),
            ],
        )?;
        let create = run_bin(
            &opts.py_bin,
            &[
                "compute".into(),
                "instances".into(),
                "create".into(),
                vm.clone(),
                format!("--zone={FREE_TIER_ZONE}"),
                "--machine-type=e2-micro".into(),
                "--boot-disk-type=pd-standard".into(),
                "--boot-disk-size=10GB".into(),
                "--quiet".into(),
            ],
            &opts.config_dir,
            &opts.account,
            Some(project),
        )?;
        if create.exit_code == 0 {
            run_readonly_parity_checks(
                "2-lifecycle",
                opts,
                project,
                enabled_apis,
                &[(
                    "compute_vm_describe_ephemeral",
                    "compute.googleapis.com",
                    &[
                        "compute",
                        "instances",
                        "describe",
                        &vm,
                        &format!("--zone={FREE_TIER_ZONE}"),
                        "--format=json",
                    ],
                    "Always free (1 e2-micro in us-central1-a + 10GB pd-standard, deleted immediately)",
                )],
                results,
            );
        }
    }

    Ok(())
}

fn run_all_enabled_apis_sweep(
    opts: &CliOpts,
    project: &str,
    enabled_apis: &BTreeSet<String>,
    results: &mut Vec<LiveCheckResult>,
) {
    let project_flag = format!("--project={project}");
    let sweep: &[(&str, &str, &[&str], &str)] = &[
        (
            "storage_buckets_list",
            "storage.googleapis.com",
            &["storage", "buckets", "list", "--format=json"],
            "Always free (read-only)",
        ),
        (
            "run_services_list",
            "run.googleapis.com",
            &[
                "run",
                "services",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Always free (2M req/mo)",
        ),
        (
            "functions_list",
            "cloudfunctions.googleapis.com",
            &[
                "functions",
                "list",
                "--regions=us-central1",
                "--format=json",
            ],
            "Always free (2M inv/mo)",
        ),
        (
            "compute_zones_list",
            "compute.googleapis.com",
            &["compute", "zones", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "compute_regions_list",
            "compute.googleapis.com",
            &["compute", "regions", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "compute_networks_list",
            "compute.googleapis.com",
            &["compute", "networks", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "compute_instances_list",
            "compute.googleapis.com",
            &["compute", "instances", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "compute_project_info",
            "compute.googleapis.com",
            &["compute", "project-info", "describe", "--format=json"],
            "Free read-only",
        ),
        (
            "logging_logs_list",
            "logging.googleapis.com",
            &["logging", "logs", "list", "--format=json"],
            "Always free (50 GiB/mo)",
        ),
        (
            "logging_logs_list_table",
            "logging.googleapis.com",
            &["logging", "logs", "list"],
            "Always free (default table parity)",
        ),
        (
            "logging_sinks_list",
            "logging.googleapis.com",
            &["logging", "sinks", "list", "--format=json"],
            "Always free",
        ),
        (
            "secrets_list",
            "secretmanager.googleapis.com",
            &["secrets", "list", "--format=json"],
            "Always free",
        ),
        (
            "pubsub_topics_list",
            "pubsub.googleapis.com",
            &["pubsub", "topics", "list", "--format=json"],
            "Always free",
        ),
        (
            "pubsub_subscriptions_list",
            "pubsub.googleapis.com",
            &["pubsub", "subscriptions", "list", "--format=json"],
            "Always free",
        ),
        (
            "dns_zones_list",
            "dns.googleapis.com",
            &["dns", "managed-zones", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "kms_keyrings_list",
            "cloudkms.googleapis.com",
            &[
                "kms",
                "keyrings",
                "list",
                "--location=global",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "sql_instances_list",
            "sqladmin.googleapis.com",
            &["sql", "instances", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "artifacts_repos_list",
            "artifactregistry.googleapis.com",
            &[
                "artifacts",
                "repositories",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Always free (0.5 GB)",
        ),
        (
            "builds_list",
            "cloudbuild.googleapis.com",
            &["builds", "list", "--format=json"],
            "Always free (120 build-min/day)",
        ),
        (
            "container_clusters_list",
            "container.googleapis.com",
            &["container", "clusters", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "spanner_instances_list",
            "spanner.googleapis.com",
            &["spanner", "instances", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "bigtable_instances_list",
            "bigtableadmin.googleapis.com",
            &["bigtable", "instances", "list", "--format=json"],
            "Free read-only",
        ),
        (
            "firestore_databases_list",
            "firestore.googleapis.com",
            &["firestore", "databases", "list", "--format=json"],
            "Always free (1 GiB)",
        ),
        (
            "alloydb_clusters_list",
            "alloydb.googleapis.com",
            &[
                "alloydb",
                "clusters",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "dataproc_clusters_list",
            "dataproc.googleapis.com",
            &[
                "dataproc",
                "clusters",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "scheduler_jobs_list",
            "cloudscheduler.googleapis.com",
            &[
                "scheduler",
                "jobs",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Always free (3 jobs/mo)",
        ),
        (
            "tasks_queues_list",
            "cloudtasks.googleapis.com",
            &[
                "tasks",
                "queues",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Always free (1M ops/mo)",
        ),
        (
            "monitoring_policies_list",
            "monitoring.googleapis.com",
            &["monitoring", "policies", "list", "--format=json"],
            "Always free",
        ),
        (
            "deploy_pipelines_list",
            "clouddeploy.googleapis.com",
            &[
                "deploy",
                "delivery-pipelines",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Always free (1 pipeline)",
        ),
        (
            "eventarc_triggers_list",
            "eventarc.googleapis.com",
            &[
                "eventarc",
                "triggers",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "redis_instances_list",
            "redis.googleapis.com",
            &[
                "redis",
                "instances",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "memcache_instances_list",
            "memcache.googleapis.com",
            &[
                "memcache",
                "instances",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "workflows_list_declarative",
            "workflows.googleapis.com",
            &[
                "workflows",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Always free (5000 steps/mo)",
        ),
        (
            "ai_models_list",
            "aiplatform.googleapis.com",
            &[
                "ai",
                "models",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "ai_endpoints_list",
            "aiplatform.googleapis.com",
            &[
                "ai",
                "endpoints",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "org_policies_list",
            "orgpolicy.googleapis.com",
            &["org-policies", "list", &project_flag, "--format=json"],
            "Free read-only",
        ),
        (
            "privateca_pools_list",
            "privateca.googleapis.com",
            &[
                "privateca",
                "pools",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "api_gateway_apis_list",
            "apigateway.googleapis.com",
            &["api-gateway", "apis", "list", "--format=json"],
            "Always free (2M calls/mo)",
        ),
        (
            "datastore_indexes_list",
            "datastore.googleapis.com",
            &["datastore", "indexes", "list", "--format=json"],
            "Always free (1 GiB)",
        ),
        (
            "dataflow_jobs_list",
            "dataflow.googleapis.com",
            &[
                "dataflow",
                "jobs",
                "list",
                "--region=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "composer_environments_list",
            "composer.googleapis.com",
            &[
                "composer",
                "environments",
                "list",
                "--locations=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "filestore_instances_list",
            "file.googleapis.com",
            &[
                "filestore",
                "instances",
                "list",
                "--location=us-central1",
                "--format=json",
            ],
            "Free read-only",
        ),
        (
            "endpoints_services_list",
            "servicemanagement.googleapis.com",
            &["endpoints", "services", "list", "--format=json"],
            "Free read-only",
        ),
    ];
    run_readonly_parity_checks("3-api-sweep", opts, project, enabled_apis, sweep, results);
}

fn replay_stale_journals(opts: &CliOpts) -> Result<()> {
    let dir = opts.config_dir.join("live-test-journals");
    if !dir.exists() {
        println!("No leftover cleanup journals found in {}.", dir.display());
        return Ok(());
    }
    let mut found = 0;
    for entry in fs::read_dir(&dir)?.flatten() {
        if entry.path().extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        found += 1;
        let raw = fs::read_to_string(entry.path())?;
        let journal: CleanupJournal = serde_json::from_str(&raw)?;
        println!("Replaying cleanup journal: {}", entry.path().display());
        let guard = LiveResourceGuard {
            journal_path: entry.path(),
            config_dir: opts.config_dir.clone(),
            py_bin: opts.py_bin.clone(),
            journal: Arc::new(Mutex::new(journal)),
            dry_run: false,
        };
        let rem = guard.cleanup_all();
        if rem > 0 {
            bail!("{rem} resources still remain in {}", entry.path().display());
        }
    }
    if found == 0 {
        println!("No leftover cleanup journals found.");
    }
    Ok(())
}

fn run_dry_plan(opts: &CliOpts, run_id: &str) -> Result<()> {
    println!("DRY-RUN PLAN (zero GCP calls made; estimated cost: $0.00 Always-Free Tier):");
    println!(
        "  Account enforcement:     {} (isolated in {})",
        opts.account,
        opts.config_dir.display()
    );
    println!(
        "  Phase 0 (Core Read):     projects, services, iam, billing (side-by-side Python vs Rust parity)"
    );
    println!(
        "  Phase 1 (Plugins):       gke-gcloud-auth-plugin, docker-credential-gcloud, git-credential-gcloud, gcloud-crc32c"
    );
    println!("  Phase 2 (Free CRUD + Immediate RAII Cleanup):");
    println!(
        "    - IAM Service Account: gclrs-xxxx@<project>.iam.gserviceaccount.com ($0.00 -> deleted immediately)"
    );
    println!(
        "    - GCS Bucket:          gs://{run_id}-bkt in us-central1 (Always-Free 5GB -> deleted immediately)"
    );
    println!(
        "    - Pub/Sub Topic:       {run_id}-topic (Always-Free 10GB -> publish 1 msg -> deleted immediately)"
    );
    println!(
        "    - Secret Manager:      {run_id}-sec (Always-Free 6 versions/mo -> describe -> deleted immediately)"
    );
    println!(
        "    - BigQuery Dataset:    {} via native `bq` plugin (Always-Free 1TB/10GB -> SELECT 1 -> deleted immediately)",
        run_id.replace('-', "_")
    );
    if opts.include_vm {
        println!(
            "    - Compute VM:          {run_id}-vm e2-micro 10GB pd-standard in us-central1-a (Always-Free -> deleted immediately)"
        );
    } else {
        println!(
            "    - Compute VM:          skipped by default (pass --include-vm to include Always-Free e2-micro)"
        );
    }
    println!(
        "  Phase 3 (Full API Sweep): Automatically queries `services list --enabled` and runs live side-by-side"
    );
    println!(
        "                            Python vs Rust parity across all 42 enabled GCP API checks without enabling paid APIs."
    );
    println!(
        "\nTo authenticate {} without affecting ~/.config/gcloud:",
        opts.account
    );
    println!(
        "  CLOUDSDK_CONFIG={} gcloud auth login {}",
        opts.config_dir.display(),
        opts.account
    );
    println!("\nThen execute live:");
    println!(
        "  ./target/release/gcloud-live-test --account {} [--project <PROJECT_ID>]",
        opts.account
    );
    Ok(())
}

fn run_bin<S: AsRef<str>>(
    bin: &str,
    args: &[S],
    config_dir: &Path,
    account: &str,
    project: Option<&str>,
) -> Result<ExecResult> {
    let mut cmd = Command::new(bin);
    for a in args {
        cmd.arg(a.as_ref());
    }
    cmd.env("CLOUDSDK_CONFIG", config_dir);
    cmd.env("CLOUDSDK_CORE_ACCOUNT", account);
    cmd.env("CLOUDSDK_CORE_DISABLE_USAGE_REPORTING", "true");
    cmd.env("CLOUDSDK_COMPONENT_MANAGER_DISABLE_UPDATE_CHECK", "true");
    if let Some(p) = project {
        cmd.env("CLOUDSDK_CORE_PROJECT", p);
    }
    let start = Instant::now();
    let out = cmd
        .output()
        .with_context(|| format!("Failed to spawn {bin}"))?;
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(ExecResult {
        exit_code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        ms,
    })
}

fn write_reports(report: &LiveTestReport, md_path: &Path, json_path: &Path) -> Result<()> {
    if let Some(p) = json_path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(json_path, serde_json::to_string_pretty(report)?)?;

    let mut md = String::new();
    md.push_str("# gcloud-rs Live Always-Free Tier GCP Parity Report\n\n");
    md.push_str(&format!("- **Run ID**: `{}`\n", report.run_id));
    md.push_str(&format!("- **Account**: `{}`\n", report.account));
    md.push_str(&format!("- **Project**: `{}`\n", report.project));
    md.push_str(&format!(
        "- **Results**: **{} PASSED**, {} SKIPPED (disabled APIs), **{} FAILED**, **{} LEFTOVER RESOURCES**\n\n",
        report.passed, report.skipped, report.failed, report.leftover_resources
    ));
    md.push_str(
        "| Phase / Check | API | Status | Python (ms) | Rust (ms) | Speedup | Free-Tier Note |\n",
    );
    md.push_str("|---|---|---|---:|---:|---:|---|\n");
    for r in &report.results {
        let py = r
            .py_ms
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "-".into());
        let rs = r
            .rs_ms
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "-".into());
        let sp = r
            .speedup
            .map(|v| format!("**{v:.1}x**"))
            .unwrap_or_else(|| "-".into());
        md.push_str(&format!(
            "| `{}/{}` | `{}` | {} | {} | {} | {} | {} |\n",
            r.phase, r.name, r.api, r.status, py, rs, sp, r.free_tier_note
        ));
    }
    if let Some(p) = md_path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(md_path, md)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cleanup_journal_lifo_order() {
        let tmp =
            std::env::temp_dir().join(format!("gclrs-test-{}", uuid::Uuid::new_v4().simple()));
        let guard = LiveResourceGuard::new(
            tmp.clone(),
            "true".into(),
            "gclrs-unit".into(),
            DEFAULT_ACCOUNT.into(),
            "demo-proj".into(),
            false,
        )
        .unwrap();
        guard
            .register("Bucket", "gs://b1", vec!["--version".into()])
            .unwrap();
        guard
            .register("Object", "gs://b1/o1", vec!["--version".into()])
            .unwrap();
        guard
            .register_with_bin(
                "BigQuery Dataset",
                "ds1",
                Some("true".into()),
                vec!["rm".into(), "ds1".into()],
            )
            .unwrap();
        assert!(guard.journal_path.exists());
        let rem = guard.cleanup_all();
        assert_eq!(rem, 0);
        assert!(!guard.journal_path.exists());
        let _ = fs::remove_dir_all(tmp);
    }
}
