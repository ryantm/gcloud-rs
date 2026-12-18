mod fuzzer;

use anyhow::{Context, Result};
use gcloud_mock_internet::{MockGCloudInternet, RecordedExchange};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use walkdir::WalkDir;

#[derive(Debug, Deserialize)]
struct SuiteFile {
    suite: String,
    #[serde(default)]
    cases: Vec<ParityCase>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ParityCase {
    pub name: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub seed_project: Option<String>,
    #[serde(default)]
    pub seed_account: Option<String>,
    #[serde(default)]
    pub seed_zone: Option<String>,
    #[serde(default)]
    pub seed_config: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub use_token_file: bool,
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub check_stdout: bool,
    #[serde(default = "default_true")]
    pub check_stderr: bool,
    #[serde(default = "default_true")]
    pub check_wire_bytes: bool,
    #[serde(default)]
    pub check_config_files: bool,
    /// Optional multi-step setup commands executed before the tested command on both clients
    #[serde(default)]
    pub setup_cmds: Vec<Vec<String>>,
    /// Run Rust only once (used for fault-injection retry tests that intentionally sleep on backoff)
    #[serde(default)]
    pub single_iter: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug)]
struct RunCapture {
    exit_code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exchanges: Vec<RecordedExchange>,
    duration_us: u128,
    config_files: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
struct CaseResult {
    suite: String,
    name: String,
    args: Vec<String>,
    passed: bool,
    exit_parity: bool,
    stdout_parity: bool,
    stderr_parity: bool,
    wire_byte_parity: bool,
    config_parity: bool,
    wire_exchanges: usize,
    py_ms: f64,
    rs_ms: f64,
    speedup: f64,
    diffs: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ParityReport {
    sdk_version: String,
    python_version: String,
    total_cases: usize,
    passed_cases: usize,
    failed_cases: usize,
    wire_tested_cases: usize,
    wire_byte_exact_cases: usize,
    median_py_ms: f64,
    median_rs_ms: f64,
    median_speedup: f64,
    mean_speedup: f64,
    max_speedup: f64,
    results: Vec<CaseResult>,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut suites_dir = PathBuf::from("parity/suites");
    let mut py_bin = "gcloud".to_string();
    let mut rs_bin = PathBuf::from("target/release/gcloud-rs");
    let mut filter_name: Option<String> = None;
    let mut report_json: Option<PathBuf> = None;
    let mut report_md: Option<PathBuf> = None;
    let mut rs_iters: usize = 5;
    let mut fuzz_registry: Option<usize> = None;
    let mut fuzz_mode = "list".to_string();
    let mut registry_path = PathBuf::from("registry/compiled/gcloud-registry.bin.zst");

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--suites" => {
                i += 1;
                suites_dir = PathBuf::from(&args[i]);
            }
            "--py-bin" => {
                i += 1;
                py_bin = args[i].clone();
            }
            "--rs-bin" => {
                i += 1;
                rs_bin = PathBuf::from(&args[i]);
            }
            "--filter" => {
                i += 1;
                filter_name = Some(args[i].clone());
            }
            "--report-json" => {
                i += 1;
                report_json = Some(PathBuf::from(&args[i]));
            }
            "--report-md" => {
                i += 1;
                report_md = Some(PathBuf::from(&args[i]));
            }
            "--rs-iters" => {
                i += 1;
                rs_iters = args[i].parse().unwrap_or(5);
            }
            "--fuzz-registry" => {
                i += 1;
                fuzz_registry = Some(args[i].parse().unwrap_or(20));
            }
            "--fuzz-mode" => {
                i += 1;
                fuzz_mode = args[i].clone();
            }
            "--registry" => {
                i += 1;
                registry_path = PathBuf::from(&args[i]);
            }
            other => anyhow::bail!("Unknown flag: {other}"),
        }
        i += 1;
    }

    if !rs_bin.exists() {
        anyhow::bail!(
            "Rust binary not found at {}. Run `cargo build --release -p gcloud-cli` first.",
            rs_bin.display()
        );
    }

    let (sdk_version, python_version, component_versions_env) =
        detect_python_gcloud_versions(&py_bin)?;
    println!("==========================================================================");
    println!("  gcloud-rs Byte-for-Byte Differential Parity & Benchmark Harness");
    println!("  Python gcloud: {sdk_version} (python/{python_version})");
    println!("  Rust binary:   {}", rs_bin.display());
    println!("==========================================================================");

    // Start local Mock GCloud Internet
    let mock_dir = tempfile::tempdir()?;
    let ca_path = mock_dir.path().join("mock-gcloud-ca.pem");
    let mock = MockGCloudInternet::start("127.0.0.1:0")?;
    mock.ca.write_ca_pem(&ca_path)?;
    println!(
        "  Mock GCloud Internet listening on {} (CA: {})\n",
        mock.addr,
        ca_path.display()
    );

    let inv_re = Regex::new(r"invocation-id/[0-9a-f]{32}").unwrap();
    let mut results: Vec<CaseResult> = Vec::new();

    let mut all_cases: Vec<(String, ParityCase)> = Vec::new();
    if let Some(fuzz_n) = fuzz_registry {
        println!(
            "  Registry Fuzzer Mode: {} (limit: {}, registry: {})\n",
            fuzz_mode,
            if fuzz_n == 0 {
                "ALL".to_string()
            } else {
                fuzz_n.to_string()
            },
            registry_path.display()
        );
        all_cases = fuzzer::generate_fuzz_cases(&registry_path, &fuzz_mode, fuzz_n)?;
    } else {
        // Load all TOML suites
        let mut suite_paths: Vec<PathBuf> = WalkDir::new(&suites_dir)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && e.path().extension().and_then(|s| s.to_str()) == Some("toml")
            })
            .map(|e| e.into_path())
            .collect();
        suite_paths.sort();

        for sp in suite_paths {
            let raw =
                fs::read_to_string(&sp).with_context(|| format!("Reading {}", sp.display()))?;
            let suite: SuiteFile =
                toml::from_str(&raw).with_context(|| format!("Parsing {}", sp.display()))?;
            for case in suite.cases {
                all_cases.push((suite.suite.clone(), case));
            }
        }
    }

    for (suite_name, case) in &all_cases {
        if let Some(ref flt) = filter_name
            && !case.name.contains(flt)
            && !suite_name.contains(flt)
        {
            continue;
        }

        let res = run_parity_case(
            suite_name,
            case,
            &py_bin,
            &rs_bin,
            &mock,
            &ca_path,
            &sdk_version,
            &python_version,
            &component_versions_env,
            &inv_re,
            rs_iters,
        )?;

        let status_tag = if res.passed { "PASS" } else { "FAIL" };
        let wire_tag = if res.wire_exchanges > 0 {
            if res.wire_byte_parity {
                format!("wire:{}req EXACT", res.wire_exchanges)
            } else {
                format!("wire:{}req DIFF", res.wire_exchanges)
            }
        } else {
            "local".to_string()
        };
        println!(
            "[{status_tag}] {:<36} py={:>7.2}ms  rs={:>6.2}ms  speedup={:>7.1}x  ({wire_tag})",
            format!("{}/{}", res.suite, res.name),
            res.py_ms,
            res.rs_ms,
            res.speedup
        );
        if !res.passed {
            for d in &res.diffs {
                println!("       -> {d}");
            }
        }
        results.push(res);
    }

    let total = results.len();
    let passed = results.iter().filter(|r| r.passed).count();
    let failed = total - passed;
    let wire_tested = results.iter().filter(|r| r.wire_exchanges > 0).count();
    let wire_exact = results
        .iter()
        .filter(|r| r.wire_exchanges > 0 && r.wire_byte_parity)
        .count();

    let mut py_times: Vec<f64> = results.iter().map(|r| r.py_ms).collect();
    let mut rs_times: Vec<f64> = results.iter().map(|r| r.rs_ms).collect();
    let mut speedups: Vec<f64> = results.iter().map(|r| r.speedup).collect();
    py_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    rs_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    speedups.sort_by(|a, b| a.partial_cmp(b).unwrap());

    let median = |v: &[f64]| if v.is_empty() { 0.0 } else { v[v.len() / 2] };
    let mean_speedup = if speedups.is_empty() {
        0.0
    } else {
        speedups.iter().sum::<f64>() / speedups.len() as f64
    };
    let max_speedup = speedups.last().copied().unwrap_or(0.0);

    let report = ParityReport {
        sdk_version,
        python_version,
        total_cases: total,
        passed_cases: passed,
        failed_cases: failed,
        wire_tested_cases: wire_tested,
        wire_byte_exact_cases: wire_exact,
        median_py_ms: median(&py_times),
        median_rs_ms: median(&rs_times),
        median_speedup: median(&speedups),
        mean_speedup,
        max_speedup,
        results,
    };

    println!("\n==========================================================================");
    println!(
        "  SUMMARY: {}/{} PASSED ({} FAILED) | Wire Byte-Exact: {}/{}",
        report.passed_cases,
        report.total_cases,
        report.failed_cases,
        report.wire_byte_exact_cases,
        report.wire_tested_cases
    );
    println!(
        "  SPEED:   median py={:.2}ms | median rs={:.2}ms | median={:.1}x | mean={:.1}x | max={:.1}x",
        report.median_py_ms,
        report.median_rs_ms,
        report.median_speedup,
        report.mean_speedup,
        report.max_speedup
    );
    println!("==========================================================================");

    if let Some(ref p) = report_json {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, serde_json::to_string_pretty(&report)?)?;
    }
    if let Some(ref p) = report_md {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, render_markdown_report(&report))?;
    }

    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_parity_case(
    suite_name: &str,
    case: &ParityCase,
    py_bin: &str,
    rs_bin: &Path,
    mock: &MockGCloudInternet,
    ca_path: &Path,
    sdk_version: &str,
    python_version: &str,
    component_versions_env: &str,
    inv_re: &Regex,
    rs_iters: usize,
) -> Result<CaseResult> {
    let py_tmp = tempfile::tempdir()?;
    let rs_tmp = tempfile::tempdir()?;
    seed_workspace(py_tmp.path(), case)?;
    seed_workspace(rs_tmp.path(), case)?;

    // Run optional setup commands on each isolated workspace
    for setup in &case.setup_cmds {
        let _ = run_single_client(
            py_bin,
            setup,
            py_tmp.path(),
            mock,
            ca_path,
            case,
            None,
            None,
            None,
        )?;
        let _ = run_single_client(
            &rs_bin.to_string_lossy(),
            setup,
            rs_tmp.path(),
            mock,
            ca_path,
            case,
            Some(sdk_version),
            Some(python_version),
            Some(component_versions_env),
        )?;
    }

    // 1. Run Python gcloud
    mock.reset_for_run();
    let py_cap = run_single_client(
        py_bin,
        &case.args,
        py_tmp.path(),
        mock,
        ca_path,
        case,
        None,
        None,
        None,
    )?;

    // 2. Run Rust gcloud-rs (first capture for exact parity check)
    mock.reset_for_run();
    let rs_cap = run_single_client(
        &rs_bin.to_string_lossy(),
        &case.args,
        rs_tmp.path(),
        mock,
        ca_path,
        case,
        Some(sdk_version),
        Some(python_version),
        Some(component_versions_env),
    )?;

    // Measure median Rust execution time across rs_iters for clean timing
    let mut rs_durs = vec![rs_cap.duration_us];
    if case.setup_cmds.is_empty() && !case.check_config_files && !case.single_iter && rs_iters > 1 {
        for _ in 1..rs_iters {
            let bench_tmp = tempfile::tempdir()?;
            seed_workspace(bench_tmp.path(), case)?;
            mock.reset_for_run();
            let c = run_single_client(
                &rs_bin.to_string_lossy(),
                &case.args,
                bench_tmp.path(),
                mock,
                ca_path,
                case,
                Some(sdk_version),
                Some(python_version),
                Some(component_versions_env),
            )?;
            rs_durs.push(c.duration_us);
        }
        rs_durs.sort();
    }
    let rs_median_us = rs_durs[rs_durs.len() / 2];

    let mut diffs = Vec::new();
    let exit_parity = py_cap.exit_code == rs_cap.exit_code;
    if !exit_parity {
        diffs.push(format!(
            "EXIT CODE mismatch: py={} rs={}",
            py_cap.exit_code, rs_cap.exit_code
        ));
    }

    let stdout_parity = if case.check_stdout {
        if py_cap.stdout == rs_cap.stdout {
            true
        } else {
            diffs.push(format!(
                "STDOUT mismatch:\n  PY: {:?}\n  RS: {:?}",
                String::from_utf8_lossy(&py_cap.stdout),
                String::from_utf8_lossy(&rs_cap.stdout)
            ));
            false
        }
    } else {
        true
    };

    let stderr_parity = if case.check_stderr {
        if py_cap.stderr == rs_cap.stderr {
            true
        } else {
            diffs.push(format!(
                "STDERR mismatch:\n  PY: {:?}\n  RS: {:?}",
                String::from_utf8_lossy(&py_cap.stderr),
                String::from_utf8_lossy(&rs_cap.stderr)
            ));
            false
        }
    } else {
        true
    };

    let wire_byte_parity = if case.check_wire_bytes {
        compare_wire_exchanges(&py_cap.exchanges, &rs_cap.exchanges, inv_re, &mut diffs)
    } else {
        true
    };

    let config_parity = if case.check_config_files {
        if py_cap.config_files == rs_cap.config_files {
            true
        } else {
            diffs.push(format!(
                "CONFIG FILES mismatch:\n  PY: {:?}\n  RS: {:?}",
                py_cap.config_files, rs_cap.config_files
            ));
            false
        }
    } else {
        true
    };

    let py_ms = py_cap.duration_us as f64 / 1000.0;
    let rs_ms = rs_median_us as f64 / 1000.0;
    let speedup = if rs_ms > 0.0 { py_ms / rs_ms } else { 0.0 };
    let passed = exit_parity && stdout_parity && stderr_parity && wire_byte_parity && config_parity;

    Ok(CaseResult {
        suite: suite_name.to_string(),
        name: case.name.clone(),
        args: case.args.clone(),
        passed,
        exit_parity,
        stdout_parity,
        stderr_parity,
        wire_byte_parity,
        config_parity,
        wire_exchanges: py_cap.exchanges.len(),
        py_ms,
        rs_ms,
        speedup,
        diffs,
    })
}

fn seed_workspace(root: &Path, case: &ParityCase) -> Result<()> {
    let cfg_dir = root.join("gcloud_config");
    let confs = cfg_dir.join("configurations");
    fs::create_dir_all(&confs)?;

    let mut ini = case.seed_config.clone();
    if let Some(ref p) = case.seed_project {
        ini.entry("core".into())
            .or_default()
            .insert("project".into(), p.clone());
    }
    if let Some(ref a) = case.seed_account {
        ini.entry("core".into())
            .or_default()
            .insert("account".into(), a.clone());
    }
    if let Some(ref z) = case.seed_zone {
        ini.entry("compute".into())
            .or_default()
            .insert("zone".into(), z.clone());
    }

    let mut content = String::new();
    let mut first = true;
    for (sec, props) in &ini {
        if props.is_empty() {
            continue;
        }
        if !first {
            content.push('\n');
        }
        first = false;
        content.push_str(&format!("[{sec}]\n"));
        for (k, v) in props {
            content.push_str(&format!("{k} = {v}\n"));
        }
    }
    fs::write(confs.join("config_default"), content)?;
    fs::write(cfg_dir.join("active_config"), "default")?;

    if case.use_token_file {
        fs::write(
            root.join("access_token.txt"),
            "ya29.parity-test-token-12345",
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_single_client(
    bin: &str,
    cmd_args: &[String],
    work_root: &Path,
    mock: &MockGCloudInternet,
    ca_path: &Path,
    case: &ParityCase,
    compat_sdk_version: Option<&str>,
    compat_python_version: Option<&str>,
    compat_comp_versions: Option<&str>,
) -> Result<RunCapture> {
    let cfg_dir = work_root.join("gcloud_config");
    let mut cmd = Command::new(bin);
    cmd.args(cmd_args);
    cmd.env("CLOUDSDK_CONFIG", &cfg_dir);
    cmd.env("CLOUDSDK_CORE_DISABLE_USAGE_REPORTING", "true");
    cmd.env("CLOUDSDK_COMPONENT_MANAGER_DISABLE_UPDATE_CHECK", "true");
    cmd.env("CLOUDSDK_PROXY_TYPE", "http");
    cmd.env("CLOUDSDK_PROXY_ADDRESS", mock.addr.ip().to_string());
    cmd.env("CLOUDSDK_PROXY_PORT", mock.addr.port().to_string());
    cmd.env("CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE", ca_path);
    cmd.env("TERM", "dumb");
    cmd.env("TZ", "UTC");

    if case.use_token_file {
        cmd.env(
            "CLOUDSDK_AUTH_ACCESS_TOKEN_FILE",
            work_root.join("access_token.txt"),
        );
    }
    if let Some(sv) = compat_sdk_version {
        cmd.env("GCLOUD_RS_SDK_VERSION", sv);
    }
    if let Some(pv) = compat_python_version {
        cmd.env("GCLOUD_RS_COMPAT_PYTHON_VERSION", pv);
    }
    if let Some(cv) = compat_comp_versions
        && !cv.is_empty()
    {
        cmd.env("GCLOUD_RS_COMPONENT_VERSIONS", cv);
    }
    for (k, v) in &case.extra_env {
        cmd.env(k, v);
    }

    let start = Instant::now();
    let out = cmd
        .output()
        .with_context(|| format!("Failed to execute {bin}"))?;
    let duration_us = start.elapsed().as_micros();

    let exchanges = mock.recorded_exchanges();
    let config_files = snapshot_config_files(&cfg_dir);

    Ok(RunCapture {
        exit_code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: out.stderr,
        exchanges,
        duration_us,
        config_files,
    })
}

fn snapshot_config_files(cfg_dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Ok(ac) = fs::read_to_string(cfg_dir.join("active_config")) {
        out.insert("active_config".into(), ac.trim().to_string());
    }
    let confs = cfg_dir.join("configurations");
    if let Ok(rd) = fs::read_dir(confs) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Ok(txt) = fs::read_to_string(e.path()) {
                out.insert(format!("configurations/{name}"), txt.trim().to_string());
            }
        }
    }
    out
}

fn compare_wire_exchanges(
    py: &[RecordedExchange],
    rs: &[RecordedExchange],
    inv_re: &Regex,
    diffs: &mut Vec<String>,
) -> bool {
    if py.len() != rs.len() {
        diffs.push(format!(
            "WIRE EXCHANGE COUNT mismatch: py={} rs={}",
            py.len(),
            rs.len()
        ));
        for (idx, e) in py.iter().enumerate() {
            diffs.push(format!("  PY[{idx}]: {} {} {}", e.host, e.method, e.target));
        }
        for (idx, e) in rs.iter().enumerate() {
            diffs.push(format!("  RS[{idx}]: {} {} {}", e.host, e.method, e.target));
        }
        return false;
    }

    let deadline_re = Regex::new(r"instanceDeadline=\d{4}-\d{2}-\d{2}T[0-9%A-Za-z.]+Z").unwrap();
    let mut all_ok = true;
    for (idx, (pe, re)) in py.iter().zip(rs.iter()).enumerate() {
        // 1. Compare raw CONNECT bytes byte-for-byte
        if pe.raw_connect_bytes != re.raw_connect_bytes {
            all_ok = false;
            diffs.push(format!(
                "WIRE[{idx}] CONNECT bytes mismatch:\n  PY: {:?}\n  RS: {:?}",
                pe.raw_connect_bytes
                    .as_deref()
                    .map(|b| String::from_utf8_lossy(b).into_owned()),
                re.raw_connect_bytes
                    .as_deref()
                    .map(|b| String::from_utf8_lossy(b).into_owned())
            ));
        }

        // 2. Compare raw HTTP/1.1 request bytes byte-for-byte
        //    Only per-run random UUID `invocation-id/<32hex>` and wall-clock `instanceDeadline=...`
        //    are normalized after validating exact format.
        let py_str = String::from_utf8_lossy(&pe.raw_request_bytes);
        let rs_str = String::from_utf8_lossy(&re.raw_request_bytes);
        let py_norm = inv_re.replace_all(&py_str, "invocation-id/<UUID>");
        let rs_norm = inv_re.replace_all(&rs_str, "invocation-id/<UUID>");
        let py_norm = deadline_re.replace_all(&py_norm, "instanceDeadline=<DEADLINE>");
        let rs_norm = deadline_re.replace_all(&rs_norm, "instanceDeadline=<DEADLINE>");

        if py_norm.as_bytes() != rs_norm.as_bytes() {
            all_ok = false;
            diffs.push(format!(
                "WIRE[{idx}] HTTP/1.1 RAW BYTES mismatch:\n  PY: {:?}\n  RS: {:?}",
                py_norm, rs_norm
            ));
        }
    }
    all_ok
}

fn detect_python_gcloud_versions(py_bin: &str) -> Result<(String, String, String)> {
    let out = Command::new(py_bin)
        .args(["info", "--format=value(basic.version,basic.python_version)"])
        .env("CLOUDSDK_CORE_DISABLE_USAGE_REPORTING", "true")
        .output()
        .context("Failed to query Python gcloud version")?;
    let s = String::from_utf8_lossy(&out.stdout);
    let mut parts = s.split_whitespace();
    let sdk = parts.next().unwrap_or("594.0.0").to_string();
    let py = parts.next().unwrap_or("3.14.10").to_string();

    let vout = Command::new(py_bin)
        .args(["--version"])
        .env("CLOUDSDK_CORE_DISABLE_USAGE_REPORTING", "true")
        .output()
        .context("Failed to query Python gcloud --version")?;
    let vstr = String::from_utf8_lossy(&vout.stdout);
    let mut comps = Vec::new();
    for line in vstr.lines().skip(1) {
        let mut p = line.split_whitespace();
        if let (Some(k), Some(v)) = (p.next(), p.next()) {
            comps.push(format!("{k}={v}"));
        }
    }
    Ok((sdk, py, comps.join(",")))
}

fn render_markdown_report(r: &ParityReport) -> String {
    let mut md = String::new();
    md.push_str("# gcloud-rs Byte-for-Byte Parity & Benchmark Report\n\n");
    md.push_str(&format!(
        "- **Upstream Google Cloud SDK**: `{}` (`python/{}`)\n",
        r.sdk_version, r.python_version
    ));
    md.push_str(&format!(
        "- **Parity Pass Rate**: **{}/{}** ({:.1}%)\n",
        r.passed_cases,
        r.total_cases,
        if r.total_cases > 0 {
            100.0 * r.passed_cases as f64 / r.total_cases as f64
        } else {
            0.0
        }
    ));
    md.push_str(&format!(
        "- **Wire Byte-for-Byte Exact**: **{}/{}**\n",
        r.wire_byte_exact_cases, r.wire_tested_cases
    ));
    md.push_str(&format!(
        "- **Speedup vs Python gcloud**: **median {:.1}x** (mean {:.1}x, max {:.1}x; median Python `{:.2}ms` vs Rust `{:.2}ms`)\n\n",
        r.median_speedup, r.mean_speedup, r.max_speedup, r.median_py_ms, r.median_rs_ms
    ));
    md.push_str("| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |\n");
    md.push_str("|---|---|---|---|---:|---:|---:|\n");
    for c in &r.results {
        let wire = if c.wire_exchanges == 0 {
            "local".to_string()
        } else if c.wire_byte_parity {
            format!("EXACT ({} req)", c.wire_exchanges)
        } else {
            "DIFF".to_string()
        };
        let out_ok = if c.exit_parity && c.stdout_parity && c.stderr_parity && c.config_parity {
            "EXACT"
        } else {
            "DIFF"
        };
        md.push_str(&format!(
            "| `{}/{}` | `gcloud {}` | {} | {} | {:.2} | {:.2} | **{:.1}x** |\n",
            c.suite,
            c.name,
            c.args.join(" "),
            wire,
            out_ok,
            c.py_ms,
            c.rs_ms,
            c.speedup
        ));
    }
    md
}
