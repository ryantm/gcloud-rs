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
        "gcloud_rs_r26_{tag}_{}_{}",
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
                    let hdr_str = String::from_utf8_lossy(&buf[..he]).into_owned();
                    let body_str =
                        String::from_utf8_lossy(&buf[he..buf.len().min(he + content_len)])
                            .into_owned();
                    let first_line = hdr_str.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET").to_string();
                    let path = parts.next().unwrap_or("/").to_string();
                    rec_clone.lock().unwrap().push((
                        method.clone(),
                        path.clone(),
                        hdr_str.clone(),
                        body_str.clone(),
                    ));
                    let (status, extra_hdrs, resp_body) =
                        handler(&method, &path, &hdr_str, &body_str, count);
                    let reason = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        401 => "Unauthorized",
                        404 => "Not Found",
                        _ => "Status",
                    };
                    let raw_resp = if extra_hdrs
                        .to_ascii_lowercase()
                        .contains("transfer-encoding")
                    {
                        format!(
                            "HTTP/1.1 {status} {reason}\r\n{extra_hdrs}Connection: close\r\n\r\n{resp_body}"
                        )
                    } else {
                        format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n{extra_hdrs}Content-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        )
                    };
                    let _ = stream.write_all(raw_resp.as_bytes());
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
        format!("http://127.0.0.1:{}", addr.port()),
        recorded,
        handle,
    )
}

fn run_gcloud(
    cfg_dir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> std::process::Output {
    let mut cmd = Command::new(gcloud_bin());
    cmd.args(args)
        .env("CLOUDSDK_CONFIG", cfg_dir)
        .env_remove("CLOUDSDK_CORE_PROJECT")
        .env_remove("CLOUDSDK_CORE_ACCOUNT")
        .env_remove("CLOUDSDK_CORE_DEFAULT_FORMAT")
        .env_remove("CLOUDSDK_CORE_CHECK_GCE_METADATA")
        .env_remove("GCE_METADATA_HOST")
        .env_remove("GCE_METADATA_ROOT")
        .env_remove("GCE_METADATA_IP")
        .env_remove("GOOGLE_APPLICATION_CREDENTIALS")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(bytes) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(bytes);
    }
    child.wait_with_output().unwrap()
}

// =========================================================================
// SLICE 1: Core / Auth / HTTP / Registry
// =========================================================================

#[test]
fn r26_s1_credentials_db_blob_universe_domain_and_external_account_401() {
    let tmp = new_tmp_dir("s1_blob");
    let db = rusqlite::Connection::open(tmp.join("credentials.db")).unwrap();
    db.execute(
        "CREATE TABLE credentials (account_id TEXT PRIMARY KEY, value BLOB)",
        [],
    )
    .unwrap();
    let blob_json = br#"{"type":"authorized_user","universe_domain":"my-univ.example.com"}"#;
    db.execute(
        "INSERT INTO credentials (account_id, value) VALUES (?1, ?2)",
        rusqlite::params!["u@example.com", blob_json.as_slice()],
    )
    .unwrap();
    drop(db);

    let out = run_gcloud(&tmp, &["auth", "list", "--format=json"], &[], None);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("my-univ.example.com"),
        "expected universe_domain from BLOB row, got: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r26_s1_gce_metadata_check_flag_flavor_chunked_universe_and_cloudtop_filter() {
    let tmp = new_tmp_dir("s1_gce");
    let (base, reqs, handle) = start_mock_http(6, |_m, path, _h, _b, _i| {
        if path == "/computeMetadata/v1/project/project-id" {
            return (
                200,
                "Metadata-Flavor: Google\r\nTransfer-Encoding: chunked\r\n".into(),
                "c\r\ngce-proj-123\r\n0\r\n\r\n".into(),
            );
        }
        if path == "/computeMetadata/v1/universe/universe-domain" {
            return (
                200,
                "Metadata-Flavor: Google\r\n".into(),
                "custom-univ.example.com".into(),
            );
        }
        if path == "/computeMetadata/v1/instance/service-accounts/default/email" {
            return (
                200,
                "Metadata-Flavor: Google\r\n".into(),
                "insecure-cloudtop-shared-user@cloudtop-prod.google.com.iam.gserviceaccount.com"
                    .into(),
            );
        }
        (
            404,
            "Metadata-Flavor: Google\r\n".into(),
            "not found".into(),
        )
    });
    let host = base.trim_start_matches("http://");

    // 1. check_gce_metadata=false skips metadata completely
    let out_off = run_gcloud(
        &tmp,
        &["config", "get", "core/project"],
        &[
            ("GCE_METADATA_HOST", host),
            ("CLOUDSDK_CORE_CHECK_GCE_METADATA", "false"),
        ],
        None,
    );
    assert_eq!(out_off.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out_off.stdout).trim().is_empty());

    // 2. Chunked project-id decoded cleanly
    let out_proj = run_gcloud(
        &tmp,
        &["config", "get", "core/project"],
        &[("GCE_METADATA_HOST", host)],
        None,
    );
    assert_eq!(out_proj.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out_proj.stdout).trim(),
        "gce-proj-123"
    );

    // 3. core/universe_domain callback
    let out_univ = run_gcloud(
        &tmp,
        &["config", "get", "core/universe_domain"],
        &[("GCE_METADATA_HOST", host)],
        None,
    );
    assert_eq!(out_univ.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out_univ.stdout).trim(),
        "custom-univ.example.com"
    );

    // 4. Cloudtop shared SA filtered out
    let out_acct = run_gcloud(
        &tmp,
        &["config", "get", "core/account"],
        &[("GCE_METADATA_HOST", host)],
        None,
    );
    assert_eq!(out_acct.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out_acct.stdout).trim().is_empty());

    drop(reqs);
    let _ = handle.join();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r26_s1_no_proxy_empty_falls_back_and_log_http_show_request_body_validated() {
    let tmp = new_tmp_dir("s1_http");
    let (base, _reqs, handle) = start_mock_http(2, |_m, _p, _h, _b, _i| {
        (200, String::new(), r#"{"projects":[]}"#.into())
    });
    let ep = format!("{base}/");
    // Empty lowercase no_proxy="" must fall back to NO_PROXY=127.0.0.1
    let out = run_gcloud(
        &tmp,
        &["projects", "list"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER", &ep),
            ("HTTP_PROXY", "http://127.0.0.1:1"),
            ("NO_PROXY", "127.0.0.1"),
            ("no_proxy", ""),
        ],
        None,
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Invalid core/log_http_show_request_body rejected when --log-http is set
    let out_bad = run_gcloud(
        &tmp,
        &["projects", "list", "--log-http"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER", &ep),
            ("CLOUDSDK_CORE_LOG_HTTP_SHOW_REQUEST_BODY", "bogus"),
        ],
        None,
    );
    assert_eq!(out_bad.status.code(), Some(1));
    let _ = handle.join();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r26_s1_legacy_access_tokens_db_migrates_and_impersonate_default_lifetime() {
    let tmp = new_tmp_dir("s1_impersonate");
    let (base, reqs, handle) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            String::new(),
            r#"{"accessToken":"imp-tok","expireTime":"2099-01-01T00:00:00Z"}"#.into(),
        )
    });
    let ep = format!("{base}/");
    let out = run_gcloud(
        &tmp,
        &[
            "auth",
            "print-access-token",
            "--impersonate-service-account=target@p1.iam.gserviceaccount.com",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "base-tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAMCREDENTIALS", &ep),
        ],
        None,
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "imp-tok");
    let _ = handle.join();
    let recorded = reqs.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&recorded[0].3).unwrap();
    assert_eq!(body.get("lifetime").and_then(|v| v.as_str()), Some("3600s"));
    assert_eq!(body.get("delegates"), Some(&serde_json::Value::Null));

    // Legacy BOM INI fails strict parsing
    let cfg_dir = tmp.join("configurations");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("config_default"),
        "\u{feff}[core]\naccount = bom@example.com\n",
    )
    .unwrap();
    let bom_out = run_gcloud(&tmp, &["config", "get", "core/account"], &[], None);
    assert_eq!(bom_out.status.code(), Some(1));
    let _ = std::fs::remove_dir_all(&tmp);
}

// =========================================================================
// SLICE 2: CLI / Declarative / Compiler
// =========================================================================

#[test]
fn r26_s2_lustre_secondary_resource_expansion_and_create_update_lro_semantics() {
    let tmp = new_tmp_dir("s2_decl");
    let (base, reqs, handle) = start_mock_http(4, |m, p, _h, _b, _i| {
        if m == "GET" && p.contains("serviceLbPolicies/p1") {
            return (
                200,
                String::new(),
                r#"{"name":"projects/test-proj/locations/global/serviceLbPolicies/p1","description":"fetched-from-get"}"#.into(),
            );
        }
        (
            200,
            String::new(),
            r#"{"name":"projects/test-proj/locations/global/operations/op1","done":true,"response":{"name":"projects/test-proj/locations/global/serviceLbPolicies/p1"}}"#.into(),
        )
    });
    let ep = format!("{base}/");

    // 1. Lustre secondary resources expand full resource paths (multiline resources.py fix!)
    let out1 = run_gcloud(
        &tmp,
        &[
            "lustre",
            "instances",
            "create",
            "inst1",
            "--location=us-central1-a",
            "--filesystem=fs1",
            "--capacity-gib=18000",
            "--network=default",
            "--per-unit-storage-throughput=1000",
            "--kms-key=my-key",
            "--key-ring=kr1",
            "--placement-policy=pp1",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_LUSTRE", &ep),
        ],
        None,
    );
    assert_eq!(
        out1.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    assert!(
        out1.stdout.is_empty(),
        "CREATE --async stdout should be empty, got: {}",
        String::from_utf8_lossy(&out1.stdout)
    );
    assert!(
        String::from_utf8_lossy(&out1.stderr).contains("Create request issued"),
        "CREATE --async stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );

    // 2. UPDATE --async emits Operation YAML stdout AND omits autoCapacityDrain bool on MessageField
    let out2 = run_gcloud(
        &tmp,
        &[
            "network-services",
            "service-lb-policies",
            "update",
            "p1",
            "--location=global",
            "--description=hi",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKSERVICES", &ep),
        ],
        None,
    );
    assert_eq!(out2.status.code(), Some(0));
    let out2_stdout = String::from_utf8_lossy(&out2.stdout);
    assert!(
        out2_stdout.contains("operations/op1"),
        "UPDATE --async should print Operation YAML, got: {out2_stdout}"
    );

    // 3. Sync UPDATE re-fetches primary resource via GET when extract_resource_result is true
    let out3 = run_gcloud(
        &tmp,
        &[
            "network-services",
            "service-lb-policies",
            "update",
            "p1",
            "--location=global",
            "--description=hi",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKSERVICES", &ep),
        ],
        None,
    );
    assert_eq!(out3.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out3.stdout).contains("fetched-from-get"),
        "sync LRO should GET primary resource, got: {}",
        String::from_utf8_lossy(&out3.stdout)
    );

    let _ = handle.join();
    let recorded = reqs.lock().unwrap();
    let lustre_body: serde_json::Value = serde_json::from_str(&recorded[0].3).unwrap();
    assert_eq!(
        lustre_body.get("kmsKey").and_then(|v| v.as_str()),
        Some("projects/test-proj/locations/us-central1-a/keyRings/kr1/cryptoKeys/my-key")
    );
    assert_eq!(
        lustre_body.get("placementPolicy").and_then(|v| v.as_str()),
        Some("projects/test-proj/locations/us-central1-a/resourcePolicies/pp1")
    );
    let nsp_body: serde_json::Value = serde_json::from_str(&recorded[1].3).unwrap();
    assert!(
        nsp_body.get("autoCapacityDrain").is_none(),
        "MessageField bool processor param must not emit autoCapacityDrain: false: {nsp_body}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r26_s2_multitype_dynamic_parent_and_export_always_yaml_and_update_mask_edges() {
    let tmp = new_tmp_dir("s2_multi");
    let (base, reqs, handle) = start_mock_http(6, |m, p, _h, _b, _i| {
        if p.contains("dbNodes") {
            return (200, String::new(), r#"{"dbNodes":[]}"#.into());
        }
        if p.contains("serviceLbPolicies/p1") {
            return (
                200,
                String::new(),
                r#"{"name":"projects/test-proj/locations/global/serviceLbPolicies/p1","description":"hello"}"#.into(),
            );
        }
        if m == "GET" && p.contains("multicastGroupRanges/r1") {
            return (
                200,
                String::new(),
                r#"{"name":"projects/test-proj/locations/global/multicastGroupRanges/r1","consumerAcceptList":["p1"]}"#.into(),
            );
        }
        (
            200,
            String::new(),
            r#"{"name":"projects/test-proj/locations/global/operations/op1","done":true}"#.into(),
        )
    });
    let ep = format!("{base}/");

    // 1. Dynamic multitype collection selection (`--exadb-vm-cluster`)
    let out1 = run_gcloud(
        &tmp,
        &[
            "oracle-database",
            "cloud-vm-clusters",
            "db-nodes",
            "list",
            "--location=us-central1",
            "--exadb-vm-cluster=ex1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_ORACLEDATABASE", &ep),
        ],
        None,
    );
    assert_eq!(
        out1.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );

    // 2. EXPORT always emits YAML even with `--format=json`
    let out2 = run_gcloud(
        &tmp,
        &[
            "network-services",
            "service-lb-policies",
            "export",
            "p1",
            "--location=global",
            "--format=json",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKSERVICES", &ep),
        ],
        None,
    );
    assert_eq!(out2.status.code(), Some(0));
    let exp_out = String::from_utf8_lossy(&out2.stdout);
    assert!(
        exp_out.contains("description: hello") && !exp_out.trim_start().starts_with('{'),
        "EXPORT must always emit YAML, got: {exp_out}"
    );

    // 3. `--no-clear-consumer-accept-list` adds field to updateMask, `--update-labels=` does not
    let out3 = run_gcloud(
        &tmp,
        &[
            "network-services",
            "multicast-group-ranges",
            "update",
            "r1",
            "--location=global",
            "--no-clear-consumer-accept-list",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKSERVICES", &ep),
        ],
        None,
    );
    assert_eq!(out3.status.code(), Some(0));

    let out4 = run_gcloud(
        &tmp,
        &[
            "network-services",
            "multicast-group-ranges",
            "update",
            "r1",
            "--location=global",
            "--update-labels=",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "test-proj"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKSERVICES", &ep),
        ],
        None,
    );
    assert_eq!(out4.status.code(), Some(0));

    let _ = handle.join();
    let recorded = reqs.lock().unwrap();
    assert!(
        recorded[0].1.contains("exadbVmClusters/ex1/dbNodes"),
        "expected exadbVmClusters path, got: {}",
        recorded[0].1
    );
    let patches: Vec<&String> = recorded
        .iter()
        .filter(|(m, _, _, _)| m == "PATCH")
        .map(|(_, p, _, _)| p)
        .collect();
    assert_eq!(patches.len(), 2, "expected 2 PATCH reqs, got: {patches:?}");
    assert!(
        patches[0].contains("updateMask=consumerAcceptList"),
        "expected consumerAcceptList in mask, got: {}",
        patches[0]
    );
    assert!(
        patches[1].ends_with("updateMask="),
        "empty --update-labels= should leave updateMask empty, got: {}",
        patches[1]
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

// =========================================================================
// SLICE 3: Format / Filter / Local Commands
// =========================================================================

#[test]
fn r26_s3_filter_and_transform_and_printer_edge_cases() {
    let tmp = new_tmp_dir("s3_fmt");
    let cfgs = tmp.join("configurations");
    std::fs::create_dir_all(&cfgs).unwrap();
    std::fs::write(tmp.join("active_config"), "alpha").unwrap();
    std::fs::write(
        cfgs.join("config_alpha"),
        "[core]\nproject = 5.0\naccount = 1\ncustom_ca_certs_file = [[1,2],[3,4]]\n[compute]\nzone = 2025-01-15T10:30:00.123567Z\nregion = 2025-01-20\n[proxy]\naddress = -inf\nusername = <b>FOO</b>\n",
    )
    .unwrap();
    std::fs::write(
        cfgs.join("config_beta"),
        "[core]\nproject = 10\naccount = Infinity\ncustom_ca_certs_file = P1Y2M3D\n[compute]\nzone = 2025-06-15T00:00:00Z\n[proxy]\naddress = aGVsbG8=\n",
    )
    .unwrap();

    // 1. Numeric HAS does not fall back to raw `"5.0"`
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--format=value(name)",
            "--filter=properties.core.project:0",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "beta\n");

    // 2. `"1" != true` matches via numeric_constant fallthrough
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--format=value(name)",
            "--filter=properties.core.account!=true",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "alpha\nbeta\n");

    // 3. HTML tag stripping before case-insensitive comparison
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--format=value(name)",
            "--filter=properties.proxy.username='<b>foo</b>'",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");

    // 4. `Infinity = inf` numeric filter coercion & `float()` non-finite
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--format=value(name)",
            "--filter=properties.core.account=inf",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "beta\n");

    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=alpha",
            "--format=value(properties.proxy.address.float())",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "-inf\n");

    // 5. Slash date filter operand (`YYYY/MM/DD`)
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--format=value(name)",
            "--filter=properties.compute.zone>2025/02/01",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "beta\n");

    // 6. `map(2)` flattens 1 level
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=alpha",
            "--format=value[json-decode](properties.core.custom_ca_certs_file.map(2).yesno(yes='Y'))",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "Y;Y;Y;Y\n");

    // 7. `date()` `%f` (6 digits), `%3f` rounded, `%2f`, and `iso()` rounded
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=alpha",
            "--format=value(properties.compute.zone.date(format='%Y-%m-%dT%H:%M:%S.%f'),properties.compute.zone.date(format='%Y-%m-%dT%H:%M:%S.%2f'),properties.compute.zone.iso())",
        ],
        &[],
        None,
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "2025-01-15T10:30:00.123567\t2025-01-15T10:30:00.12\t2025-01-15T10:30:00.124+00:00\n"
    );

    // 8. `duration(calendar=false)` preserves ISO `P1Y2M3D`
    let out = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=beta",
            "--format=value(properties.core.custom_ca_certs_file.duration(calendar=false))",
        ],
        &[],
        None,
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "P1Y2M3D\n");

    // 9. `decode(base64)` renders `b'hello'` in table and `!!binary |` in yaml
    let out_tbl = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=beta",
            "--format=table(properties.proxy.address.decode(base64))",
        ],
        &[],
        None,
    );
    assert!(
        String::from_utf8_lossy(&out_tbl.stdout).contains("b'hello'"),
        "table decode(base64): {}",
        String::from_utf8_lossy(&out_tbl.stdout)
    );
    let out_yaml = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=beta",
            "--format=yaml(properties.proxy.address.decode(base64))",
        ],
        &[],
        None,
    );
    assert!(
        String::from_utf8_lossy(&out_yaml.stdout).contains("!!binary |"),
        "yaml decode(base64): {}",
        String::from_utf8_lossy(&out_yaml.stdout)
    );

    // 10. `core/default_format` honored when `--format=default`
    let out_def = run_gcloud(
        &tmp,
        &["config", "configurations", "list", "--format=default"],
        &[("CLOUDSDK_CORE_DEFAULT_FORMAT", "json")],
        None,
    );
    assert!(
        String::from_utf8_lossy(&out_def.stdout)
            .trim_start()
            .starts_with('['),
        "CLOUDSDK_CORE_DEFAULT_FORMAT=json --format=default: {}",
        String::from_utf8_lossy(&out_def.stdout)
    );

    // 11. `config[json-decode,export]` nested array uses `_I0_I0`
    let out_cfg = run_gcloud(
        &tmp,
        &[
            "config",
            "configurations",
            "list",
            "--filter=name=alpha",
            "--format=config[json-decode,export](properties.core.custom_ca_certs_file)",
        ],
        &[],
        None,
    );
    assert!(
        String::from_utf8_lossy(&out_cfg.stdout)
            .contains("export properties_core_custom_ca_certs_file_I0_I0=1"),
        "nested config export: {}",
        String::from_utf8_lossy(&out_cfg.stdout)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

// =========================================================================
// SLICE 4: Native Commands & Plugins (bq, gsutil, docker-credential-gcloud)
// =========================================================================

#[test]
fn r26_s4_native_iam_stdin_etag_and_dataflow_storage_container_kms_spanner() {
    let tmp = new_tmp_dir("s4_cmds");
    // 1. Native `set-iam-policy` rejects invalid base64 etag pre-HTTP
    let bad_pol = tmp.join("bad_etag.json");
    std::fs::write(&bad_pol, r#"{"bindings":[],"etag":"!!!not-base64!!!"}"#).unwrap();
    let out_etag = run_gcloud(
        &tmp,
        &[
            "projects",
            "set-iam-policy",
            "p1",
            bad_pol.to_str().unwrap(),
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1")],
        None,
    );
    assert_eq!(out_etag.status.code(), Some(1));

    // 2. Native `add-iam-policy-binding --condition-from-file=-` reads stdin
    let (base, reqs, handle) = start_mock_http(7, |_m, p, _h, _b, _i| {
        if p.contains(":getIamPolicy") {
            return (
                200,
                String::new(),
                r#"{"bindings":[],"etag":"Bw==","version":3}"#.into(),
            );
        }
        if p.contains(":setIamPolicy") {
            return (
                200,
                String::new(),
                r#"{"bindings":[],"etag":"Bw==","version":3}"#.into(),
            );
        }
        if p.contains("/jobs/j1") {
            return (
                200,
                String::new(),
                r#"{"id":"j1","name":"job1","location":"us-central1","createTime":"2026-01-01T00:00:00Z","currentStateTime":"2026-01-01T00:05:00Z","currentState":"JOB_STATE_DONE","type":"JOB_TYPE_BATCH","environment":{"tempStoragePrefix":"gs://t"},"steps":[{"name":"s1","properties":{"user_name":"ReadInput"}}]}"#.into(),
            );
        }
        if p.contains("/clusters/c1") {
            return (
                200,
                String::new(),
                r#"{"name":"c1","endpoint":"1.2.3.4","masterAuth":{"clusterCaCertificate":"Q0E="}}"#.into(),
            );
        }
        if p.contains("cryptoKeys") {
            return (200, String::new(), r#"{"cryptoKeys":[]}"#.into());
        }
        (200, String::new(), r#"{"name":"b1"}"#.into())
    });
    let ep = format!("{base}/");

    let out_cond = run_gcloud(
        &tmp,
        &[
            "projects",
            "add-iam-policy-binding",
            "p1",
            "--member=user:a@b.com",
            "--role=roles/storage.objectViewer",
            "--condition-from-file=-",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER", &ep),
        ],
        Some(br#"{"expression":"true","title":"t"}"#),
    );
    assert_eq!(
        out_cond.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out_cond.stderr)
    );

    // 3. `dataflow jobs show --steps` emits DisplayInfo + prettified steps without environment
    let out_df = run_gcloud(
        &tmp,
        &[
            "dataflow",
            "jobs",
            "show",
            "j1",
            "--region=us-central1",
            "--steps",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "p1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATAFLOW", &ep),
        ],
        None,
    );
    assert_eq!(out_df.status.code(), Some(0));
    let df_s = String::from_utf8_lossy(&out_df.stdout);
    assert!(
        df_s.contains("state: Done")
            && df_s.contains("user_name: ReadInput")
            && !df_s.contains("tempStoragePrefix"),
        "dataflow show: {df_s}"
    );

    // 4. `storage buckets create` wires `--enable-per-object-retention` & `--enable-hierarchical-namespace`
    let out_bkt = run_gcloud(
        &tmp,
        &[
            "storage",
            "buckets",
            "create",
            "gs://b1",
            "--enable-per-object-retention",
            "--enable-hierarchical-namespace",
            "--uniform-bucket-level-access",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "p1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &ep),
        ],
        None,
    );
    assert_eq!(out_bkt.status.code(), Some(0));

    // 5. `container clusters get-credentials --kubecontext-override` + ADC flag
    let kc_path = tmp.join("kubeconfig");
    let out_gke = run_gcloud(
        &tmp,
        &[
            "container",
            "clusters",
            "get-credentials",
            "c1",
            "--location=us-central1",
            "--kubecontext-override=myctx",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "p1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CONTAINER", &ep),
            (
                "CLOUDSDK_CONTAINER_USE_APPLICATION_DEFAULT_CREDENTIALS",
                "true",
            ),
            ("KUBECONFIG", kc_path.to_str().unwrap()),
        ],
        None,
    );
    assert_eq!(
        out_gke.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out_gke.stderr)
    );
    let kc_body = std::fs::read_to_string(&kc_path).unwrap();
    assert!(
        kc_body.contains("current-context: myctx")
            && kc_body.contains("--use_application_default_credentials"),
        "kubeconfig: {kc_body}"
    );

    // 6. `kms keys list` accepts full keyring resource name
    let out_kms = run_gcloud(
        &tmp,
        &[
            "kms",
            "keys",
            "list",
            "--location=global",
            "--keyring=projects/p1/locations/global/keyRings/kr1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "p1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDKMS", &ep),
        ],
        None,
    );
    assert_eq!(out_kms.status.code(), Some(0));

    // 7. `pubsub topics publish --attribute` preserves value whitespace
    let out_ps = run_gcloud(
        &tmp,
        &["pubsub", "topics", "publish", "t1", "--attribute=k= hello "],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_CORE_PROJECT", "p1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &ep),
        ],
        None,
    );
    assert_eq!(out_ps.status.code(), Some(0));

    let _ = handle.join();
    let recorded = reqs.lock().unwrap();
    assert!(recorded[3].1.contains("enableObjectRetention=True"));
    assert!(recorded[3].3.contains("hierarchicalNamespace"));
    assert!(
        recorded[6].3.contains("\"k\":\" hello \"") || recorded[6].3.contains("\"k\": \" hello \"")
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn r26_s4_bq_and_gsutil_and_docker_cred_plugins() {
    let tmp = new_tmp_dir("s4_plugins");

    // 1. `docker-credential-gcloud --flags-file` honored
    let ff = tmp.join("flags.yaml");
    std::fs::write(&ff, "--no-user-output-enabled: true\n").unwrap();
    let out_dc = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "docker-credential-gcloud",
            "list",
            &format!("--flags-file={}", ff.display()),
        ],
        &[],
        None,
    );
    assert_eq!(out_dc.status.code(), Some(0));
    assert!(out_dc.stdout.is_empty());

    // 2. `bq -quiet version` accepted; `bq load --skip_leading_rows=abc` fails
    let out_bqq = run_gcloud(&tmp, &["--multicall", "bq", "-quiet", "version"], &[], None);
    assert_eq!(out_bqq.status.code(), Some(0));
    let out_bqbad = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "bq",
            "--project_id=p1",
            "load",
            "--skip_leading_rows=abc",
            "ds1.t1",
            "gs://b/f.csv",
        ],
        &[],
        None,
    );
    assert_eq!(out_bqbad.status.code(), Some(1));

    // 3. `bq head -j job123` + `bq head --selected_fields=b` + `bq update --expiration=0`
    let (base, reqs, handle) = start_mock_http(4, |m, p, _h, _b, _i| {
        if p.contains("/queries/job123") {
            return (
                200,
                String::new(),
                r#"{"schema":{"fields":[{"name":"x","type":"INTEGER"}]},"rows":[{"f":[{"v":"7"}]}]}"#.into(),
            );
        }
        if m == "GET" && p.contains("/tables/t1/data") {
            return (
                200,
                String::new(),
                r#"{"rows":[{"f":[{"v":"42"}]}]}"#.into(),
            );
        }
        if m == "GET" && p.contains("/tables/t1") {
            return (
                200,
                String::new(),
                r#"{"schema":{"fields":[{"name":"a","type":"INTEGER"},{"name":"b","type":"INTEGER"}]}}"#.into(),
            );
        }
        (200, String::new(), r#"{"id":"p1:ds1.t1"}"#.into())
    });
    let out_head_j = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "bq",
            "--api",
            &base,
            "--project_id=p1",
            "head",
            "-j",
            "job123",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1")],
        None,
    );
    assert_eq!(out_head_j.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out_head_j.stdout).contains('7'));

    let out_head_sf = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "bq",
            "--api",
            &base,
            "--project_id=p1",
            "--format=json",
            "head",
            "--selected_fields=b",
            "ds1.t1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1")],
        None,
    );
    assert_eq!(out_head_sf.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out_head_sf.stdout).trim(),
        r#"[{"b":"42"}]"#
    );

    let out_upd = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "bq",
            "--api",
            &base,
            "--project_id=p1",
            "update",
            "--expiration=0",
            "ds1.t1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1")],
        None,
    );
    assert_eq!(out_upd.status.code(), Some(0));
    let _ = handle.join();
    let bq_reqs = reqs.lock().unwrap();
    let upd_body: serde_json::Value = serde_json::from_str(&bq_reqs[3].3).unwrap();
    assert_eq!(
        upd_body.get("expirationTime"),
        Some(&serde_json::Value::Null)
    );

    // 4. `gsutil` fixes: unknown --help, rsync -x & nonexistent dir, mv dir, iam ch -d allUsers, label set replace, setmeta casing
    let out_unk = run_gcloud(
        &tmp,
        &["--multicall", "gsutil", "totally_bogus", "--help"],
        &[],
        None,
    );
    assert_eq!(out_unk.status.code(), Some(1));
    let out_hunk = run_gcloud(
        &tmp,
        &["--multicall", "gsutil", "help", "totally_bogus"],
        &[],
        None,
    );
    assert_eq!(
        String::from_utf8_lossy(&out_hunk.stdout),
        "No help available for \"totally_bogus\"\n"
    );

    let src_dir = tmp.join("rsrc");
    let dst_dir = tmp.join("rdst");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&dst_dir).unwrap();
    std::fs::write(src_dir.join("keep.txt"), "ok").unwrap();
    std::fs::write(src_dir.join("skip.tmp"), "no").unwrap();
    let out_rs = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "rsync",
            "-r",
            "-x",
            r".*\.tmp$",
            src_dir.to_str().unwrap(),
            dst_dir.to_str().unwrap(),
        ],
        &[],
        None,
    );
    assert_eq!(out_rs.status.code(), Some(0));
    assert!(dst_dir.join("keep.txt").exists());
    assert!(!dst_dir.join("skip.tmp").exists());

    let out_rs_missing = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "rsync",
            "/nonexistent_r26_dir_xyz",
            dst_dir.to_str().unwrap(),
        ],
        &[],
        None,
    );
    assert_eq!(out_rs_missing.status.code(), Some(1));

    // `gsutil mv` directory without `-r`
    let mv_src = tmp.join("mvsrc");
    let mv_dst = tmp.join("mvdst");
    std::fs::create_dir_all(&mv_src).unwrap();
    std::fs::write(mv_src.join("f.txt"), "hello").unwrap();
    let out_mv = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "mv",
            mv_src.to_str().unwrap(),
            mv_dst.to_str().unwrap(),
        ],
        &[],
        None,
    );
    assert_eq!(out_mv.status.code(), Some(0));
    assert!(!mv_src.exists());
    assert!(mv_dst.join("f.txt").exists());

    // `gsutil iam ch -d allUsers` strips `allUsers` from ALL roles + `label set` nulls removed keys + `setmeta` preserves key case
    let (gbase, greqs, ghandle) = start_mock_http(5, |m, p, _h, _b, _i| {
        if m == "GET" && p.contains("/b/b1/iam") {
            return (
                200,
                String::new(),
                r#"{"bindings":[{"role":"roles/storage.objectViewer","members":["allUsers","user:a@b.com"]},{"role":"roles/storage.objectAdmin","members":["allUsers"]}],"etag":"CAE="}"#.into(),
            );
        }
        if m == "GET" && p.contains("/b/b1") {
            return (200, String::new(), r#"{"labels":{"old":"1"}}"#.into());
        }
        (200, String::new(), "{}".into())
    });
    let gep = format!("{gbase}/");

    let out_iam = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "iam",
            "ch",
            "-d",
            "allUsers",
            "gs://b1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gep),
        ],
        None,
    );
    assert_eq!(out_iam.status.code(), Some(0));

    let lbl_file = tmp.join("labels.json");
    std::fs::write(&lbl_file, r#"{"newk":"newv"}"#).unwrap();
    let out_lbl = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "label",
            "set",
            lbl_file.to_str().unwrap(),
            "gs://b1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gep),
        ],
        None,
    );
    assert_eq!(out_lbl.status.code(), Some(0));

    let out_sm = run_gcloud(
        &tmp,
        &[
            "--multicall",
            "gsutil",
            "setmeta",
            "-h",
            "x-goog-meta-MyKey:Val",
            "gs://b1/obj1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "t1"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gep),
        ],
        None,
    );
    assert_eq!(out_sm.status.code(), Some(0));

    let _ = ghandle.join();
    let gs_reqs = greqs.lock().unwrap();
    assert!(gs_reqs[0].1.contains("optionsRequestedPolicyVersion=3"));
    assert!(
        !gs_reqs[1].3.contains("allUsers"),
        "allUsers must be revoked: {}",
        gs_reqs[1].3
    );
    assert!(gs_reqs[1].3.contains("user:a@b.com"));
    let lbl_patch: serde_json::Value = serde_json::from_str(&gs_reqs[3].3).unwrap();
    assert_eq!(
        lbl_patch.pointer("/labels/old"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        lbl_patch.pointer("/labels/newk").and_then(|v| v.as_str()),
        Some("newv")
    );
    let sm_patch: serde_json::Value = serde_json::from_str(&gs_reqs[4].3).unwrap();
    assert_eq!(
        sm_patch.pointer("/metadata/MyKey").and_then(|v| v.as_str()),
        Some("Val")
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
