use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;

fn gcloud_bin() -> String {
    env!("CARGO_BIN_EXE_gcloud-rs").to_string()
}

fn temp_config_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r13_{}_{}_{}",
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

/// Spawn a tiny local HTTP server that captures incoming requests (method, path, headers, body)
/// and responds with a fixed JSON payload (or sequence of payloads).
fn spawn_capture_server(
    responses: Vec<(u16, String)>,
) -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<CapturedReq>>>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let handle = std::thread::spawn(move || {
        for (status, body) in responses {
            if let Ok((mut stream, _)) = listener.accept() {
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
                let hdr_str = String::from_utf8_lossy(&buf[..he]).to_string();
                let body_str = String::from_utf8_lossy(&buf[he..]).to_string();
                let mut lines = hdr_str.lines();
                let req_line = lines.next().unwrap_or("");
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut hdrs = Vec::new();
                for l in lines {
                    if let Some((k, v)) = l.split_once(':') {
                        hdrs.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
                    }
                }
                cap_clone
                    .lock()
                    .unwrap()
                    .push((method, path, hdrs, body_str));
                let status_text = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    404 => "Not Found",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        captured,
        handle,
    )
}

#[test]
fn round13_slice1_properties_env_override_and_headers() {
    // 1. Property registry matches upstream SDK 594.0.0 exact 533 properties (301 visible)
    let reg = gcloud_core::properties::PropertyRegistry::new();
    assert_eq!(reg.all().count(), 301);
    assert!(!reg.is_valid_property("api_endpoint_overrides", "nonexistent_fake_api"));
    assert!(reg.is_valid_property("api_endpoint_overrides", "compute"));
    assert!(reg.is_valid_property("core", "request_reason"));
    assert!(reg.is_valid_property("resource_policy", "org_restriction_header"));

    // 2. Empty CLOUDSDK_CORE_PROJECT="" overrides persisted INI value
    let cfg = temp_config_dir("empty_env");
    let _ = Command::new(gcloud_bin())
        .args(["config", "set", "core/project", "persisted-proj"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["config", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "")
        .output()
        .unwrap();
    assert!(out.status.success());
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["core"]["project"], serde_json::json!(""));

    // 3. Invalid proxy/type choice & negative core/max_log_days rejected with exit 1
    let bad_proxy = Command::new(gcloud_bin())
        .args(["config", "set", "proxy/type", "bogus_proto"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bad_proxy.status.code(), Some(1));

    let neg_days = Command::new(gcloud_bin())
        .args(["config", "set", "core/max_log_days", "-5"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(neg_days.status.code(), Some(1));

    // 4. core/request_reason and resource_policy/org_restriction_header sent as HTTP headers
    let (base, captured, handle) = spawn_capture_server(vec![(
        200,
        r#"{"projectId":"p1","projectNumber":"1","lifecycleState":"ACTIVE"}"#.into(),
    )]);
    let req_out = Command::new(gcloud_bin())
        .args(["projects", "describe", "p1", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .env("CLOUDSDK_CORE_REQUEST_REASON", "incident-123")
        .env(
            "CLOUDSDK_RESOURCE_POLICY_ORG_RESTRICTION_HEADER",
            "folders/42",
        )
        .output()
        .unwrap();
    assert!(
        req_out.status.success(),
        "{}",
        String::from_utf8_lossy(&req_out.stderr)
    );
    let _ = handle.join();
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let hdrs = &reqs[0].2;
    assert!(
        hdrs.iter()
            .any(|(k, v)| k == "x-goog-request-reason" && v == "incident-123")
    );
    assert!(
        hdrs.iter()
            .any(|(k, v)| k == "x-goog-allowed-resources" && v == "folders/42")
    );
    // Static CLOUDSDK_AUTH_ACCESS_TOKEN must NOT inject X-Goog-User-Project for CURRENT_PROJECT default
    assert!(!hdrs.iter().any(|(k, _)| k == "x-goog-user-project"));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round13_slice2_native_arity_limits_and_flags_file() {
    let cfg = temp_config_dir("slice2");

    // 1. --limit=unlimited accepted on config configurations list (and --page-size rejected with exit 2)
    let out = Command::new(gcloud_bin())
        .args(["config", "configurations", "list", "--limit=unlimited"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ps_rej = Command::new(gcloud_bin())
        .args(["config", "configurations", "list", "--page-size=unlimited"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(ps_rej.status.code(), Some(2));

    // 2. Native arity check rejects unexpected positional on list commands (exit 2)
    let extra_pos = Command::new(gcloud_bin())
        .args(["projects", "list", "unexpected-positional"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(extra_pos.status.code(), Some(2));

    // 3. --flags-file with non-mapping YAML sequence entry fails with exit 1/2
    let bad_ff = cfg.join("bad_flags.yaml");
    std::fs::write(&bad_ff, "- 123\n- plain-string\n").unwrap();
    let ff_out = Command::new(gcloud_bin())
        .args([
            "config",
            "list",
            &format!("--flags-file={}", bad_ff.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(!ff_out.status.success());

    // 4. gcloud beta help projects falls back cleanly to GA help (exit 0)
    let bh = Command::new(gcloud_bin())
        .args(["beta", "help", "projects"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bh.status.code(), Some(0));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round13_slice3_format_filter_and_no_panic_on_huge_index() {
    // 1. Critical non-panic: huge index in json(items[i64::MAX].yesno(no='x'))
    let item = serde_json::json!({"items": [true]});
    let opts = gcloud_format::DisplayOptions {
        format: Some("json(items[9223372036854775807].yesno(no='x'))".into()),
        default_format: "json".into(),
        ..Default::default()
    };
    let rendered = gcloud_format::format_single(&item, &opts);
    assert_eq!(
        rendered.trim(),
        "null",
        "should safely render JSON null without panic, got: {rendered}"
    );

    // 2. Filter precedence: implicit whitespace AND with OR (OR binds tighter)
    let r_match = serde_json::json!({"a": "1", "b": "2", "c": "3"});
    let r_no = serde_json::json!({"a": "9", "b": "2", "c": "3"});
    assert!(gcloud_format::filter::validate_filter("a=1 b=2 OR c=9").is_ok());
    assert!(gcloud_format::filter::matches_filter(
        &r_match,
        "a=1 b=2 OR c=9"
    ));
    assert!(!gcloud_format::filter::matches_filter(
        &r_no,
        "a=1 b=2 OR c=9"
    ));
    // Explicit AND mixed with OR without parens must still fail validation
    assert!(gcloud_format::filter::validate_filter("a=1 AND b=2 OR c=9").is_err());

    // 3. Empty IN-list slots rejected
    assert!(gcloud_format::filter::validate_filter("id=(,)").is_err());
    assert!(gcloud_format::filter::validate_filter("id=(a,)").is_err());
    assert!(gcloud_format::filter::validate_filter("id=(a,,b)").is_err());
    assert!(gcloud_format::filter::validate_filter("id=(a,b)").is_ok());

    // 4. sub() supports Python \1 backrefs and literal $
    let sub_opts = gcloud_format::DisplayOptions {
        format: Some("value(name.sub('^projects/([^/]+)$', 'p=\\1$1'))".into()),
        default_format: "value(name)".into(),
        ..Default::default()
    };
    let s = gcloud_format::format_single(&serde_json::json!({"name": "projects/demo"}), &sub_opts);
    assert_eq!(s.trim(), "p=demo$1");

    // 5. Quoted bracketed key vs unquoted array index
    let obj = serde_json::json!({"labels": {"a[0]": "quoted_val", "0": "zero_key"}});
    let q_opts = gcloud_format::DisplayOptions {
        format: Some("value(labels.\"a[0]\")".into()),
        default_format: "json".into(),
        ..Default::default()
    };
    assert_eq!(
        gcloud_format::format_single(&obj, &q_opts).trim(),
        "quoted_val"
    );
    let idx_opts = gcloud_format::DisplayOptions {
        format: Some("value(labels[0])".into()),
        default_format: "json".into(),
        ..Default::default()
    };
    assert_eq!(gcloud_format::format_single(&obj, &idx_opts).trim(), "");

    // 6. sig-fig boundary rounding in float()
    let f_opts = gcloud_format::DisplayOptions {
        format: Some("value(a.float(), b.float())".into()),
        default_format: "json".into(),
        ..Default::default()
    };
    let fv = gcloud_format::format_single(
        &serde_json::json!({"a": 999999.9, "b": 0.00009999999}),
        &f_opts,
    );
    assert_eq!(fv.trim(), "999999.9\t0.0001");
}

#[test]
fn round13_slice4_commands_and_plugins() {
    let cfg = temp_config_dir("slice4");

    // 1. storage ls on existing empty bucket exits 0 with empty stdout
    let (base, _cap, handle) =
        spawn_capture_server(vec![(200, r#"{"kind":"storage#objects"}"#.into())]);
    let ls_out = Command::new(gcloud_bin())
        .args(["storage", "ls", "gs://empty-bkt"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
        .output()
        .unwrap();
    let _ = handle.join();
    assert_eq!(
        ls_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&ls_out.stderr)
    );
    assert!(ls_out.stdout.is_empty());

    // 2. storage buckets create supports multiple buckets & boolean --public-access-prevention
    let (base2, cap2, handle2) = spawn_capture_server(vec![
        (200, r#"{"name":"b1"}"#.into()),
        (200, r#"{"name":"b2"}"#.into()),
    ]);
    let bc_out = Command::new(gcloud_bin())
        .args([
            "storage",
            "buckets",
            "create",
            "gs://b1",
            "gs://b2",
            "--project=p1",
            "--public-access-prevention",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base2)
        .output()
        .unwrap();
    let _ = handle2.join();
    assert_eq!(
        bc_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&bc_out.stderr)
    );
    let reqs2 = cap2.lock().unwrap();
    assert_eq!(reqs2.len(), 2);
    let body1: serde_json::Value = serde_json::from_str(&reqs2[0].3).unwrap();
    assert_eq!(body1["name"], "b1");
    assert_eq!(
        body1["iamConfiguration"]["publicAccessPrevention"],
        "enforced"
    );
    let body2: serde_json::Value = serde_json::from_str(&reqs2[1].3).unwrap();
    assert_eq!(body2["name"], "b2");

    // 3. compute zones list --regexp filters by anchored name regex
    let (base3, _cap3, handle3) = spawn_capture_server(vec![(
        200,
        r#"{"items":[{"name":"us-central1-a","status":"UP"},{"name":"europe-west1-b","status":"UP"}]}"#.into(),
    )]);
    let cz_out = Command::new(gcloud_bin())
        .args([
            "compute",
            "zones",
            "list",
            "--project=p1",
            "--regexp=us-central1-.*",
            "--format=value(name)",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base3)
        .output()
        .unwrap();
    let _ = handle3.join();
    assert_eq!(cz_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&cz_out.stdout).trim(),
        "us-central1-a"
    );

    // 4. Mutex checks before project: container clusters list, services list, roles describe, logging read
    for bad_args in [
        vec![
            "container",
            "clusters",
            "list",
            "--zone=us-central1-a",
            "--region=us-central1",
        ],
        vec!["services", "list", "--available", "--enabled"],
        vec!["logging", "read", "--organization=1", "--project=p1"],
        vec!["logging", "read", "--location=global"],
        vec![
            "projects",
            "remove-iam-policy-binding",
            "p1",
            "--member=user:a@b.c",
            "--role=roles/viewer",
            "--all",
            "--condition=None",
        ],
        vec![
            "spanner",
            "databases",
            "create",
            "db1",
            "--instance=i1",
            "--database-dialect=BOGUS",
        ],
        vec![
            "spanner",
            "instances",
            "create",
            "i1",
            "--config=c",
            "--description=d",
            "--edition=BOGUS",
        ],
    ] {
        let r = Command::new(gcloud_bin())
            .args(&bad_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(
            r.status.code(),
            Some(2),
            "expected exit 2 for {:?}, got {:?}, stderr={}",
            bad_args,
            r.status.code(),
            String::from_utf8_lossy(&r.stderr)
        );
    }

    // 4b. Predefined role with --project returns exit 1 (matching Python InvalidArgumentException)
    let r_role = Command::new(gcloud_bin())
        .args(["iam", "roles", "describe", "roles/viewer", "--project=p1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(r_role.status.code(), Some(1));

    // 5. bq query --dry_run & --maximum_bytes_billed + unknown flag rejection (upstream absl.flags exits 1)
    let bq_bad = Command::new(gcloud_bin())
        .args(["--multicall", "bq", "query", "--bogus_flag", "SELECT 1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bq_bad.status.code(), Some(1));

    let (base4, cap4, handle4) = spawn_capture_server(vec![(
        200,
        r#"{"jobComplete":true,"schema":{"fields":[]},"rows":[]}"#.into(),
    )]);
    let bq_dry = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "bq",
            "--project_id=p1",
            "query",
            "--dry_run",
            "--maximum_bytes_billed=1048576",
            "SELECT 1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok")
        .env("BIGQUERY_EMULATOR_HOST", &base4)
        .output()
        .unwrap();
    let _ = handle4.join();
    assert_eq!(
        bq_dry.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&bq_dry.stderr)
    );
    let bq_body: serde_json::Value = serde_json::from_str(&cap4.lock().unwrap()[0].3).unwrap();
    assert_eq!(bq_body["configuration"]["dryRun"], serde_json::json!(true));
    assert_eq!(
        bq_body["configuration"]["query"]["maximumBytesBilled"],
        serde_json::json!("1048576")
    );

    // 6. cbt rejects colon in table/instance name
    let cbt_bad = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "cbt",
            "-project=p1",
            "-instance=inst:bad",
            "ls",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "dummy-tok")
        .output()
        .unwrap();
    assert_ne!(cbt_bad.status.code(), Some(0));

    // 7. gcloud-crc32c -l 0 hashes full input and supports --d / -e=true
    let crc_out = Command::new(gcloud_bin())
        .args(["--multicall", "gcloud-crc32c", "-l", "0", "--d", "hello"])
        .output()
        .unwrap();
    assert_eq!(crc_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&crc_out.stdout).trim(),
        "2591144780"
    );

    // 8. gsutil -mq combined global flag & gsutil hash (-h / -c / -m / missing arg)
    let hash_file = cfg.join("h.txt");
    std::fs::write(&hash_file, b"hello").unwrap();
    let gs_hash = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "gsutil",
            "-mq",
            "hash",
            "-h",
            hash_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(gs_hash.status.code(), Some(0));
    let hs = String::from_utf8_lossy(&gs_hash.stdout);
    assert!(
        hs.contains("9A71BB4C"),
        "missing uppercase crc32c hex: {hs}"
    );
    assert!(
        hs.contains("5d41402abc4b2a76b9719d911017c592"),
        "missing md5 hex: {hs}"
    );
    let gs_hash_empty = Command::new(gcloud_bin())
        .args(["--multicall", "gsutil", "hash"])
        .output()
        .unwrap();
    assert_eq!(gs_hash_empty.status.code(), Some(1));

    let _ = std::fs::remove_dir_all(&cfg);
}
