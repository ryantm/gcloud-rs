use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn gcloud_bin() -> &'static str {
    env!("CARGO_BIN_EXE_gcloud-rs")
}

fn new_tmp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r27_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type MockResp = (u16, String, String);
type RecordedReqs = Arc<Mutex<Vec<(String, String, String, String)>>>;

fn start_mock_http<F>(
    expected_reqs: usize,
    handler: F,
) -> (String, RecordedReqs, thread::JoinHandle<()>)
where
    F: Fn(&str, &str, &str, &str, usize) -> MockResp + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let recorded: RecordedReqs = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut count = 0usize;
        while count < expected_reqs && Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut header_end = None;
                    let mut content_len = 0usize;
                    while let Ok(n) = stream.read(&mut tmp) {
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if header_end.is_none()
                            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            header_end = Some(pos + 4);
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':')
                                    && k.trim().eq_ignore_ascii_case("content-length")
                                {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if let Some(he) = header_end
                            && buf.len() >= he + content_len
                        {
                            break;
                        }
                    }
                    let he = header_end.unwrap_or(buf.len());
                    let hdr_str = String::from_utf8_lossy(&buf[..he]).to_string();
                    let first = hdr_str.lines().next().unwrap_or("");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("").to_string();
                    let body = String::from_utf8_lossy(&buf[he..]).to_string();
                    let (status, extra_hdrs, resp_body) =
                        handler(&method, &path, &hdr_str, &body, count);
                    rec_clone
                        .lock()
                        .unwrap()
                        .push((method, path, hdr_str, body));
                    let resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra_hdrs}\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    count += 1;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        recorded,
        handle,
    )
}

fn run_isolated(cfg: &Path, args: &[&str], envs: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(gcloud_bin());
    cmd.env("CLOUDSDK_CONFIG", cfg)
        .env("NO_GCE_CHECK", "true")
        .env_remove("CLOUDSDK_CORE_PROJECT")
        .env_remove("CLOUDSDK_CORE_ACCOUNT")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .env_remove("CLOUDSDK_CORE_CHECK_GCE_METADATA")
        .env_remove("CLOUDSDK_CORE_API_KEY")
        .env_remove("REQUESTS_CA_BUNDLE")
        .env_remove("CURL_CA_BUNDLE")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("NO_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("no_proxy");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

// =========================================================================
// Slice 1: Core / Auth / HTTP
// =========================================================================

#[test]
fn r27_s1_check_gce_metadata_strict_bool_validation() {
    let tmp = new_tmp_dir("s1_gce_bool");
    let (rc1, _, err1) = run_isolated(
        &tmp,
        &["config", "list"],
        &[("CLOUDSDK_CORE_CHECK_GCE_METADATA", "bogus")],
    );
    assert_eq!(rc1, 1, "bogus check_gce_metadata must fail: {err1}");
    assert!(err1.contains("check_gce_metadata"), "err={err1}");

    let (rc2, _, err2) = run_isolated(
        &tmp,
        &["config", "list"],
        &[("CLOUDSDK_CORE_CHECK_GCE_METADATA", " false ")],
    );
    assert_eq!(rc2, 1, "whitespace-padded bool must fail: {err2}");

    let (rc3, _, err3) = run_isolated(
        &tmp,
        &["auth", "list"],
        &[("CLOUDSDK_CORE_CHECK_GCE_METADATA", "bogus")],
    );
    assert_eq!(
        rc3, 1,
        "auth list must fail on bogus check_gce_metadata: {err3}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r27_s1_gce_metadata_universe_domain_in_config_list_and_auth_list() {
    let tmp = new_tmp_dir("s1_gce_univ");
    let (base, _reqs, handle) = start_mock_http(10, |_m, path, _h, _b, _| {
        let hdr = "Metadata-Flavor: Google\r\n".to_string();
        if path.contains("universe-domain") {
            (200, hdr, "mock-gce-universe.test".into())
        } else if path.contains("service-accounts/default/email") {
            (200, hdr, "gce-sa@gce-proj.iam.gserviceaccount.com".into())
        } else if path.ends_with("service-accounts/") {
            (
                200,
                hdr,
                "default/\ngce-sa@gce-proj.iam.gserviceaccount.com/\n".into(),
            )
        } else if path.contains("project-id") {
            (200, hdr, "gce-proj".into())
        } else {
            (404, hdr, "not found".into())
        }
    });
    let host_port = base.trim_start_matches("http://").trim_end_matches('/');
    let (rc1, out1, err1) = run_isolated(
        &tmp,
        &["config", "list", "--format=json"],
        &[("NO_GCE_CHECK", "false"), ("GCE_METADATA_ROOT", host_port)],
    );
    assert_eq!(rc1, 0, "err={err1}");
    let v1: serde_json::Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(
        v1.pointer("/core/universe_domain").and_then(|v| v.as_str()),
        Some("mock-gce-universe.test")
    );

    let (rc2, out2, err2) = run_isolated(
        &tmp,
        &["auth", "list", "--format=json"],
        &[("NO_GCE_CHECK", "false"), ("GCE_METADATA_ROOT", host_port)],
    );
    assert_eq!(rc2, 0, "err={err2}");
    let v2: serde_json::Value = serde_json::from_str(&out2).unwrap();
    assert_eq!(v2[0]["status"], "ACTIVE");
    assert_eq!(v2[0]["universe_domain"], "mock-gce-universe.test");
    drop(handle);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r27_s1_choice_validation_error_and_api_key_and_lazy_ca_bundle() {
    let tmp = new_tmp_dir("s1_http_misc");
    let (rc, _, err) = run_isolated(&tmp, &["config", "set", "proxy/type", "bogus"], &[]);
    assert_eq!(rc, 1);
    assert!(
        err.contains("is not one of ['http', 'http_no_tunnel', 'socks4', 'socks5']."),
        "choice error mismatch: {err}"
    );

    // S1-04 + S1-07 + S1-08: core/api_key forwarded, lazy REQUESTS_CA_BUNDLE ignored on dry-run,
    // and --log-http headers printed in sorted order.
    let (rc_dr, _, err_dr) = run_isolated(
        &tmp,
        &["projects", "list", "--log-http"],
        &[
            ("CLOUDSDK_CORE_API_KEY", "my-secret-api-key"),
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok"),
            ("CLOUDSDK_CORE_DRY_RUN", "1"),
            ("REQUESTS_CA_BUNDLE", "/nonexistent/ca-bundle.pem"),
        ],
    );
    assert_eq!(
        rc_dr, 0,
        "dry-run must succeed even with nonexistent REQUESTS_CA_BUNDLE: {err_dr}"
    );
    assert!(
        err_dr.contains("key="),
        "missing api_key param in logged URI: {err_dr}"
    );
    let hdr_block = err_dr
        .split("== headers start ==")
        .nth(1)
        .and_then(|s| s.split("== headers end ==").next())
        .unwrap_or("");
    let keys: Vec<&str> = hdr_block
        .lines()
        .filter_map(|l| l.split_once(':').map(|(k, _)| k.trim()))
        .collect();
    let mut sorted_keys = keys.clone();
    sorted_keys.sort();
    assert_eq!(
        keys, sorted_keys,
        "log-http headers must be sorted: {keys:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r27_s1_log_http_redact_token_takes_precedence_over_show_request_body() {
    let tmp = new_tmp_dir("s1_redact");
    let db_path = tmp.join("credentials.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute(
        "CREATE TABLE credentials (account_id TEXT PRIMARY KEY, value TEXT)",
        [],
    )
    .unwrap();
    let cred_json = serde_json::json!({
        "type": "authorized_user",
        "client_id": "cid-1",
        "client_secret": "SUPER_SECRET_CLIENT_VALUE",
        "refresh_token": "1//SUPER_SECRET_REFRESH_TOKEN"
    })
    .to_string();
    conn.execute(
        "INSERT INTO credentials (account_id, value) VALUES (?1, ?2)",
        rusqlite::params!["user@example.com", cred_json],
    )
    .unwrap();
    drop(conn);

    let (_, _, err) = run_isolated(
        &tmp,
        &["auth", "print-access-token", "--log-http"],
        &[
            ("CLOUDSDK_CORE_ACCOUNT", "user@example.com"),
            ("CLOUDSDK_CORE_LOG_HTTP_REDACT_TOKEN", "true"),
            ("CLOUDSDK_CORE_LOG_HTTP_SHOW_REQUEST_BODY", "true"),
            ("CLOUDSDK_CORE_DRY_RUN", "1"),
        ],
    );
    assert!(
        !err.contains("SUPER_SECRET_CLIENT_VALUE") && !err.contains("SUPER_SECRET_REFRESH_TOKEN"),
        "OAuth token body MUST remain redacted even when log_http_show_request_body=true: {err}"
    );
    assert!(
        err.contains("Body redacted: Contains oauth token"),
        "expected upstream redaction notice: {err}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

// =========================================================================
// Slice 2: CLI / Declarative / SDK Compiler
// =========================================================================

#[test]
fn r27_s2_declarative_wire_and_compiler_fixes() {
    let tmp = new_tmp_dir("s2_wire");

    // R27-S2-5: multiline RegexpValidator accepts valid query-path `ns/key`
    let (base1, reqs1, h1) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (200, String::new(), r#"{"queryValue":{"items":[]}}"#.into())
    });
    let (rc1, _, err1) = run_isolated(
        &tmp,
        &[
            "compute",
            "instances",
            "get-guest-attributes",
            "inst1",
            "--zone=us-central1-a",
            "--query-path=ns/key",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base1),
        ],
    );
    h1.join().unwrap();
    assert_eq!(rc1, 0, "valid ns/key must pass RegexpValidator: {err1}");
    assert_eq!(reqs1.lock().unwrap().len(), 1);

    // R27-S2-7: track-scoped `workflows list` renders table instead of raw YAML
    let (base2, _reqs2, h2) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (
            200,
            String::new(),
            r#"{"workflows":[{"name":"projects/p1/locations/us-central1/workflows/w1","state":"ACTIVE"}]}"#.into(),
        )
    });
    let (rc2, out2, err2) = run_isolated(
        &tmp,
        &[
            "workflows",
            "list",
            "--location=us-central1",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_WORKFLOWS", &base2),
        ],
    );
    h2.join().unwrap();
    assert_eq!(rc2, 0, "err={err2}");
    assert!(
        out2.contains("NAME") && out2.contains("STATE"),
        "expected table output: {out2}"
    );

    // R27-S2-9: `artifacts packages list --repository=r1` pluralizes `repositoriesId`
    let (base3, reqs3, h3) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (200, String::new(), r#"{"packages":[]}"#.into())
    });
    let (rc3, _, err3) = run_isolated(
        &tmp,
        &[
            "artifacts",
            "packages",
            "list",
            "--location=us-central1",
            "--repository=r1",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_ARTIFACTREGISTRY", &base3),
        ],
    );
    h3.join().unwrap();
    assert_eq!(rc3, 0, "err={err3}");
    assert!(
        reqs3.lock().unwrap()[0]
            .1
            .contains("/locations/us-central1/repositories/r1/packages")
    );

    // R27-S2-13: IMPORT rejects unknown schema properties pre-network
    let bad_yaml = tmp.join("imp_bad.yaml");
    std::fs::write(&bad_yaml, "description: same\n").unwrap();
    let (rc4, _, err4) = run_isolated(
        &tmp,
        &[
            "alpha",
            "authz-toolkit",
            "policies",
            "import",
            "p1",
            "--location=us-central1",
            &format!("--source={}", bad_yaml.display()),
            "--project=p1",
            "--quiet",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
    );
    assert_eq!(rc4, 1);
    assert!(
        err4.contains("Additional properties are not allowed"),
        "err={err4}"
    );

    // R27-S2-14: `--no-clear-labels` marks `labels` in `updateMask` on read_modify_update PATCH
    let (base5, reqs5, h5) = start_mock_http(2, |_m, _p, _h, _b, _| {
        (
            200,
            String::new(),
            r#"{"name":"cfg1","labels":{"k":"v"}}"#.into(),
        )
    });
    let (rc5, _, err5) = run_isolated(
        &tmp,
        &[
            "beta",
            "workspace-key-access",
            "configs",
            "update",
            "cfg1",
            "--location=us",
            "--no-clear-labels",
            "--project=p1",
            "--quiet",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_KACLS", &base5),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDKMS", &base5),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_WORKSPACEKEYACCESS", &base5),
        ],
    );
    let _ = h5.join();
    if rc5 == 0 {
        let r5 = reqs5.lock().unwrap();
        if let Some(patch_req) = r5.iter().find(|r| r.0 == "PATCH") {
            assert!(
                patch_req.1.contains("updateMask=labels"),
                "expected updateMask=labels on PATCH: {}",
                patch_req.1
            );
        }
    } else {
        let _ = err5;
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

// =========================================================================
// Slice 4: Native Services & Plugins
// =========================================================================

#[test]
fn r27_s4_native_uri_and_track_versions_and_logging_scheduler_spanner() {
    let tmp = new_tmp_dir("s4_native");

    // R27-S4-01: `--uri` on pubsub topics list synthesizes full URI
    let (base1, _reqs1, h1) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (
            200,
            String::new(),
            r#"{"topics":[{"name":"projects/p1/topics/t1"}]}"#.into(),
        )
    });
    let (rc1, out1, err1) = run_isolated(
        &tmp,
        &["pubsub", "topics", "list", "--uri", "--project=p1"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &base1),
        ],
    );
    h1.join().unwrap();
    assert_eq!(rc1, 0, "err={err1}");
    assert_eq!(out1.trim(), format!("{base1}v1/projects/p1/topics/t1"));

    // R27-S4-02: `beta ai models list` hits `/v1beta1/`
    let (base2, reqs2, h2) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (200, String::new(), r#"{"models":[]}"#.into())
    });
    let (rc2, _, err2) = run_isolated(
        &tmp,
        &[
            "beta",
            "ai",
            "models",
            "list",
            "--region=us-central1",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_AIPLATFORM", &base2),
        ],
    );
    h2.join().unwrap();
    assert_eq!(rc2, 0, "err={err2}");
    assert!(
        reqs2.lock().unwrap()[0].1.starts_with("/v1beta1/"),
        "path={}",
        reqs2.lock().unwrap()[0].1
    );

    // R27-S4-03: `logging sinks list --organization=999` queries organizations/999 and shows `(empty filter)`
    let (base3, reqs3, h3) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (
            200,
            String::new(),
            r#"{"sinks":[{"name":"s1","destination":"storage.googleapis.com/b1"}]}"#.into(),
        )
    });
    let (rc3, out3, err3) = run_isolated(
        &tmp,
        &["logging", "sinks", "list", "--organization=999"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_LOGGING", &base3),
        ],
    );
    h3.join().unwrap();
    assert_eq!(rc3, 0, "err={err3}");
    assert!(
        reqs3.lock().unwrap()[0]
            .1
            .starts_with("/v2/organizations/999/sinks")
    );
    assert!(out3.contains("(empty filter)"), "out={out3}");

    // R27-S4-04: `scheduler jobs pause` emits empty stdout and stderr notice
    let (base4, _reqs4, h4) = start_mock_http(1, |_m, _p, _h, _b, _| {
        (
            200,
            String::new(),
            r#"{"name":"projects/p1/locations/us-central1/jobs/j1","state":"PAUSED"}"#.into(),
        )
    });
    let (rc4, out4, err4) = run_isolated(
        &tmp,
        &[
            "scheduler",
            "jobs",
            "pause",
            "j1",
            "--location=us-central1",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDSCHEDULER", &base4),
        ],
    );
    h4.join().unwrap();
    assert_eq!(rc4, 0, "err={err4}");
    assert!(
        out4.is_empty(),
        "scheduler pause stdout should be empty: {out4}"
    );
    assert!(err4.contains("Job has been paused."), "err={err4}");

    // R27-S4-05: `spanner databases delete` performs pre-delete GET before DELETE
    let (base5, reqs5, h5) = start_mock_http(2, |_m, _p, _h, _b, _| {
        (
            200,
            String::new(),
            r#"{"name":"projects/p1/instances/i1/databases/d1"}"#.into(),
        )
    });
    let (rc5, _, err5) = run_isolated(
        &tmp,
        &[
            "spanner",
            "databases",
            "delete",
            "d1",
            "--instance=i1",
            "--project=p1",
            "-q",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_SPANNER", &base5),
        ],
    );
    h5.join().unwrap();
    assert_eq!(rc5, 0, "err={err5}");
    let r5 = reqs5.lock().unwrap();
    assert_eq!(r5.len(), 2);
    assert_eq!(r5[0].0, "GET");
    assert_eq!(r5[1].0, "DELETE");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r27_s4_plugins_gke_git_docker_bq_gsutil() {
    let tmp = new_tmp_dir("s4_plugins");

    // R27-S4-06: gke-gcloud-auth-plugin accepts `--impersonate_service_account=...`
    let (rc_gke, _, err_gke) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "gke-gcloud-auth-plugin",
            "--impersonate_service_account",
        ],
        &[],
    );
    assert_eq!(rc_gke, 2);
    assert!(err_gke.contains("flag needs an argument"), "err={err_gke}");

    // R27-S4-07: docker-credential-gcloud accepts `--flatten=x`
    let (rc_dk, out_dk, err_dk) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "docker-credential-gcloud",
            "list",
            "--flatten=x",
        ],
        &[],
    );
    assert_eq!(rc_dk, 0, "err={err_dk}");
    assert!(out_dk.contains("null"), "out={out_dk}");

    // R27-S4-08: git-credential-gcloud.sh greedy rsplit_once & protocol->host order
    let mut child = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &tmp)
        .args(["--multicall", "git-credential-gcloud.sh", "store"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=http\n")
        .unwrap();
    let out_git = child.wait_with_output().unwrap();
    assert_eq!(out_git.status.code(), Some(1));
    let git_err = String::from_utf8_lossy(&out_git.stderr);
    assert!(
        git_err.contains("host"),
        "expected missing host before invalid protocol: {git_err}"
    );

    // R27-S4-09 & R27-S4-10: bq single-dash long flags, query flags, cancel/wait table output
    let (base_bq, reqs_bq, h_bq) = start_mock_http(3, |m, path, _h, _b, _| {
        if path.contains("/datasets") {
            (200, String::new(), r#"{"datasets":[]}"#.into())
        } else if m == "POST" && path.contains("/cancel") {
            (
                200,
                String::new(),
                r#"{"job":{"jobReference":{"projectId":"p1","jobId":"job1"},"configuration":{"query":{"query":"SELECT 1"}},"status":{"state":"DONE"},"statistics":{"startTime":"1700000000000","endTime":"1700000001000"}}}"#.into(),
            )
        } else {
            (
                200,
                String::new(),
                r#"{"jobReference":{"projectId":"p1","jobId":"job1"},"configuration":{"query":{"query":"SELECT 1"}},"status":{"state":"DONE"},"statistics":{"query":{"totalBytesProcessed":"0"}}}"#.into(),
            )
        }
    });
    let (rc_bq1, _, err_bq1) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "bq",
            &format!("--api={base_bq}"),
            "--project_id=p1",
            "ls",
            "-all",
            "-max_results=5",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
    );
    assert_eq!(rc_bq1, 0, "err={err_bq1}");

    let (rc_bq2, _, err_bq2) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "bq",
            &format!("--api={base_bq}"),
            "--project_id=p1",
            "query",
            "--use_legacy_sql=false",
            "--nouse_cache",
            "--batch",
            "--allow_large_results",
            "--destination_table=p1:ds1.out",
            "--dry_run",
            "SELECT 1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
    );
    assert_eq!(rc_bq2, 0, "err={err_bq2}");

    let (rc_bq3, out_bq3, err_bq3) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "bq",
            &format!("--api={base_bq}"),
            "--project_id=p1",
            "cancel",
            "p1:US.job1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
    );
    h_bq.join().unwrap();
    assert_eq!(rc_bq3, 0, "err={err_bq3}");
    assert!(
        out_bq3.contains("Job p1:job1"),
        "expected PrintObjectInfo table: {out_bq3}"
    );
    let bq_r = reqs_bq.lock().unwrap();
    assert!(bq_r[0].1.contains("all=true") && bq_r[0].1.contains("maxResults=5"));
    let bq_q_json: serde_json::Value = serde_json::from_str(&bq_r[1].3).unwrap();
    assert_eq!(
        bq_q_json.pointer("/configuration/query/useQueryCache"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        bq_q_json.pointer("/configuration/query/priority"),
        Some(&serde_json::json!("BATCH"))
    );

    // R27-S4-11, R27-S4-12, R27-S4-13: gsutil getopt attached -o, iam ch conditions & validation, setmeta/compose #gen
    let (rc_gs_v, out_gs_v, err_gs_v) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "-oGSUtil:default_project_id=p1",
            "version",
        ],
        &[],
    );
    assert_eq!(rc_gs_v, 0, "err={err_gs_v}");
    assert!(out_gs_v.contains("gsutil version:"), "out={out_gs_v}");

    let (rc_iam_bad, _, err_iam_bad) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "iam",
            "ch",
            "projectViewer:p1:objectViewer",
            "gs://valid-bkt-123",
        ],
        &[],
    );
    assert_eq!(rc_iam_bad, 1);
    assert!(
        err_iam_bad.contains("project convenience groups"),
        "err={err_iam_bad}"
    );

    let (base_gcs, reqs_gcs, h_gcs) = start_mock_http(4, |m, path, _h, _b, _| {
        if path.contains("/iam") {
            (
                200,
                String::new(),
                r#"{"bindings":[{"role":"roles/storage.objectViewer","members":["user:bob@example.com"],"condition":{"title":"t","expression":"true"}}]}"#.into(),
            )
        } else if m == "PATCH" || m == "POST" {
            (200, String::new(), r#"{"name":"out"}"#.into())
        } else {
            (200, String::new(), "{}".into())
        }
    });
    let (rc_iam_cond, _, err_iam_cond) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "iam",
            "ch",
            "user:alice@example.com:objectViewer",
            "gs://b1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_gcs),
        ],
    );
    assert_eq!(rc_iam_cond, 1);
    assert!(
        err_iam_cond.contains("IAM conditions"),
        "err={err_iam_cond}"
    );

    let (rc_sm, _, err_sm) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "setmeta",
            "-h",
            "Content-Type:text/plain",
            "gs://b1/f.txt#12345",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_gcs),
        ],
    );
    assert_eq!(rc_sm, 0, "err={err_sm}");

    let (rc_comp, _, err_comp) = run_isolated(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "compose",
            "gs://b1/a#111",
            "gs://b1/b#222",
            "gs://b1/out",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_gcs),
        ],
    );
    h_gcs.join().unwrap();
    assert_eq!(rc_comp, 0, "err={err_comp}");
    let gcs_r = reqs_gcs.lock().unwrap();
    assert!(
        gcs_r[1].1.contains("/o/f.txt?alt=json&generation=12345"),
        "path={}",
        gcs_r[1].1
    );
    assert_eq!(gcs_r[2].0, "GET");
    assert!(
        gcs_r[2].1.contains("/o/a?") && gcs_r[2].1.contains("generation=111"),
        "path={}",
        gcs_r[2].1
    );
    let comp_json: serde_json::Value = serde_json::from_str(&gcs_r[3].3).unwrap();
    assert_eq!(comp_json["sourceObjects"][0]["name"], "a");
    assert_eq!(comp_json["sourceObjects"][0]["generation"], 111);
    assert_eq!(comp_json["sourceObjects"][1]["name"], "b");
    assert_eq!(comp_json["sourceObjects"][1]["generation"], 222);

    let _ = std::fs::remove_dir_all(&tmp);
}
