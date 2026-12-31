use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_format::{DisplayOptions, filter, format_list, format_single};
use gcloud_http::{HttpClient, HttpRequest, redact_body_secrets, redact_url_secrets};
use indexmap::IndexMap;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Mutex, OnceLock};

static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.get_or_init(|| Mutex::new(())).lock().unwrap()
}

fn gcloud_bin() -> &'static str {
    env!("CARGO_BIN_EXE_gcloud-rs")
}

fn run_cli(args: &[&str], cfg_dir: &std::path::Path) -> (i32, String, String) {
    let out = std::process::Command::new(gcloud_bin())
        .args(args)
        .env("CLOUDSDK_CONFIG", cfg_dir)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn test_cross_resource_delete_and_empty_segment_blocked() {
    let tmp = tempfile::tempdir().unwrap();
    // 1. validate_api_path rejects empty path segments
    assert!(gcloud_commands::validate_api_path("gcloud.test", "v1/projects/").is_err());
    assert!(gcloud_commands::validate_api_path("gcloud.test", "v1/projects//zones").is_err());
    assert!(gcloud_commands::validate_api_path("gcloud.test", "/v1/projects/p").is_err());

    // 2. Cross-resource DELETE redirections must fail before any HTTP call
    let bad_cmds: &[&[&str]] = &[
        &["projects", "delete", ""],
        &["projects", "delete", "my-proj/sub"],
        &[
            "compute",
            "instances",
            "delete",
            "inst/sub",
            "--project=p",
            "--zone=us-central1-a",
        ],
        &[
            "spanner",
            "instances",
            "delete",
            "i/databases/db",
            "--project=p",
        ],
        &[
            "spanner",
            "databases",
            "delete",
            "db/backups/b",
            "--instance=i",
            "--project=p",
        ],
        &[
            "iam",
            "service-accounts",
            "delete",
            "projects/p/roles/r",
            "--project=p",
        ],
        &[
            "pubsub",
            "topics",
            "delete",
            "projects/p/subscriptions/s",
            "--project=p",
        ],
        &["storage", "buckets", "delete", "gs://my-bucket/obj.txt"],
        &[
            "workflows",
            "delete",
            "",
            "--location=us-central1",
            "--project=p",
        ],
    ];
    for args in bad_cmds {
        let (rc, _, err) = run_cli(args, tmp.path());
        assert_ne!(
            rc, 0,
            "Command {:?} must fail validation (stderr={err})",
            args
        );
    }
}

#[test]
fn test_docker_and_git_cred_reject_backslash_and_nonroot_path() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "ya29.test").unwrap();

    // docker-credential-gcloud get rejects backslash host-confusion and non-root paths
    for bad_host in [
        "https://gcr.io\\@evil.com",
        "https://gcr.io/subpath",
        "https://gcr.io?q=1",
        "https://gcr.io#frag",
    ] {
        let mut child = std::process::Command::new(gcloud_bin())
            .args(["--multicall", "docker-credential-gcloud", "get"])
            .env("CLOUDSDK_CONFIG", tmp.path())
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(bad_host.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            !out.status.success(),
            "docker-credential-gcloud must reject {bad_host}"
        );
    }

    // git-credential-gcloud get rejects backslash in host
    let mut child = std::process::Command::new(gcloud_bin())
        .args(["--multicall", "git-credential-gcloud", "get"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=source.developers.google.com\\@evil.com\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        !out.status.success() || out.stdout.is_empty(),
        "git-credential-gcloud must not emit token for backslash host"
    );
}

#[test]
fn test_gsutil_rm_dir_guard_and_rb_object_rejection() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "ya29.test").unwrap();

    // gsutil rm -a gs://bucket/dir/ must refuse trailing-slash directory without -r
    let out = std::process::Command::new(gcloud_bin())
        .args(["--multicall", "gsutil", "rm", "-a", "gs://my-bucket/dir/"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "gsutil rm -a gs://bucket/dir/ must fail"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.to_lowercase().contains("directory") || err.contains("-r"),
        "expected directory guard message, got: {err}"
    );

    // gsutil rb must reject object URL
    let out2 = std::process::Command::new(gcloud_bin())
        .args(["--multicall", "gsutil", "rb", "gs://my-bucket/some-obj"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .output()
        .unwrap();
    assert!(
        !out2.status.success(),
        "gsutil rb with object URL must fail"
    );
}

#[test]
fn test_http_redaction_and_eof_hardening() {
    // 1. Relative URL redaction (Location: /cb?code=SECRET#access_token=TOK)
    let red_rel = redact_url_secrets("/cb?code=MY_AUTH_CODE&state=ok#access_token=MY_TOK");
    assert!(!red_rel.contains("MY_AUTH_CODE"), "code leaked: {red_rel}");
    assert!(
        !red_rel.contains("MY_TOK"),
        "access_token leaked: {red_rel}"
    );
    assert!(red_rel.contains("state=ok"), "non-secret lost: {red_rel}");

    // 2. Mixed form+JSON and non-canonical case JSON key redaction
    let mixed = "client_secret=FORM_SEC&payload={\"ACCESS_TOKEN\":\"JSON_TOK\",\"Refresh_Token\":\"REF_TOK\"}";
    let red_mixed = redact_body_secrets(mixed);
    assert!(
        !red_mixed.contains("FORM_SEC"),
        "form secret leaked: {red_mixed}"
    );
    assert!(
        !red_mixed.contains("JSON_TOK"),
        "uppercase JSON token leaked: {red_mixed}"
    );
    assert!(
        !red_mixed.contains("REF_TOK"),
        "mixed-case JSON token leaked: {red_mixed}"
    );

    // 3. Truncated HTTP/1.1 response without header terminator must error (not return Ok(200))
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n");
            let _ = s.flush();
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let _g = env_lock();
    let prev = std::env::var("CLOUDSDK_CONFIG").ok();
    unsafe {
        std::env::set_var("CLOUDSDK_CONFIG", tmp.path());
    }
    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.test".into());
    let client = HttpClient::from_context(&ctx).unwrap();
    let res = client.execute(&HttpRequest {
        method: "GET".into(),
        url: format!("http://{addr}/test"),
        headers: IndexMap::new(),
        body: Vec::new(),
    });
    handle.join().unwrap();
    assert!(
        res.is_err(),
        "truncated HTTP headers before CRLFCRLF must error"
    );

    // 4. Truncated chunked response without final trailer CRLF must error
    let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let handle2 = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener2.accept() {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n",
            );
            let _ = s.flush();
        }
    });
    let res2 = client.execute(&HttpRequest {
        method: "GET".into(),
        url: format!("http://{addr2}/test"),
        headers: IndexMap::new(),
        body: Vec::new(),
    });
    handle2.join().unwrap();
    unsafe {
        match prev {
            Some(v) => std::env::set_var("CLOUDSDK_CONFIG", v),
            None => std::env::remove_var("CLOUDSDK_CONFIG"),
        }
    }
    assert!(
        res2.is_err(),
        "truncated chunked body without closing CRLF must error"
    );
}

#[test]
fn test_config_none_activation_and_boolean_property_validation() {
    let tmp = tempfile::tempdir().unwrap();
    // 1. Activating NONE must succeed without creating config_NONE
    let (rc, _, err) = run_cli(
        &["config", "configurations", "activate", "NONE"],
        tmp.path(),
    );
    assert_eq!(rc, 0, "activate NONE failed: {err}");
    assert!(
        !tmp.path()
            .join("configurations")
            .join("config_NONE")
            .exists(),
        "config_NONE must never be written to disk"
    );

    // 2. config configurations list must not synthesize NONE
    let (rc, out, _) = run_cli(
        &["config", "configurations", "list", "--format=json"],
        tmp.path(),
    );
    assert_eq!(rc, 0);
    assert!(
        !out.contains("\"NONE\""),
        "NONE must not appear in list: {out}"
    );

    // 3. config unset under active NONE must fail
    let (rc, _, _) = run_cli(&["config", "unset", "core/project"], tmp.path());
    assert_ne!(rc, 0, "config unset under NONE must fail");

    // 4. Create a config and check newly added upstream boolean properties
    let (rc, _, _) = run_cli(
        &["config", "configurations", "create", "default"],
        tmp.path(),
    );
    assert_eq!(rc, 0);
    let (rc, _, _) = run_cli(&["config", "set", "functions/gen2", "bogus"], tmp.path());
    assert_ne!(rc, 0, "functions/gen2 must reject non-boolean value");
    let (rc, _, _) = run_cli(&["config", "set", "functions/gen2", "true"], tmp.path());
    assert_eq!(rc, 0, "functions/gen2 must accept true");
}

#[test]
fn test_auth_static_token_precedence_with_scopes() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "static-tok-123\n").unwrap();

    // When auth/access_token_file is set, passing --scopes must fail closed
    // instead of silently bypassing precedence to stored credentials.
    let out = std::process::Command::new(gcloud_bin())
        .args([
            "auth",
            "print-access-token",
            "--scopes=https://www.googleapis.com/auth/cloud-platform",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "access_token_file with --scopes must fail closed; stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn test_format_yaml_nested_seq_quoted_key_root_block_and_uri_empty_format() {
    let yaml_opts = DisplayOptions {
        format: Some("yaml".into()),
        default_format: "yaml".into(),
        ..Default::default()
    };

    // 1. Nested sequence of mappings >80 chars must round-trip cleanly
    let nested = json!([[{"desc": format!("{} tail", "a".repeat(75))}]]);
    let rendered = format_single(&nested, &yaml_opts);
    let parsed: serde_json::Value = serde_yaml_ng::from_str(&rendered)
        .unwrap_or_else(|e| panic!("nested seq YAML parse failed: {e}\n{rendered}"));
    assert_eq!(parsed, nested);

    // 2. Quoted mapping key containing ": " must not corrupt YAML
    let quoted_key = json!({"a: b": format!("{} tail", "x".repeat(75))});
    let rendered_qk = format_single(&quoted_key, &yaml_opts);
    let parsed_qk: serde_json::Value = serde_yaml_ng::from_str(&rendered_qk)
        .unwrap_or_else(|e| panic!("quoted-key YAML parse failed: {e}\n{rendered_qk}"));
    assert_eq!(parsed_qk, quoted_key);

    // 3. Root-level multiline block scalar containing ISO timestamp must preserve literal text
    let root_blk = json!("line1\n2025-01-15T10:00:00Z");
    let rendered_rb = format_single(&root_blk, &yaml_opts);
    let parsed_rb: serde_json::Value = serde_yaml_ng::from_str(&rendered_rb)
        .unwrap_or_else(|e| panic!("root block YAML parse failed: {e}\n{rendered_rb}"));
    assert_eq!(parsed_rb, root_blk);

    // 4. --format=default returns YAML (not config), whereas --format=[export] merges onto config
    let cfg_obj = json!({"core": {"project": "demo"}});
    let out_default = format_single(
        &cfg_obj,
        &DisplayOptions {
            format: Some("default".into()),
            default_format: "config".into(),
            ..Default::default()
        },
    );
    assert!(
        out_default.contains("core:\n  project: demo"),
        "bare --format=default must render YAML, got: {out_default}"
    );

    // 5. --uri with empty/whitespace --format="" still prints URI
    let uri_out = format_list(
        vec![json!({"selfLink": "https://example.com/v1/items/1"})],
        &DisplayOptions {
            format: Some("   ".into()),
            default_format: "table(name)".into(),
            uri: true,
            ..Default::default()
        },
    );
    assert_eq!(uri_out, "https://example.com/v1/items/1\n");

    // 6. Independent last-wins config[export,no-export] and export-over-unset precedence
    let out_no_export = format_single(
        &cfg_obj,
        &DisplayOptions {
            format: Some("config[export,no-export]".into()),
            default_format: "config".into(),
            ..Default::default()
        },
    );
    assert!(
        !out_no_export.contains("export "),
        "no-export must win over earlier export: {out_no_export}"
    );
    let out_export_unset = format_single(
        &cfg_obj,
        &DisplayOptions {
            format: Some("config[export,unset]".into()),
            default_format: "config".into(),
            ..Default::default()
        },
    );
    assert!(
        out_export_unset.contains("export core_project=demo"),
        "export must take precedence over unset when both active: {out_export_unset}"
    );
    let out_unset = format_single(
        &cfg_obj,
        &DisplayOptions {
            format: Some("config[export,no-export,unset]".into()),
            default_format: "config".into(),
            ..Default::default()
        },
    );
    assert!(
        out_unset.contains("unset core_project"),
        "unset must apply once export is disabled: {out_unset}"
    );

    // 7. Flattened projected emits `<sep>None` when all projected keys are missing on a record,
    // and emits explicit JSON null as `<key><sep>None` (matching upstream FlattenedPrinter).
    let flat_out = format_list(
        vec![json!({"other": 1}), json!({"name": "ok"})],
        &DisplayOptions {
            format: Some("flattened[separator='='](name)".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert_eq!(flat_out, "---\n=None\n---\nname=ok\n");
    let flat_null = format_list(
        vec![json!({"name": null}), json!({"name": "ok"})],
        &DisplayOptions {
            format: Some("flattened[separator='='](name)".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert_eq!(flat_null, "---\nname=None\n---\nname=ok\n");

    // 8. Table multi-line header and title do not corrupt borders
    let tbl_out = format_list(
        vec![json!({"id": "1"})],
        &DisplayOptions {
            format: Some("table[box,title='Line1\nLine2'](id:label='ColA\nColB')".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert!(tbl_out.contains("Line1") && tbl_out.contains("Line2"));
    assert!(tbl_out.contains("ColA") && tbl_out.contains("ColB"));
}

#[test]
fn test_filter_edge_cases_and_declarative_label_merge() {
    // 1. Bare operator before () must fail validation; spaced `name = = foo` parses `=` as literal RHS
    assert!(filter::validate_filter("=()").is_err());
    assert!(filter::validate_filter(":()").is_err());
    assert!(filter::validate_filter("< = ()").is_err());
    assert!(filter::validate_filter("name == foo").is_err());
    assert!(filter::validate_filter("name = = foo").is_ok());

    // 2. Trailing comma outside IN-list does not merge next negated term
    let item_running = json!({"tags": "a,", "status": "RUNNING"});
    let item_term = json!({"tags": "a,", "status": "TERMINATED"});
    assert!(filter::matches_filter(
        &item_running,
        "tags=a, -status=TERMINATED"
    ));
    assert!(!filter::matches_filter(
        &item_term,
        "tags=a, -status=TERMINATED"
    ));

    // 3. Declarative PATCH --update-labels merges with existing labels via GET+PATCH
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured_patch = std::sync::Arc::new(Mutex::new(String::new()));
    let cap_clone = captured_patch.clone();
    let server = std::thread::spawn(move || {
        for i in 0..2 {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                if i == 0 {
                    let body = r#"{"name":"projects/p/locations/us-central1/repositories/r1","labels":{"existing":"keep","old":"v1"}}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes());
                } else {
                    *cap_clone.lock().unwrap() = req;
                    let body = r#"{"name":"projects/p/locations/us-central1/repositories/r1","labels":{"existing":"keep","old":"v1","added":"v2"}}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes());
                }
            }
        }
    });

    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok");
    std::fs::write(&tok_file, "fake-token").unwrap();
    let out = std::process::Command::new(gcloud_bin())
        .args([
            "artifacts",
            "repositories",
            "update",
            "r1",
            "--location=us-central1",
            "--update-labels=added=v2",
            "--project=p",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_ARTIFACTREGISTRY",
            format!("http://{addr}/"),
        )
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(
        out.status.success(),
        "artifacts repositories update --update-labels failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let patch_req = captured_patch.lock().unwrap().clone();
    let patch_body = patch_req.split("\r\n\r\n").nth(1).unwrap_or("");
    let parsed_body: serde_json::Value = serde_json::from_str(patch_body)
        .unwrap_or_else(|e| panic!("invalid JSON PATCH body: {e}\n{patch_req}"));
    assert_eq!(parsed_body["labels"]["existing"], "keep");
    assert_eq!(parsed_body["labels"]["old"], "v1");
    assert_eq!(parsed_body["labels"]["added"], "v2");
}
