use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;

fn gcloud_bin() -> String {
    env!("CARGO_BIN_EXE_gcloud-rs").to_string()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r16_{}_{}_{}",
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
type MockResp = (u16, Vec<(String, String)>, String);

fn spawn_capture_server(
    responses: Vec<MockResp>,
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
        for (status, extra_hdrs, body) in responses {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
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
            let mut extra = String::new();
            for (k, v) in extra_hdrs {
                extra.push_str(&format!("{k}: {v}\r\n"));
            }
            let resp = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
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
fn r16_s1_ini_bom_multiline_interpolation_and_canonical_section() {
    let cfg = temp_dir("ini_r16");
    std::fs::create_dir_all(cfg.join("configurations")).unwrap();
    std::fs::write(cfg.join("active_config"), "default").unwrap();
    // UTF-8 BOM + multiline value + %(key)s interpolation + exact INI section matching (no `[inframanager]` rewrite)
    std::fs::write(
        cfg.join("configurations/config_default"),
        "\u{feff}[core]\nbase = myproj\nproject = %(base)s-123\n[infra-manager]\nlocation = us-central1\n",
    )
    .unwrap();

    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "core/project"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "myproj-123");

    let out2 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "infra-manager/location"])
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out2.stdout).trim(), "us-central1");

    // Validation on read: invalid builds/timeout in INI causes config get-value to exit 1
    std::fs::write(
        cfg.join("configurations/config_default"),
        "[builds]\ntimeout = definitely-not-a-duration\n",
    )
    .unwrap();
    let bad = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "builds/timeout"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r16_s1_global_flags_and_quota_policy_and_post_retry() {
    let cfg = temp_dir("http_r16");
    // 1. Pub/Sub POST 503 with Retry-After: 0 then 200 succeeds and sends X-Goog-User-Project
    let (base, cap, handle) = spawn_capture_server(vec![
        (
            503,
            vec![("Retry-After".into(), "0".into())],
            r#"{"error":{"code":503,"message":"unavailable"}}"#.into(),
        ),
        (200, vec![], r#"{"name":"projects/p1/topics/t1"}"#.into()),
    ]);
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &base)
        .args([
            "pubsub",
            "topics",
            "create",
            "t1",
            "--project=p1",
            "--billing-project=quota-p1",
            "--http-timeout=30",
            "--universe-domain=googleapis.com",
        ])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Created topic [projects/p1/topics/t1]."),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = cap.lock().unwrap();
    assert_eq!(reqs.len(), 2, "expected 1 retry after 503 on PUT/POST");
    assert!(
        reqs[0]
            .2
            .iter()
            .any(|(k, v)| k == "x-goog-user-project" && v == "quota-p1"),
        "pubsub should send X-Goog-User-Project: {:?}",
        reqs[0].2
    );

    // 2. Compute Engine omits X-Goog-User-Project under LEGACY policy even when quota_project is set
    let (base2, cap2, handle2) =
        spawn_capture_server(vec![(200, vec![], r#"{"items":[]}"#.into())]);
    let out2 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base2)
        .env("CLOUDSDK_BILLING_QUOTA_PROJECT", "CURRENT_PROJECT")
        .args(["compute", "zones", "list", "--project=p1", "--format=json"])
        .output()
        .unwrap();
    handle2.join().unwrap();
    assert_eq!(out2.status.code(), Some(0));
    let reqs2 = cap2.lock().unwrap();
    assert_eq!(reqs2.len(), 1);
    assert!(
        !reqs2[0].2.iter().any(|(k, _)| k == "x-goog-user-project"),
        "compute should NOT send X-Goog-User-Project for LEGACY policy: {:?}",
        reqs2[0].2
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r16_s1_executable_wif_gated_by_env_var() {
    let cfg = temp_dir("wif_exec");
    let cred_path = cfg.join("exec_wif.json");
    std::fs::write(
        &cred_path,
        r#"{
  "type": "external_account",
  "audience": "//iam.googleapis.com/projects/123/locations/global/workloadIdentityPools/p/providers/pr",
  "subject_token_type": "urn:ietf:params:oauth:token-type:jwt",
  "token_url": "http://127.0.0.1:1/v1/token",
  "credential_source": {
    "executable": {
      "command": "echo '{\"version\":1,\"success\":true,\"token_type\":\"urn:ietf:params:oauth:token-type:jwt\",\"id_token\":\"tok\",\"expiration_time\":9999999999}'"
    }
  }
}"#,
    )
    .unwrap();

    // Without GOOGLE_EXTERNAL_ACCOUNT_ALLOW_EXECUTABLES=1, must refuse to execute
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &cred_path)
        .env_remove("GOOGLE_EXTERNAL_ACCOUNT_ALLOW_EXECUTABLES")
        .args(["auth", "application-default", "print-access-token"])
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("GOOGLE_EXTERNAL_ACCOUNT_ALLOW_EXECUTABLES"),
        "expected executable gate error, got: {err}"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r16_s2_double_dash_and_storage_short_flags_and_hidden_help() {
    let cfg = temp_dir("cli_r16");

    // Storage short flags accepted by parser (fail on missing bucket / mock, not unrecognized flag RC=2)
    let (base, _cap, handle) = spawn_capture_server(vec![(200, vec![], r#"{"items":[]}"#.into())]);
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
        .args(["storage", "du", "-s", "-a", "gs://my-bucket"])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_ne!(
        out.status.code(),
        Some(2),
        "storage du -s -a should not fail with unrecognized arguments: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Double-dash terminates option parsing at command level
    let out_dd = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "--", "core/project", "my-proj"])
        .output()
        .unwrap();
    assert_eq!(
        out_dd.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out_dd.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r16_s3_transforms_printers_nfkd_and_local_commands() {
    let cfg = temp_dir("fmt_r16");

    // 1. trailoff boundary: len==7 with trailoff(7) -> "defa...", trailoff(3) -> ""
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=value(name.trailoff(7),name.trailoff(3))",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "defa...\t\n");

    // 2. yaml(nonexistent) on list -> "---\n  null\n"
    let out_yaml = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=yaml(nonexistent_field)",
        ])
        .output()
        .unwrap();
    assert_eq!(out_yaml.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out_yaml.stdout), "---\n  null\n");

    // 3. config[title=MYTITLE](name) prints title unconditionally
    let out_cfg = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=config[title=MYTITLE](name)",
        ])
        .output()
        .unwrap();
    assert_eq!(out_cfg.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out_cfg.stdout).starts_with("MYTITLE\n"),
        "stdout={}",
        String::from_utf8_lossy(&out_cfg.stdout)
    );

    // 4. config configurations list hides UNIVERSE_DOMAIN by default, shows it when non-default universe is set
    let out_clist = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "configurations", "list"])
        .output()
        .unwrap();
    assert_eq!(out_clist.status.code(), Some(0));
    assert!(
        !String::from_utf8_lossy(&out_clist.stdout).contains("UNIVERSE_DOMAIN"),
        "stdout={}",
        String::from_utf8_lossy(&out_clist.stdout)
    );
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/universe_domain", "my-universe.test"])
        .output()
        .unwrap();
    let out_clist_u = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "configurations", "list"])
        .output()
        .unwrap();
    assert_eq!(out_clist_u.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out_clist_u.stdout).contains("UNIVERSE_DOMAIN"),
        "stdout={}",
        String::from_utf8_lossy(&out_clist_u.stdout)
    );

    // 5. gcloud info --format=json wraps property values with source/value
    let out_info = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "env-proj")
        .args(["info", "--format=json"])
        .output()
        .unwrap();
    assert_eq!(out_info.status.code(), Some(0));
    let info_json: serde_json::Value = serde_json::from_slice(&out_info.stdout).unwrap();
    assert_eq!(
        info_json["config"]["properties"]["core"]["project"]["value"],
        serde_json::json!("env-proj")
    );
    assert!(
        info_json["config"]["properties"]["core"]["project"]["source"]["name"].is_string(),
        "info_json={info_json}"
    );

    // 6. NFKD accent normalization in filter (directly via gcloud-format)
    let item = serde_json::json!({"name": "caf\u{00e9}", "label": "na\u{00ef}ve"});
    assert!(gcloud_format::filter::matches_filter(&item, "name=cafe"));
    assert!(gcloud_format::filter::matches_filter(&item, "label:naive"));

    // 7. components list --only-local-state --format=json still emits stderr notice
    let out_comp = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["components", "list", "--only-local-state", "--format=json"])
        .output()
        .unwrap();
    assert_eq!(out_comp.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out_comp.stderr)
            .contains("Your current Google Cloud CLI version is:"),
        "stderr={}",
        String::from_utf8_lossy(&out_comp.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r16_s4_compute_storage_billing_and_iam_set_policy() {
    let cfg = temp_dir("s4_a");

    // 1. compute instances start sends empty body, prints Updated [...] on stderr, empty stdout
    let (base, cap, handle) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"name":"op-1","status":"DONE"}"#.into(),
    )]);
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base)
        .args([
            "compute",
            "instances",
            "start",
            "vm-1",
            "--zone=us-central1-a",
            "--project=p1",
        ])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Updated ["),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = cap.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0].3.is_empty(),
        "start request body should be empty, got {:?}",
        reqs[0].3
    );

    // 2. compute instances list --page-size=10 sends maxResults=10
    let (base2, cap2, handle2) =
        spawn_capture_server(vec![(200, vec![], r#"{"items":{}}"#.into())]);
    let out2 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base2)
        .args([
            "compute",
            "instances",
            "list",
            "--project=p1",
            "--page-size=10",
            "--format=json",
        ])
        .output()
        .unwrap();
    handle2.join().unwrap();
    assert_eq!(out2.status.code(), Some(0));
    let reqs2 = cap2.lock().unwrap();
    assert!(
        reqs2[0].1.contains("maxResults=10"),
        "expected maxResults=10, got {}",
        reqs2[0].1
    );

    // 3. compute operations list omits includeAllScopes
    let (base3, cap3, handle3) =
        spawn_capture_server(vec![(200, vec![], r#"{"items":{}}"#.into())]);
    let out3 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base3)
        .args([
            "compute",
            "operations",
            "list",
            "--project=p1",
            "--format=json",
        ])
        .output()
        .unwrap();
    handle3.join().unwrap();
    assert_eq!(out3.status.code(), Some(0));
    let reqs3 = cap3.lock().unwrap();
    assert!(
        !reqs3[0].1.contains("includeAllScopes"),
        "operations list must not send includeAllScopes: {}",
        reqs3[0].1
    );

    // 4. storage cat --range=bytes=0-5 rejected (exit 2); --range=5 sends bytes=5-
    let out_bad_range = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["storage", "cat", "gs://b/o", "--range=bytes=0-5"])
        .output()
        .unwrap();
    assert_eq!(out_bad_range.status.code(), Some(2));

    let (base4, cap4, handle4) = spawn_capture_server(vec![(200, vec![], "hello".into())]);
    let out4 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base4)
        .args([
            "storage",
            "cat",
            "gs://b/o",
            "--range=5",
            "--additional-headers=x-custom=abc",
        ])
        .output()
        .unwrap();
    handle4.join().unwrap();
    assert_eq!(out4.status.code(), Some(0));
    let reqs4 = cap4.lock().unwrap();
    assert!(
        reqs4[0]
            .2
            .iter()
            .any(|(k, v)| k == "range" && v == "bytes=5-"),
        "headers={:?}",
        reqs4[0].2
    );
    assert!(
        reqs4[0]
            .2
            .iter()
            .any(|(k, v)| k == "x-custom" && v == "abc"),
        "headers={:?}",
        reqs4[0].2
    );

    // 5. billing projects describe requires positional PROJECT_ID even if core/project is set
    let out_bill = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "p1")
        .args(["billing", "projects", "describe"])
        .output()
        .unwrap();
    assert_eq!(out_bill.status.code(), Some(2));

    // 6. projects set-iam-policy preserves URL-safe base64 etag, omits empty bindings, adds version to updateMask
    let pol_file = cfg.join("policy.json");
    std::fs::write(
        &pol_file,
        r#"{"etag":"BwABc_D-efg=","version":3,"bindings":[]}"#,
    )
    .unwrap();
    let (base5, cap5, handle5) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"etag":"BwABc_D-efg=","version":3}"#.into(),
    )]);
    let out5 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base5,
        )
        .args([
            "projects",
            "set-iam-policy",
            "p1",
            pol_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    handle5.join().unwrap();
    assert_eq!(
        out5.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out5.stderr)
    );
    let reqs5 = cap5.lock().unwrap();
    let sent: serde_json::Value = serde_json::from_str(&reqs5[0].3).unwrap();
    assert_eq!(sent["policy"]["etag"], "BwABc_D-efg=");
    assert!(sent["policy"].get("bindings").is_none());
    assert!(
        sent["updateMask"]
            .as_str()
            .unwrap_or("")
            .contains("version"),
        "sent={sent}"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r16_s4_run_tasks_composer_orgpolicies_and_bq_gsutil() {
    let cfg = temp_dir("s4_b");

    // 1. run jobs list uses Run v1 global endpoint (`/apis/run.googleapis.com/v1/namespaces/{project}/jobs`)
    let (base_run, cap_run, handle_run) =
        spawn_capture_server(vec![(200, vec![], r#"{"items":[]}"#.into())]);
    let out_run = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_RUN", &base_run)
        .args(["run", "jobs", "list", "--project=p1", "--format=json"])
        .output()
        .unwrap();
    handle_run.join().unwrap();
    assert_eq!(out_run.status.code(), Some(0));
    let reqs_run = cap_run.lock().unwrap();
    assert!(
        reqs_run[0]
            .1
            .starts_with("/apis/run.googleapis.com/v1/namespaces/p1/jobs"),
        "path={}",
        reqs_run[0].1
    );

    // 2. composer environments list --locations="" fails with RC=1
    let out_comp = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "composer",
            "environments",
            "list",
            "--project=p1",
            "--locations=",
        ])
        .output()
        .unwrap();
    assert_eq!(out_comp.status.code(), Some(1));

    // 3. tasks queues list auto-discovers single location via v2/projects/{p}/locations
    let (base_tasks, cap_tasks, handle_tasks) = spawn_capture_server(vec![
        (
            200,
            vec![],
            r#"{"locations":[{"locationId":"us-central1"}]}"#.into(),
        ),
        (200, vec![], r#"{"queues":[]}"#.into()),
    ]);
    let out_tasks = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDTASKS", &base_tasks)
        .args(["tasks", "queues", "list", "--project=p1", "--format=json"])
        .output()
        .unwrap();
    handle_tasks.join().unwrap();
    assert_eq!(
        out_tasks.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out_tasks.stderr)
    );
    let reqs_tasks = cap_tasks.lock().unwrap();
    assert_eq!(reqs_tasks.len(), 2);
    assert!(reqs_tasks[0].1.contains("/v2/projects/p1/locations"));
    assert!(
        reqs_tasks[1]
            .1
            .contains("/v2/projects/p1/locations/us-central1/queues")
    );

    // 4. bq --format=json compact vs --format=prettyjson indented vs default sparse table
    let (base_bq, _cap_bq, handle_bq) = spawn_capture_server(vec![
        (
            200,
            vec![],
            r#"{"datasets":[{"datasetReference":{"datasetId":"ds1","projectId":"p1"}}]}"#.into(),
        ),
        (
            200,
            vec![],
            r#"{"datasets":[{"datasetReference":{"datasetId":"ds1","projectId":"p1"}}]}"#.into(),
        ),
        (
            200,
            vec![],
            r#"{"datasets":[{"datasetReference":{"datasetId":"ds1","projectId":"p1"}}]}"#.into(),
        ),
    ]);
    let out_bq_json = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_BIGQUERY", &base_bq)
        .args([
            "--multicall",
            "bq",
            "--project_id=p1",
            "--format=json",
            "ls",
        ])
        .output()
        .unwrap();
    let out_bq_pretty = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_BIGQUERY", &base_bq)
        .args([
            "--multicall",
            "bq",
            "--project_id=p1",
            "--format=prettyjson",
            "ls",
        ])
        .output()
        .unwrap();
    let out_bq_sparse = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test-token")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_BIGQUERY", &base_bq)
        .args(["--multicall", "bq", "--project_id=p1", "ls"])
        .output()
        .unwrap();
    handle_bq.join().unwrap();
    let j = String::from_utf8_lossy(&out_bq_json.stdout);
    let p = String::from_utf8_lossy(&out_bq_pretty.stdout);
    let s = String::from_utf8_lossy(&out_bq_sparse.stdout);
    assert_eq!(out_bq_json.status.code(), Some(0));
    assert!(
        !j.trim().contains('\n'),
        "bq --format=json should be compact: {j}"
    );
    assert!(
        p.trim().contains('\n'),
        "bq --format=prettyjson should be indented: {p}"
    );
    assert!(
        s.contains("datasetId") && s.contains("---"),
        "bq default sparse table: {s}"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
