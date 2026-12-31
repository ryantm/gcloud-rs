use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

fn gcloud_bin() -> String {
    env!("CARGO_BIN_EXE_gcloud-rs").to_string()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r15_{}_{}_{}",
        tag,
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

fn spawn_capture_server(
    responses: Vec<(u16, String)>,
) -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<CapturedReq>>>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let handle = std::thread::spawn(move || {
        for (status, body) in responses {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let stream_opt = loop {
                match listener.accept() {
                    Ok((s, _)) => break Some(s),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            break None;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break None,
                }
            };
            let Some(mut stream) = stream_opt else {
                break;
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if header_end.is_none()
                            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            header_end = Some(pos + 4);
                            let hdr_str = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr_str.lines().skip(1) {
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
                    Err(_) => break,
                }
            }
            let he = header_end.unwrap_or(buf.len());
            let head = String::from_utf8_lossy(&buf[..he]).to_string();
            let body_str = String::from_utf8_lossy(&buf[he..]).to_string();
            let mut lines = head.lines();
            let req_line = lines.next().unwrap_or("");
            let mut parts = req_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let headers: Vec<(String, String)> = lines
                .filter_map(|l| {
                    l.split_once(':')
                        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                })
                .collect();
            cap_clone
                .lock()
                .unwrap()
                .push((method, path, headers, body_str));
            let resp = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        captured,
        handle,
    )
}

#[test]
fn r15_s1_ini_colon_and_uppercase_and_property_validators() {
    let cfg = temp_dir("ini_val");
    std::fs::create_dir_all(cfg.join("configurations")).unwrap();
    std::fs::write(cfg.join("active_config"), "default").unwrap();
    std::fs::write(
        cfg.join("configurations/config_default"),
        "[core]\nPROJECT : my-colon-proj\nAccount : alice@example.com\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "core/project"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "my-colon-proj");

    // ExistingAbsoluteFilepath rejects a directory
    let dir_fail = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "core/custom_ca_certs_file",
            cfg.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(dir_fail.status.code(), Some(1));

    // BuildTimeout rejects non-duration
    let bt_fail = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "builds/timeout", "not-a-duration"])
        .output()
        .unwrap();
    assert_eq!(bt_fail.status.code(), Some(1));

    // HumanReadableByteAmount rejects bad string
    let hb_fail = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "storage/parallel_composite_upload_threshold",
            "10ZZZ",
        ])
        .output()
        .unwrap();
    assert_eq!(hb_fail.status.code(), Some(1));

    // EndpointOverride rejects scheme without host
    let ep_fail = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "api_endpoint_overrides/storage",
            "https:///",
        ])
        .output()
        .unwrap();
    assert_eq!(ep_fail.status.code(), Some(1));

    // UserAgentHeaderValue (`metrics/environment`) allows spaces, rejects non-ASCII/newlines
    let ua_ok = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "metrics/environment", "my-app 1.0"])
        .output()
        .unwrap();
    assert_eq!(ua_ok.status.code(), Some(0));
    let ua_bad = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "metrics/environment", "bad\u{00e9}ua"])
        .output()
        .unwrap();
    assert_eq!(ua_bad.status.code(), Some(1));

    // AccessContextManagerOrganization requires digits
    let org_bad = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "access_context_manager/organization",
            "not-digits",
        ])
        .output()
        .unwrap();
    assert_eq!(org_bad.status.code(), Some(1));
}

#[test]
fn r15_s1_external_account_wif_and_impersonation() {
    let cfg = temp_dir("wif");
    let subject_file = cfg.join("subject.jwt");
    std::fs::write(&subject_file, "eyJhbGciOiJub25lIn0.eyJzdWIiOiJ0ZXN0In0.").unwrap();

    let (base, captured, handle) = spawn_capture_server(vec![
        (
            200,
            r#"{"access_token":"sts-tok-123","expires_in":3600,"token_type":"Bearer"}"#.into(),
        ),
        (
            200,
            r#"{"accessToken":"imp-tok-999","expireTime":"2030-01-01T00:00:00Z"}"#.into(),
        ),
    ]);
    let cred_file = cfg.join("wif.json");
    std::fs::write(
        &cred_file,
        serde_json::json!({
            "type": "external_account",
            "audience": "//iam.googleapis.com/projects/123/locations/global/workloadIdentityPools/p/providers/pr",
            "subject_token_type": "urn:ietf:params:oauth:token-type:jwt",
            "token_url": format!("{base}v1/token"),
            "service_account_impersonation_url": format!("{base}v1/projects/-/serviceAccounts/sa@p.iam.gserviceaccount.com:generateAccessToken"),
            "credential_source": {
                "file": subject_file.to_str().unwrap()
            }
        })
        .to_string(),
    )
    .unwrap();

    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE", &cred_file)
        .args(["auth", "print-access-token"])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "imp-tok-999");

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].0, "POST");
    assert!(reqs[0].1.contains("/v1/token"));
    assert!(
        reqs[0]
            .3
            .contains("urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Atoken-exchange")
            || reqs[0]
                .3
                .contains("urn:ietf:params:oauth:grant-type:token-exchange")
    );
    assert_eq!(reqs[1].0, "POST");
    assert!(reqs[1].1.contains(":generateAccessToken"));
    assert!(
        reqs[1]
            .2
            .iter()
            .any(|(k, v)| k == "authorization" && v == "Bearer sts-tok-123")
    );
}

#[test]
fn r15_s1_http_401_refresh_and_retry_and_quota_project_fallback() {
    let cfg = temp_dir("http_401");
    let (base, captured, handle) = spawn_capture_server(vec![
        (
            200,
            r#"{"access_token":"tok-initial","expires_in":3600}"#.into(),
        ),
        (
            401,
            r#"{"error":{"code":401,"message":"Invalid Credentials"}}"#.into(),
        ),
        (
            200,
            r#"{"access_token":"tok-refreshed","expires_in":3600}"#.into(),
        ),
        (200, r#"{"projects":[{"projectId":"p1"}]}"#.into()),
    ]);
    let cred_file = cfg.join("eu.json");
    std::fs::write(
        &cred_file,
        serde_json::json!({
            "type": "external_account_authorized_user",
            "audience": "//iam.googleapis.com/locations/global/workforcePools/wp/providers/p",
            "refresh_token": "r-tok",
            "token_url": format!("{base}v1/oauthtoken"),
            "client_id": "cid",
            "client_secret": "csec"
        })
        .to_string(),
    )
    .unwrap();

    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE", &cred_file)
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .args(["projects", "list", "--format=json"])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 4);
    assert!(
        reqs[1]
            .2
            .iter()
            .any(|(k, v)| k == "authorization" && v == "Bearer tok-initial")
    );
    assert!(
        reqs[3]
            .2
            .iter()
            .any(|(k, v)| k == "authorization" && v == "Bearer tok-refreshed")
    );
}

#[test]
fn r15_s1_lifetime_requires_cli_impersonation_flag() {
    let cfg = temp_dir("lifetime_cfg");
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "auth/impersonate_service_account",
            "sa@proj.iam.gserviceaccount.com",
        ])
        .output()
        .unwrap();
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["auth", "print-access-token", "--lifetime=60"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("lifetime"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn r15_s2_repeated_global_flags_negative_numbers_misplaced_and_non_negatable() {
    let cfg = temp_dir("cli_s2");

    // Repeated --limit validates EVERY occurrence
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["projects", "list", "--limit=bogus", "--limit=1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    // Negative number allowed as flag value, non-number `-1a` rejected
    let bad_neg = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "configurations", "list", "--filter", "-1a"])
        .output()
        .unwrap();
    assert_eq!(bad_neg.status.code(), Some(2));

    // Misplaced subcommand flag before leaf command rejected with exit 2
    let misplaced = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["projects", "--limit=1", "list"])
        .output()
        .unwrap();
    assert_eq!(misplaced.status.code(), Some(2));

    // Non-negatable store_true flag rejected with exit 2
    let non_neg = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["storage", "ls", "--no-all-versions"])
        .output()
        .unwrap();
    assert_eq!(non_neg.status.code(), Some(2));

    // Short help -h clean synopsis without bare `:` or `|`
    let sh = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["projects", "list", "-h"])
        .output()
        .unwrap();
    assert_eq!(sh.status.code(), Some(0));
    let sh_out = String::from_utf8_lossy(&sh.stdout);
    assert!(sh_out.contains("Usage: gcloud projects list"));
    assert!(!sh_out.contains("\n    :"));
}

#[test]
fn r15_s2_flags_file_after_double_dash_and_empty_dict_list() {
    let cfg = temp_dir("flags_file");
    let ff = cfg.join("flags.yaml");
    std::fs::write(&ff, "--labels: {}\n").unwrap();
    // Empty dict expands to `--labels=` (not dropped)
    let out_empty = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--flags-file",
            ff.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out_empty.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out_empty.stderr).contains("--labels"),
        "stderr: {}",
        String::from_utf8_lossy(&out_empty.stderr)
    );

    // `--flags-file` after `--` is still expanded
    let ff2 = cfg.join("flags2.yaml");
    std::fs::write(&ff2, "--format: json\n").unwrap();
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--",
            "--flags-file",
            ff2.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn r15_s3_filter_spaced_ops_format_single_flatten_diff_and_transforms() {
    let cfg = temp_dir("fmt_s3");

    // Spaced operator in filter
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--filter=name =default",
            "--format=value(name)",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "default");

    // --format=diff accepted
    let diff_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "configurations", "list", "--format=diff(name)"])
        .output()
        .unwrap();
    assert_eq!(diff_out.status.code(), Some(0));

    // table[all-box] renders separator lines
    let box_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=table[all-box](name,is_active)",
        ])
        .output()
        .unwrap();
    assert_eq!(box_out.status.code(), Some(0));
    let box_s = String::from_utf8_lossy(&box_out.stdout);
    assert!(box_s.contains('┌') && box_s.contains('└'));

    // New transforms: regex, trailoff, format, group, map, size, encode/decode
    let tx_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=value(name.trailoff(4),name.regex('^def'),name.encode(base64).decode(base64))",
        ])
        .output()
        .unwrap();
    assert_eq!(tx_out.status.code(), Some(0));
    let tx_s = String::from_utf8_lossy(&tx_out.stdout);
    assert!(tx_s.contains("d..."), "stdout: {tx_s}");
    assert!(tx_s.contains("default"), "stdout: {tx_s}");

    // info --anonymize redacts account and project with upstream a..e@e..m format
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/project", "my-secret-proj"])
        .output()
        .unwrap();
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/account", "alice@example.com"])
        .output()
        .unwrap();
    let anon = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["info", "--anonymize"])
        .output()
        .unwrap();
    assert_eq!(anon.status.code(), Some(0));
    let anon_s = String::from_utf8_lossy(&anon.stdout);
    assert!(
        !anon_s.contains("my-secret-proj"),
        "leaked project: {anon_s}"
    );
    assert!(
        !anon_s.contains("alice@example.com"),
        "leaked account: {anon_s}"
    );
    assert!(
        anon_s.contains("a..e@e..m"),
        "expected upstream anonymizer: {anon_s}"
    );
    assert!(
        anon_s.contains("m..j"),
        "expected upstream project anonymizer: {anon_s}"
    );
}

#[test]
fn r15_s4_compute_storage_dict_region_and_plugin_fixes() {
    let cfg = temp_dir("s4");

    // Empty --zones= rejected exit 2
    let cz = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["compute", "instances", "list", "--project=p1", "--zones="])
        .output()
        .unwrap();
    assert_eq!(cz.status.code(), Some(2));

    // storage cat invalid --range rejected pre-HTTP exit 2
    let sc = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["storage", "cat", "gs://b/o", "--range=not-a-range"])
        .output()
        .unwrap();
    assert_eq!(sc.status.code(), Some(2));

    // projects create malformed --labels rejected exit 2
    let pl = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["projects", "create", "p1", "--labels=noequals"])
        .output()
        .unwrap();
    assert_eq!(pl.status.code(), Some(2));

    // Required regions on dataproc/deploy/redis/memcache/ai (upstream exits 1 when unset)
    for args in [
        vec!["dataproc", "clusters", "list", "--project=p1"],
        vec!["deploy", "delivery-pipelines", "list", "--project=p1"],
        vec!["redis", "instances", "list", "--project=p1"],
        vec!["memcache", "instances", "list", "--project=p1"],
        vec!["ai", "models", "list", "--project=p1"],
    ] {
        let out = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "expected exit 1 for {args:?}");
    }

    // gcloud-crc32c exits 1 on no args and rejects invalid bool
    let crc_empty = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "gcloud-crc32c"])
        .output()
        .unwrap();
    assert_eq!(crc_empty.status.code(), Some(1));

    let crc_bad_bool = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "gcloud-crc32c", "-e=yes", "/etc/hosts"])
        .output()
        .unwrap();
    assert_eq!(crc_bad_bool.status.code(), Some(2));

    // docker-credential-gcloud omits ServerURL and accepts version as no-op for non-GCR
    let dc_ver = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "docker-credential-gcloud", "version"])
        .output()
        .unwrap();
    assert_eq!(dc_ver.status.code(), Some(0));

    let mut dc_get = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-tok")
        .args(["--multicall", "docker-credential-gcloud", "get"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    dc_get
        .stdin
        .take()
        .unwrap()
        .write_all(b"us-central1-docker.pkg.dev\n")
        .unwrap();
    let dc_out = dc_get.wait_with_output().unwrap();
    assert_eq!(dc_out.status.code(), Some(0));
    let dc_json: serde_json::Value = serde_json::from_slice(&dc_out.stdout).unwrap();
    assert!(
        dc_json.get("ServerURL").is_none(),
        "unexpected ServerURL: {dc_json}"
    );

    // git-credential-gcloud exit 2 on missing method, exit 1 on missing host/protocol
    let gc_missing = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "git-credential-gcloud"])
        .output()
        .unwrap();
    assert_eq!(gc_missing.status.code(), Some(2));

    let mut gc_bad = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "git-credential-gcloud", "get"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    gc_bad
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=http\nhost=source.developers.google.com\n")
        .unwrap();
    let gc_bad_out = gc_bad.wait_with_output().unwrap();
    assert_eq!(gc_bad_out.status.code(), Some(1));

    // bq unknown flag exits 1 (absl.flags)
    let bq_bad = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "bq", "ls", "--not_a_real_bq_flag"])
        .output()
        .unwrap();
    assert_eq!(bq_bad.status.code(), Some(1));

    // gsutil rejects non-gs:// URLs on cloud-only commands and unknown flags in mb/du/cp
    for args in [
        vec!["--multicall", "gsutil", "ls", "not-a-gs-url"],
        vec!["--multicall", "gsutil", "mb", "--bogus", "gs://b1"],
        vec!["--multicall", "gsutil", "du", "--bogus", "gs://b1"],
        vec!["--multicall", "gsutil", "cp", "--bogus", "a", "gs://b1/a"],
    ] {
        let out = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "expected exit 1 for {args:?}");
    }
}

#[test]
fn r15_s4_bq_query_default_pretty_table_and_gsutil_ls_b() {
    let cfg = temp_dir("bq_gs_mock");

    // bq query default pretty ASCII table (jobs.insert + getQueryResults)
    let (base, _cap, handle) = spawn_capture_server(vec![
        (
            200,
            serde_json::json!({
                "kind": "bigquery#job",
                "jobReference": {"projectId": "p1", "jobId": "job-r15", "location": "US"},
                "status": {"state": "DONE"}
            })
            .to_string(),
        ),
        (
            200,
            serde_json::json!({
                "jobComplete": true,
                "schema": {
                    "fields": [
                        {"name": "x", "type": "INTEGER"},
                        {"name": "label", "type": "STRING"}
                    ]
                },
                "rows": [
                    {"f": [{"v": "42"}, {"v": "hello"}]}
                ]
            })
            .to_string(),
        ),
    ]);
    let bq_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.tok")
        .args([
            "--multicall",
            "bq",
            &format!("--api={base}"),
            "--project_id=p1",
            "query",
            "--use_legacy_sql=false",
            "SELECT 42 AS x, 'hello' AS label",
        ])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_eq!(
        bq_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&bq_out.stderr)
    );
    let bq_s = String::from_utf8_lossy(&bq_out.stdout);
    assert!(bq_s.contains("+----+-------+"), "stdout:\n{bq_s}");
    assert!(bq_s.contains("| 42 | hello |"), "stdout:\n{bq_s}");

    // gsutil ls -b hits bucket metadata endpoint, not object listing
    let (sbase, scap, shandle) = spawn_capture_server(vec![(
        200,
        r#"{"kind":"storage#bucket","name":"my-bkt"}"#.into(),
    )]);
    let gs_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.tok")
        .env("STORAGE_EMULATOR_HOST", &sbase)
        .args(["--multicall", "gsutil", "ls", "-b", "gs://my-bkt"])
        .output()
        .unwrap();
    shandle.join().unwrap();
    assert_eq!(gs_out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&gs_out.stdout), "gs://my-bkt/\n");
    let reqs = scap.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0].1.starts_with("/storage/v1/b/my-bkt?"),
        "path: {}",
        reqs[0].1
    );
}
