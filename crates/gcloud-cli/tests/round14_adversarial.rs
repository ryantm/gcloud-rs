use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;

fn gcloud_bin() -> String {
    env!("CARGO_BIN_EXE_gcloud-rs").to_string()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r14_{}_{}_{}",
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
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        captured,
        handle,
    )
}

#[test]
fn r14_s1_ini_percent_escaping_and_empty_section_pruning() {
    let cfg = temp_dir("ini_pct");
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "proxy/password", "a%20b%c"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let raw = std::fs::read_to_string(cfg.join("configurations/config_default")).unwrap();
    assert!(
        raw.contains("a%%20b%%c"),
        "expected %% escaping in INI: {raw}"
    );

    let get = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "proxy/password"])
        .output()
        .unwrap();
    assert_eq!(get.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&get.stdout).trim(), "a%20b%c");

    // Unset should keep [proxy] header in INI (matching Python configparser) while omitting it from `config list`
    let unset = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "unset", "proxy/password"])
        .output()
        .unwrap();
    assert_eq!(unset.status.code(), Some(0));
    let list_after = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "list"])
        .output()
        .unwrap();
    assert_eq!(list_after.status.code(), Some(0));
    assert!(
        !String::from_utf8_lossy(&list_after.stdout).contains("[proxy]"),
        "empty section should not appear in config list: {}",
        String::from_utf8_lossy(&list_after.stdout)
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s1_empty_env_var_and_property_validators() {
    let cfg = temp_dir("env_val");
    // Empty CLOUDSDK_CORE_PROJECT="" should NOT fall back or return ok silently in get-value
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "")
        .args(["config", "get-value", "core/project"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    // Invalid project ID rejected by ProjectValidator
    let bad_proj = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/project", "INVALID_UPPER_PROJECT!"])
        .output()
        .unwrap();
    assert_eq!(bad_proj.status.code(), Some(1));

    // Endpoint override without trailing slash rejected
    let bad_ep = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "api_endpoint_overrides/compute",
            "https://example.com",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_ep.status.code(), Some(1));

    // Valid endpoint override with trailing slash accepted
    let ok_ep = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "api_endpoint_overrides/compute",
            "https://example.com/",
        ])
        .output()
        .unwrap();
    assert_eq!(ok_ep.status.code(), Some(0));

    // Empty value for choice property rejected
    let empty_choice = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "proxy/type", ""])
        .output()
        .unwrap();
    assert_eq!(empty_choice.status.code(), Some(1));

    // Non-existent core/custom_ca_certs_file rejected
    let bad_ca = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "set",
            "core/custom_ca_certs_file",
            "/nonexistent/ca.pem",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_ca.status.code(), Some(1));
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s1_iam_headers_request_attribution_and_http_timeout_zero() {
    let cfg = temp_dir("hdrs");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "test-token-r14\n").unwrap();
    let auth_tok_file = cfg.join("authz.txt");
    std::fs::write(&auth_tok_file, "secret-authz-token\n").unwrap();
    let (base, captured, handle) =
        spawn_capture_server(vec![(200, r#"{"projects":[]}"#.to_string())]);

    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .env("CLOUDSDK_CORE_HTTP_TIMEOUT", "0")
        .env("CLOUDSDK_METRICS_REQUEST_ATTRIBUTION", "custom-tag")
        .env("CLOUDSDK_AUTH_AUTHORITY_SELECTOR", "my-selector")
        .env(
            "CLOUDSDK_AUTH_AUTHORIZATION_TOKEN_FILE",
            auth_tok_file.to_str().unwrap(),
        )
        .args([
            "projects",
            "list",
            &format!("--access-token-file={}", tok_file.display()),
            "--format=json",
        ])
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
    assert_eq!(reqs.len(), 1);
    let hdrs = &reqs[0].2;
    let ua = hdrs
        .iter()
        .find(|(k, _)| k == "user-agent")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    assert!(ua.contains("custom-tag"), "UA missing attribution: {ua}");
    assert_eq!(
        hdrs.iter()
            .find(|(k, _)| k == "x-goog-iam-authority-selector")
            .map(|(_, v)| v.as_str()),
        Some("my-selector")
    );
    assert_eq!(
        hdrs.iter()
            .find(|(k, _)| k == "x-goog-iam-authorization-token")
            .map(|(_, v)| v.as_str()),
        Some("secret-authz-token")
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s1_disable_credentials_allows_print_access_token() {
    let cfg = temp_dir("disable_creds");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r14-test-tok\n").unwrap();
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_DISABLE_CREDENTIALS", "true")
        .args([
            "auth",
            "print-access-token",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "ya29.r14-test-tok"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s2_flags_file_empty_and_bool_preservation() {
    let cfg = temp_dir("flags_file");
    let empty_ff = cfg.join("empty.yaml");
    std::fs::write(&empty_ff, "").unwrap();
    let out_empty = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "list",
            &format!("--flags-file={}", empty_ff.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(out_empty.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out_empty.stderr).contains("is empty"),
        "stderr: {}",
        String::from_utf8_lossy(&out_empty.stderr)
    );

    let bool_ff = cfg.join("bool.yaml");
    std::fs::write(&bool_ff, "--all: false\n").unwrap();
    let out_bool = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "list",
            &format!("--flags-file={}", bool_ff.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(out_bool.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out_bool.stdout);
    assert!(
        stdout.lines().count() > 50,
        "expected --all enabled from `--all: false`, got {} lines",
        stdout.lines().count()
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s2_declarative_iam_and_validation() {
    let cfg = temp_dir("decl_iam");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "tok-r14\n").unwrap();

    // GET_IAM_POLICY accepts --filter (proceeds past arg parsing to auth/network, NOT exit 2)
    let get_iam = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "pubsub",
            "topics",
            "get-iam-policy",
            "my-topic",
            "--filter=bindings",
            "--project=test-proj",
        ])
        .output()
        .unwrap();
    assert_eq!(
        get_iam.status.code(),
        Some(1),
        "expected exit 1 (auth), got {:?}: {}",
        get_iam.status.code(),
        String::from_utf8_lossy(&get_iam.stderr)
    );

    // SET_IAM_POLICY requires positional POLICY_FILE (exit 2 when missing)
    let set_iam_missing = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "pubsub",
            "topics",
            "set-iam-policy",
            "my-topic",
            "--project=test-proj",
        ])
        .output()
        .unwrap();
    assert_eq!(set_iam_missing.status.code(), Some(2));

    // ADD_IAM_POLICY_BINDING executes getIamPolicy -> setIamPolicy on declarative command
    let (base, captured, handle) = spawn_capture_server(vec![
        (200, r#"{"etag":"abc","bindings":[]}"#.to_string()),
        (
            200,
            r#"{"etag":"def","bindings":[{"role":"roles/viewer","members":["user:a@b.com"]}]}"#
                .to_string(),
        ),
    ]);
    let add_iam = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &base)
        .args([
            "pubsub",
            "topics",
            "add-iam-policy-binding",
            "my-topic",
            "--member=user:a@b.com",
            "--role=roles/viewer",
            "--project=test-proj",
            &format!("--access-token-file={}", tok_file.display()),
            "--format=json",
        ])
        .output()
        .unwrap();
    handle.join().unwrap();
    assert_eq!(
        add_iam.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&add_iam.stderr)
    );
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].1.contains(":getIamPolicy"), "req0: {}", reqs[0].1);
    assert!(reqs[1].1.contains(":setIamPolicy"), "req1: {}", reqs[1].1);

    // --tags list accepted on compute instances create (not rejected as dict!)
    let tags_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "compute",
            "instances",
            "create",
            "vm1",
            "--zone=us-central1-a",
            "--tags=http-server,https-server",
            "--project=test-proj",
        ])
        .output()
        .unwrap();
    assert_eq!(
        tags_out.status.code(),
        Some(1),
        "expected exit 1 (auth), not 2: {}",
        String::from_utf8_lossy(&tags_out.stderr)
    );

    // Leading/double comma in dict flag rejected with exit 2
    let bad_dict = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "workflows",
            "deploy",
            "wf1",
            "--source=wf.yaml",
            "--labels=a=1,,b=2",
            "--project=test-proj",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_dict.status.code(), Some(2));

    // Custom --page-size=unlimited rejected on identity groups search
    let bad_ps = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "identity",
            "groups",
            "search",
            "--organization=123",
            "--labels=a=b",
            "--page-size=unlimited",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_ps.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s3_info_anonymize_and_format_with_show_log() {
    let cfg = temp_dir("info_anon");
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/project", "my-secret-proj-123"])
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
    let out = String::from_utf8_lossy(&anon.stdout);
    assert!(!out.contains("my-secret-proj-123"), "project leaked: {out}");
    assert!(!out.contains("alice@example.com"), "account leaked: {out}");

    // --format takes precedence over --show-log
    let fmt_log = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["info", "--show-log", "--format=value(config.project)"])
        .output()
        .unwrap();
    assert_eq!(fmt_log.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&fmt_log.stdout).trim(),
        "my-secret-proj-123"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r14_s4_pre_project_validation_and_storage_and_plugins() {
    let cfg = temp_dir("s4_checks");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "tok-r14\n").unwrap();

    // Missing required args fail with exit 2 even when project is unset
    for cmd_args in [
        vec!["services", "enable"],
        vec!["compute", "instances", "delete"],
        vec!["storage", "buckets", "create"],
        vec!["logging", "read", "--freshness=bogus"],
        vec!["dataflow", "jobs", "list", "--status=bogus"],
        vec!["kms", "keyrings", "list"],
        vec!["sql", "databases", "list"],
        vec!["run", "services", "describe"],
        vec!["iam", "service-accounts", "create"],
        vec!["dns", "record-sets", "list", "--zone=z1", "--type=A"],
        vec![
            "pubsub",
            "subscriptions",
            "create",
            "sub1",
            "--topic=t1",
            "--message-retention-duration=bogus",
        ],
        vec![
            "spanner",
            "instances",
            "create",
            "i1",
            "--config=c",
            "--description=d",
            "--edition=edition-unspecified",
        ],
        vec![
            "iam",
            "service-accounts",
            "keys",
            "list",
            "--iam-account=sa@p.iam.gserviceaccount.com",
            "--created-before=notadate",
        ],
    ] {
        let out = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args(&cmd_args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "cmd {:?} should exit 2, got {:?}: {}",
            cmd_args,
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Bare non-gs:// storage URL rejected locally with exit 1 (0 HTTP calls)
    let bare_ls = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "storage",
            "ls",
            "mybucket",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(bare_ls.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bare_ls.stderr).contains("gs://"),
        "stderr: {}",
        String::from_utf8_lossy(&bare_ls.stderr)
    );

    // storage ls -b, -l, --json against mock GCS server
    let (gcs_base, gcs_cap, gcs_handle) = spawn_capture_server(vec![
        (200, r#"{"name":"b1"}"#.to_string()),
        (
            200,
            r#"{"items":[{"name":"f.txt","size":"42","updated":"2026-01-01T00:00:00Z"}]}"#
                .to_string(),
        ),
        (
            200,
            r#"{"items":[{"name":"f.txt","size":"42","updated":"2026-01-01T00:00:00Z"}]}"#
                .to_string(),
        ),
    ]);
    let ls_b = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gcs_base)
        .args([
            "storage",
            "ls",
            "-b",
            "gs://b1",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(ls_b.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&ls_b.stdout), "gs://b1/\n");

    let ls_l = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gcs_base)
        .args([
            "storage",
            "ls",
            "-l",
            "gs://b1",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(ls_l.status.code(), Some(0));
    let l_out = String::from_utf8_lossy(&ls_l.stdout);
    assert!(
        l_out.contains("42") && l_out.contains("TOTAL: 1 objects"),
        "{l_out}"
    );

    let ls_j = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gcs_base)
        .args([
            "storage",
            "ls",
            "--json",
            "gs://b1",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .output()
        .unwrap();
    gcs_handle.join().unwrap();
    assert_eq!(ls_j.status.code(), Some(0));
    let j_val: serde_json::Value = serde_json::from_slice(&ls_j.stdout).unwrap();
    assert!(j_val.is_array());
    assert_eq!(gcs_cap.lock().unwrap().len(), 3);

    // gsutil mb --retention 1m sends 2678400 (31 days), NOT 60!
    let (mb_base, mb_cap, mb_handle) =
        spawn_capture_server(vec![(200, r#"{"name":"ret-bkt"}"#.to_string())]);
    let mb_out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &mb_base)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .args([
            "--multicall",
            "gsutil",
            "mb",
            "-p",
            "p1",
            "--retention",
            "1m",
            "gs://ret-bkt",
        ])
        .output()
        .unwrap();
    assert_eq!(
        mb_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&mb_out.stderr)
    );
    mb_handle.join().unwrap();
    let mb_body: serde_json::Value = serde_json::from_str(&mb_cap.lock().unwrap()[0].3).unwrap();
    assert_eq!(
        mb_body
            .pointer("/retentionPolicy/retentionPeriod")
            .and_then(|v| v.as_str()),
        Some("2678400")
    );

    // gsutil hash rejects -z and --bad
    let sample = cfg.join("sample.txt");
    std::fs::write(&sample, "hello").unwrap();
    for bad_flag in ["-z", "--bad"] {
        let h_out = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args([
                "--multicall",
                "gsutil",
                "hash",
                bad_flag,
                sample.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(h_out.status.code(), Some(1));
    }

    // bq query --dry_run=bogus fails locally with exit 1 (does NOT execute query!)
    let bq_bad = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "--multicall",
            "bq",
            "--project_id=p1",
            "query",
            "--dry_run=bogus",
            "SELECT 1",
        ])
        .output()
        .unwrap();
    assert_eq!(bq_bad.status.code(), Some(1));

    // bq ls --unknown_flag fails locally with exit 1
    let bq_unk = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "--multicall",
            "bq",
            "--project_id=p1",
            "ls",
            "--unknown_flag",
        ])
        .output()
        .unwrap();
    assert_eq!(bq_unk.status.code(), Some(1));

    // docker-credential-gcloud bogus exits 0 with empty output
    let dcg = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["--multicall", "docker-credential-gcloud", "bogus"])
        .output()
        .unwrap();
    assert_eq!(dcg.status.code(), Some(0));
    assert!(dcg.stdout.is_empty());
    assert!(dcg.stderr.is_empty());

    // git-credential-gcloud --ignore-unknown get works on *.sourcemanager.dev
    let mut gcg = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .args([
            "--multicall",
            "git-credential-gcloud",
            "--ignore-unknown",
            "get",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    gcg.stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=my-org.sourcemanager.dev\n\n")
        .unwrap();
    let gcg_out = gcg.wait_with_output().unwrap();
    assert_eq!(gcg_out.status.code(), Some(0));
    let gcg_stdout = String::from_utf8_lossy(&gcg_out.stdout);
    assert!(gcg_stdout.contains("password=tok-r14"), "{gcg_stdout}");

    let _ = std::fs::remove_dir_all(&cfg);
}
