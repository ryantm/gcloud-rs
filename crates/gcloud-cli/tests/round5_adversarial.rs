use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

fn gcloud_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn spawn_capture_http_server(
    responses: Vec<String>,
) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let handle = thread::spawn(move || {
        for raw_resp in responses {
            if let Ok((mut s, _)) = listener.accept() {
                let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                cap_clone
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let _ = s.write_all(raw_resp.as_bytes());
                let _ = s.flush();
            }
        }
    });
    (format!("http://{addr}"), captured, handle)
}

#[test]
fn test_crlf_header_injection_rejected_and_http_oversized_cl_no_oom() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, captured, _h) = spawn_capture_http_server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 999999999999\r\n\r\n".to_string(),
    ]);
    let base_slash = format!("{base}/");
    // 1. CRLF injection via CLOUDSDK_BILLING_QUOTA_PROJECT must be rejected BEFORE sending anything
    let out = Command::new(gcloud_bin())
        .args(["projects", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base_slash,
        )
        .env(
            "CLOUDSDK_BILLING_QUOTA_PROJECT",
            "proj\r\nX-Injected: smuggled",
        )
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert!(
        captured.lock().unwrap().is_empty(),
        "CRLF-injected request must never reach the wire"
    );

    // 2. Untrusted huge Content-Length must fail cleanly without OOM abort
    let out2 = Command::new(gcloud_bin())
        .args(["projects", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base_slash,
        )
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(1));
    let err2 = String::from_utf8_lossy(&out2.stderr);
    assert!(
        err2.contains("exceeds maximum limit"),
        "expected bounded body limit error, got: {err2}"
    );
}

#[test]
fn test_log_http_redacts_form_with_newline_and_secret_manager_payload_data() {
    let redacted_form =
        gcloud_http::redact_body_secrets("client_secret=supersecret&refresh_token=1//abc\n");
    assert!(!redacted_form.contains("supersecret"));
    assert!(!redacted_form.contains("1//abc"));

    let redacted_pct = gcloud_http::redact_body_secrets("client%5Fsecret=topsecret&grant_type=x");
    assert!(!redacted_pct.contains("topsecret"));

    let redacted_json = gcloud_http::redact_body_secrets(
        r#"{"payload":{"data":"c2VjcmV0LXBheWxvYWQ="},"plaintext":"kmspw","private_key":"pem"}"#,
    );
    assert!(!redacted_json.contains("c2VjcmV0LXBheWxvYWQ="));
    assert!(!redacted_json.contains("kmspw"));
    assert!(!redacted_json.contains("pem"));

    let redacted_url =
        gcloud_http::redact_url_secrets("https://example.com/cb?code=mycode#access_token=myfrag");
    assert!(!redacted_url.contains("mycode"));
    assert!(!redacted_url.contains("myfrag"));
}

#[test]
fn test_declarative_lro_polling_blocks_cross_origin_ssrf_and_token_exfil() {
    let tmp = tempfile::tempdir().unwrap();
    let (evil_base, evil_cap, _eh) = spawn_capture_http_server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_string(),
    ]);
    let op_body = format!(r#"{{"name":"{evil_base}/steal-token"}}"#);
    let api_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        op_body.len(),
        op_body
    );
    let (api_base, _api_cap, _ah) = spawn_capture_http_server(vec![api_resp]);

    let out = Command::new(gcloud_bin())
        .args([
            "workflows",
            "delete",
            "my-wf",
            "--location=us-central1",
            "--project=my-proj",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.super-secret-bearer")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_WORKFLOWS", &api_base)
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert!(
        evil_cap.lock().unwrap().is_empty(),
        "LRO poller must NEVER send bearer token to cross-origin URL"
    );
}

#[test]
fn test_path_traversal_and_fragment_injection_blocked_on_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, captured, _h) = spawn_capture_http_server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_string(),
    ]);

    // 1. compute instances delete ../disks/prod-disk must fail BEFORE hitting network
    let out1 = Command::new(gcloud_bin())
        .args([
            "compute",
            "instances",
            "delete",
            "../disks/prod-disk",
            "--zone=us-central1-a",
            "--project=p",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base)
        .output()
        .unwrap();
    assert_ne!(out1.status.code(), Some(0));
    assert!(captured.lock().unwrap().is_empty());

    // 2. iam service-accounts keys delete with `#x` must fail BEFORE hitting network
    let out2 = Command::new(gcloud_bin())
        .args([
            "iam",
            "service-accounts",
            "keys",
            "delete",
            "k1",
            "--iam-account=sa@p.iam.gserviceaccount.com#x",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAM", &base)
        .output()
        .unwrap();
    assert_ne!(out2.status.code(), Some(0));
    assert!(captured.lock().unwrap().is_empty());

    // 3. gsutil rm gs://my-bucket#x/obj must be rejected BEFORE hitting network (NEVER DELETE /storage/v1/b/my-bucket!)
    let (gs_base, gs_cap, _gsh) = spawn_capture_http_server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_string(),
    ]);
    let out3 = Command::new(gcloud_bin())
        .args(["--multicall", "gsutil", "rm", "gs://my-bucket#x/obj"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("STORAGE_EMULATOR_HOST", &gs_base)
        .output()
        .unwrap();
    assert_ne!(out3.status.code(), Some(0));
    let reqs = gs_cap.lock().unwrap();
    assert!(
        reqs.is_empty(),
        "gsutil must reject # in bucket name before sending HTTP, got: {reqs:?}"
    );
}

#[test]
fn test_storage_rm_safety_and_secrets_out_file_and_logging_freshness_no_panic() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. storage rm --all-versions gs://b without --recursive must fail closed
    let out1 = Command::new(gcloud_bin())
        .args(["storage", "rm", "--all-versions", "gs://my-bucket"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_ne!(out1.status.code(), Some(0));

    // 2. storage rm gs://b/dir/ without --recursive must fail closed
    let out2 = Command::new(gcloud_bin())
        .args(["storage", "rm", "gs://my-bucket/dir/"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_ne!(out2.status.code(), Some(0));

    // 3. secrets versions access --out-file writes 0600 file and emits empty stdout
    let body = r#"{"payload":{"data":"c2VjcmV0LWRhdGE="}}"#;
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    let (sm_base, _sm_cap, _smh) = spawn_capture_http_server(vec![resp]);
    let sm_base_slash = format!("{sm_base}/");
    let secret_out = tmp.path().join("mysecret.bin");
    let out3 = Command::new(gcloud_bin())
        .args([
            "secrets",
            "versions",
            "access",
            "latest",
            "--secret=db-pass",
            "--project=p",
            &format!("--out-file={}", secret_out.display()),
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_SECRETMANAGER",
            &sm_base_slash,
        )
        .output()
        .unwrap();
    assert_eq!(
        out3.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out3.stderr)
    );
    assert!(
        out3.stdout.is_empty(),
        "secrets --out-file must not leak secret to stdout"
    );
    assert_eq!(std::fs::read(&secret_out).unwrap(), b"secret-data");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&secret_out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 4. logging read --freshness=9999999999999999 must exit 2 cleanly (no chrono panic)
    let out4 = Command::new(gcloud_bin())
        .args([
            "logging",
            "read",
            "--freshness=9999999999999999",
            "--project=p",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_eq!(out4.status.code(), Some(2));
}

#[test]
fn test_format_panics_eliminated_and_yaml_block_scalar_preserved() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. slice overflow must not panic
    let out1 = Command::new(gcloud_bin())
        .args([
            "components",
            "list",
            "--filter=id=core",
            "--format=value(id.slice(1::9223372036854775807))",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out1.status.code(), Some(0));

    // 2. firstof(, id) must not panic
    let out2 = Command::new(gcloud_bin())
        .args([
            "components",
            "list",
            "--filter=id=core",
            "--format=value(firstof(, id))",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out2.stdout).trim(), "core");

    // 3. Mixed numeric/string --sort-by on 30 items must not panic under driftsort
    let items: Vec<serde_json::Value> = (0..30)
        .map(|i| {
            let name = match i % 3 {
                0 => "2",
                1 => "10",
                _ => "1a",
            };
            serde_json::json!({"name": name})
        })
        .collect();
    let opts = gcloud_format::DisplayOptions {
        format: Some("value(name)".into()),
        sort_by: vec!["name".into()],
        ..Default::default()
    };
    let sorted_out = gcloud_format::format_list(items, &opts);
    assert_eq!(sorted_out.lines().count(), 30);

    // 4. YAML block scalar lines must NOT be quoted or line-wrapped
    let script = "line1\n  key: this is a very long line inside a literal block scalar that is definitely over eighty characters long\n  ts: 2025-01-15T10:00:00Z";
    let doc = serde_json::json!({"script": script});
    let yopts = gcloud_format::DisplayOptions {
        format: Some("yaml".into()),
        ..Default::default()
    };
    let rendered = gcloud_format::format_single(&doc, &yopts);
    let reparsed: serde_json::Value = serde_yaml_ng::from_str(&rendered).unwrap();
    assert_eq!(reparsed["script"].as_str(), Some(script));
}

#[test]
fn test_config_ini_injection_bool_y_and_plugins_round5() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. INI key injection via dynamic section must be rejected
    let out1 = Command::new(gcloud_bin())
        .args(["config", "set", "api_endpoint_overrides/compute=evil", "x"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_ne!(out1.status.code(), Some(0));

    // 2. Boolean `y` must evaluate as true (not suppressing user output!)
    let out2 = Command::new(gcloud_bin())
        .args(["config", "set", "core/user_output_enabled", "y"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(0));
    let out3 = Command::new(gcloud_bin())
        .args(["config", "list"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out3.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out3.stderr).contains("Your active configuration is:"),
        "core/user_output_enabled=y must keep user output enabled"
    );

    // 3. auth revoke --all <unknown_account> rejects unknown account with exit 1 (matching upstream gcloud)
    let out4 = Command::new(gcloud_bin())
        .args(["auth", "revoke", "--all", "a@b.com"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out4.status.code(), Some(1));

    // 4. docker-credential-gcr configure-docker --registries=... must write the requested registry
    let docker_dir = tmp.path().join("docker");
    let out5 = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "docker-credential-gcr",
            "configure-docker",
            "--registries=us-docker.pkg.dev",
        ])
        .env("DOCKER_CONFIG", &docker_dir)
        .output()
        .unwrap();
    assert_eq!(out5.status.code(), Some(0));
    let dcfg = std::fs::read_to_string(docker_dir.join("config.json")).unwrap();
    assert!(dcfg.contains("us-docker.pkg.dev"), "got: {dcfg}");

    // 5. emulators env-init must shell-quote IPv6 brackets `[::1]:8085` from env.yaml
    let emu_dir = tmp.path().join("pubsub_emu");
    std::fs::create_dir_all(&emu_dir).unwrap();
    std::fs::write(
        emu_dir.join("env.yaml"),
        "PUBSUB_EMULATOR_HOST: '[::1]:8085'\n",
    )
    .unwrap();
    let out6 = Command::new(gcloud_bin())
        .args([
            "beta",
            "emulators",
            "pubsub",
            "env-init",
            &format!("--data-dir={}", emu_dir.display()),
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out6.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out6.stdout),
        "export PUBSUB_EMULATOR_HOST='[::1]:8085'\n"
    );
}
