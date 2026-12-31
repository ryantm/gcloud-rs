use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn gcloud_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r17_{prefix}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type CapturedReq = (String, String, Vec<(String, String)>, String);
type MockResp = (u16, Vec<(String, String)>, String);

fn spawn_capture_server(
    responses: Vec<MockResp>,
) -> (
    String,
    Arc<Mutex<Vec<CapturedReq>>>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let captured: Arc<Mutex<Vec<CapturedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);

    let handle = std::thread::spawn(move || {
        for (status, hdrs, body) in responses {
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return,
                }
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_len: usize = 0;
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if header_end.is_none()
                            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            header_end = Some(pos + 4);
                            let hstr = String::from_utf8_lossy(&raw[..pos]);
                            for line in hstr.lines() {
                                if let Some((k, v)) = line.split_once(':')
                                    && k.eq_ignore_ascii_case("content-length")
                                {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if let Some(he) = header_end
                            && raw.len() >= he + content_len
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let he = header_end.unwrap_or(raw.len());
            let head = String::from_utf8_lossy(&raw[..he]).to_string();
            let req_body = String::from_utf8_lossy(&raw[he..]).to_string();
            let mut lines = head.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let mut req_hdrs = Vec::new();
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    req_hdrs.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
                }
            }
            cap_clone
                .lock()
                .unwrap()
                .push((method, path, req_hdrs, req_body));

            let reason = match status {
                200 => "OK",
                400 => "Bad Request",
                403 => "Forbidden",
                404 => "Not Found",
                501 => "Not Implemented",
                _ => "Error",
            };
            let mut resp = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in hdrs {
                resp.push_str(&format!("{k}: {v}\r\n"));
            }
            resp.push_str("\r\n");
            resp.push_str(&body);
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });

    (format!("http://{addr}/"), captured, handle)
}

#[test]
fn r17_s1_ini_strict_interpolation_percent_escape_env_hyphen_and_duration() {
    let cfg = temp_dir("s1_ini");
    std::fs::create_dir_all(cfg.join("configurations")).unwrap();

    // 1. INI [DEFAULT] interpolation & escaping `%` round-trip
    std::fs::write(
        cfg.join("configurations/config_default"),
        "[DEFAULT]\nbase = proj-from-default\n[core]\nproject = %(base)s\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "core/project"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "proj-from-default\n");

    // 2. Malformed INI (missing section header) fails closed on config list
    std::fs::write(
        cfg.join("configurations/config_default"),
        "orphan_key = bad\n",
    )
    .unwrap();
    let bad_ini = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "list"])
        .output()
        .unwrap();
    assert_eq!(bad_ini.status.code(), Some(1));

    // Reset clean config
    std::fs::write(cfg.join("configurations/config_default"), "[core]\n").unwrap();

    // 3. Hyphenated section env var preserves hyphen (`CLOUDSDK_INFRA-MANAGER_LOCATION`)
    let hyphen_env = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_INFRA-MANAGER_LOCATION", "us-central1")
        .args(["config", "get-value", "infra-manager/location"])
        .output()
        .unwrap();
    assert_eq!(hyphen_env.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&hyphen_env.stdout), "us-central1\n");

    // 4. `config set proxy/type ""` & `proxy/type none` rejected (empty/none only exempt for bool props)
    for bad_val in ["", "none"] {
        let bad_pt = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args(["config", "set", "proxy/type", bad_val])
            .output()
            .unwrap();
        assert_eq!(
            bad_pt.status.code(),
            Some(1),
            "expected exit 1 for proxy/type={bad_val:?}"
        );
    }

    // 5. `config set core/custom_ca_certs_file` with literal `%` escapes as `%%` and reads back verbatim
    let pem = cfg.join("a%b.pem");
    std::fs::write(&pem, "pem").unwrap();
    let pem_s = pem.to_string_lossy().to_string();
    let pct_set = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/custom_ca_certs_file", &pem_s])
        .output()
        .unwrap();
    assert_eq!(
        pct_set.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&pct_set.stderr)
    );
    let raw_ini = std::fs::read_to_string(cfg.join("configurations/config_default")).unwrap();
    assert!(raw_ini.contains("a%%b.pem"), "raw_ini={raw_ini}");
    let pct_get = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "core/custom_ca_certs_file"])
        .output()
        .unwrap();
    assert_eq!(pct_get.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&pct_get.stdout),
        format!("{pem_s}\n")
    );

    // 6. `parse_duration_seconds`: bare float `10.5` rejected; `10ns` truncates to 0.0
    assert!(gcloud_core::parse_duration_seconds("10.5", "s").is_err());
    assert_eq!(
        gcloud_core::parse_duration_seconds("10ns", "s").unwrap(),
        0.0
    );

    // 7. HTTP retries 501 (all 5xx)
    let (base_retry, cap_retry, handle_retry) = spawn_capture_server(vec![
        (
            501,
            vec![],
            r#"{"error":{"code":501,"message":"not impl"}}"#.into(),
        ),
        (200, vec![], r#"{"projects":[]}"#.into()),
    ]);
    let out_retry = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base_retry,
        )
        .args(["projects", "list", "--format=json"])
        .output()
        .unwrap();
    handle_retry.join().unwrap();
    assert_eq!(out_retry.status.code(), Some(0));
    assert_eq!(cap_retry.lock().unwrap().len(), 2);

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r17_s2_cli_double_dash_short_flags_hidden_ga_and_regional_endpoints() {
    let cfg = temp_dir("s2_cli");

    // 1. Bare `--` rejected on 0-positional commands
    for args in [
        vec!["projects", "list", "--"],
        vec!["auth", "list", "--"],
        vec!["topic", "--"],
    ] {
        let out = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for {args:?}, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 2. Short flag before subcommand (`gcloud -l storage ls`) rejected with exit 2
    let pre_short = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["-l", "storage", "ls"])
        .output()
        .unwrap();
    assert_eq!(pre_short.status.code(), Some(2));

    // 3. Fabricated `storage rsync -d` rejected with exit 2
    let rsync_d = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["storage", "rsync", "-d", "gs://a", "gs://b"])
        .output()
        .unwrap();
    assert_eq!(rsync_d.status.code(), Some(2));

    // 4. Hidden GA command `gcloud auth describe --help` is accessible in GA
    let auth_desc = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["auth", "describe", "--help"])
        .output()
        .unwrap();
    assert_eq!(
        auth_desc.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&auth_desc.stderr)
    );

    // 5. `beta saas-runtime units list -h` includes `--endpoint-mode`
    let ep_help = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["beta", "saas-runtime", "units", "list", "-h"])
        .output()
        .unwrap();
    assert_eq!(ep_help.status.code(), Some(0));
    let ep_out = String::from_utf8_lossy(&ep_help.stdout);
    assert!(
        ep_out.contains("--endpoint-mode"),
        "missing --endpoint-mode in help:\n{ep_out}"
    );

    // 6. `--flags-file` preserves nested YAML dict instead of silently dropping it
    //    (passing an unknown dict flag `--bogus-dict: {env: prod}` must be rejected with exit 2,
    //    not silently dropped!)
    let ff = cfg.join("flags.yaml");
    std::fs::write(&ff, "--bogus-dict:\n  env: prod\n").unwrap();
    let ff_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            &format!("--flags-file={}", ff.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(
        ff_out.status.code(),
        Some(2),
        "nested yaml flag was silently dropped! stdout={} stderr={}",
        String::from_utf8_lossy(&ff_out.stdout),
        String::from_utf8_lossy(&ff_out.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r17_s3_format_filter_transforms_and_local_commands() {
    let cfg = temp_dir("s3_fmt");

    // 1. `format=diff` rejected with exit 1
    let diff_fmt = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "configurations", "list", "--format=diff"])
        .output()
        .unwrap();
    assert_eq!(diff_fmt.status.code(), Some(1));

    // 2. `value(name.error("boom"))` exits 1 with `boom`
    let err_xf = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=value(name.error(\"boom\"))",
        ])
        .output()
        .unwrap();
    assert_eq!(err_xf.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&err_xf.stderr).contains("boom"));

    // 3. `notnull("x")` rejected with exit 1
    let nn_arg = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=value(name.notnull(\"x\"))",
        ])
        .output()
        .unwrap();
    assert_eq!(nn_arg.status.code(), Some(1));

    // 4. `info --check-certs=example.com` without `--run-diagnostics` exits 2
    let certs = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["info", "--check-certs=example.com"])
        .output()
        .unwrap();
    assert_eq!(certs.status.code(), Some(2));

    // 5. `config get compute/` exits 1 with literal `[SECTION/]PROPERTY` error
    let trailing_slash = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get", "compute/"])
        .output()
        .unwrap();
    assert_eq!(trailing_slash.status.code(), Some(1));

    // 6. `auth print-access-token --lifetime=bad` exits 2
    let bad_lt = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "auth",
            "print-access-token",
            "--lifetime=bad",
            "--impersonate-service-account=a@b.iam.gserviceaccount.com",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_lt.status.code(), Some(2));

    // 7. `auth application-default revoke` exits 0 when ADC file does not exist
    let adc_rev = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["auth", "application-default", "revoke", "--quiet"])
        .output()
        .unwrap();
    assert_eq!(adc_rev.status.code(), Some(0));

    // 8. `auth application-default revoke` refuses to delete service_account ADC (exit 1)
    let adc_path = cfg.join("application_default_credentials.json");
    std::fs::write(
        &adc_path,
        r#"{"type":"service_account","client_email":"sa@p.iam.gserviceaccount.com"}"#,
    )
    .unwrap();
    let adc_sa = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["auth", "application-default", "revoke", "--quiet"])
        .output()
        .unwrap();
    assert_eq!(adc_sa.status.code(), Some(1));
    assert!(
        adc_path.exists(),
        "service_account ADC must not be deleted!"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r17_s4_commands_and_plugins_parity() {
    let cfg = temp_dir("s4_cmds");

    // 1. `compute instances start --async` sends `X-Goog-Api-Version: 2026-11-01` & emits async stderr
    let (base_ce, cap_ce, handle_ce) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"name":"op-1","selfLink":"https://www.googleapis.com/compute/v1/projects/p1/zones/us-central1-a/operations/op-1","status":"RUNNING"}"#.into(),
    )]);
    let ce_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base_ce)
        .args([
            "compute",
            "instances",
            "start",
            "vm1",
            "--zone=us-central1-a",
            "--project=p1",
            "--async",
        ])
        .output()
        .unwrap();
    handle_ce.join().unwrap();
    assert_eq!(ce_out.status.code(), Some(0));
    let ce_err = String::from_utf8_lossy(&ce_out.stderr);
    assert!(
        ce_err.contains("Start instance in progress for ["),
        "stderr={ce_err}"
    );
    let ce_hdrs = &cap_ce.lock().unwrap()[0].2;
    assert!(
        ce_hdrs
            .iter()
            .any(|(k, v)| k == "x-goog-api-version" && v == "2026-11-01"),
        "missing X-Goog-Api-Version: {ce_hdrs:?}"
    );

    // 2. `storage cat -d` prints header to stderr, payload to stdout
    let (base_gcs, _cap_gcs, handle_gcs) =
        spawn_capture_server(vec![(200, vec![], "hello-world".into())]);
    let cat_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_gcs)
        .args(["storage", "cat", "-d", "gs://b1/a.txt"])
        .output()
        .unwrap();
    handle_gcs.join().unwrap();
    assert_eq!(cat_out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&cat_out.stdout), "hello-world");
    assert_eq!(
        String::from_utf8_lossy(&cat_out.stderr),
        "==> gs://b1/a.txt <==\n"
    );

    // 3. `bq ls -j` sends `projection=full` and maps DONE->SUCCESS across 5 columns
    let (base_bq, cap_bq, handle_bq) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"jobs":[{"jobReference":{"jobId":"j1"},"configuration":{"query":{"query":"SELECT 1"}},"status":{"state":"DONE"},"statistics":{"startTime":"1700000000000","endTime":"1700000002000"}}]}"#.into(),
    )]);
    let bq_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_CORE_PROJECT", "p1")
        .args(["--multicall", "bq", &format!("--api={base_bq}"), "ls", "-j"])
        .output()
        .unwrap();
    handle_bq.join().unwrap();
    assert_eq!(bq_out.status.code(), Some(0));
    let bq_stdout = String::from_utf8_lossy(&bq_out.stdout);
    assert!(bq_stdout.contains("Job Type"), "bq stdout={bq_stdout}");
    assert!(bq_stdout.contains("SUCCESS"), "bq stdout={bq_stdout}");
    assert!(bq_stdout.contains("0:00:02"), "bq stdout={bq_stdout}");
    assert!(
        cap_bq.lock().unwrap()[0].1.contains("projection=full"),
        "path={}",
        cap_bq.lock().unwrap()[0].1
    );

    // 4. `gsutil stat -q` rejects `-q` with exit 1
    let gsu_stat = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "gsutil", "stat", "-q", "gs://b1/a.txt"])
        .output()
        .unwrap();
    assert_eq!(gsu_stat.status.code(), Some(1));

    // 5. `git-credential-gcloud --no-ignore-unknown erase` exits 1
    let git_unk = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "--multicall",
            "git-credential-gcloud",
            "--no-ignore-unknown",
            "erase",
        ])
        .output()
        .unwrap();
    assert_eq!(git_unk.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&git_unk.stderr)
            .contains("Unexpected method [erase]. One of [get, store] expected."),
        "stderr={}",
        String::from_utf8_lossy(&git_unk.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
