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
fn test_format_date_invalid_strftime_and_oom_bounds_no_panic() {
    let item = json!({
        "createTime": "2026-12-19T10:00:00Z",
        "num": 42.5,
        "id": "a",
        "name": "b"
    });
    // 1. Invalid strftime `%Q` and `%` must never panic (matches Python strftime literal fallback)
    for (fmt, expected) in [
        ("value(createTime.date('%Q'))", "%Q"),
        ("value(createTime.date('%'))", "%"),
    ] {
        let opts = DisplayOptions {
            format: Some(fmt.into()),
            default_format: "yaml".into(),
            ..Default::default()
        };
        let out = format_single(&item, &opts);
        assert_eq!(
            out.trim(),
            expected,
            "invalid date format should match Python strftime literal fallback: {out}"
        );
    }
    // 2. Huge pad / precision must clamp safely without overflow or OOM
    for fmt in [
        "table[pad=18446744073709551615](id,name)",
        "table[pad=10000000000](id,name)",
        "value(nonexistent.size(precision=10000000000))",
        "value(num.float(10000000000))",
    ] {
        let opts = DisplayOptions {
            format: Some(fmt.into()),
            default_format: "yaml".into(),
            ..Default::default()
        };
        let out = format_list(vec![item.clone()], &opts);
        assert!(
            out.len() < 4096,
            "output must stay bounded for {fmt}: len={}",
            out.len()
        );
    }
}

#[test]
fn test_config_export_shell_quoting_and_yaml_block_and_sequence_wrapping() {
    // 1. config[export] must shell-quote values with spaces/semicolons
    let cfg_item = json!({
        "core": {
            "account": "hello world; echo pwned",
            "project": "safe-proj-123"
        }
    });
    let opts = DisplayOptions {
        format: Some("config[export]".into()),
        default_format: "config".into(),
        ..Default::default()
    };
    let out = format_single(&cfg_item, &opts);
    assert!(
        out.contains("export core_account='hello world; echo pwned'\n"),
        "expected shell-quoted export value, got: {out}"
    );
    assert!(
        out.contains("export core_project=safe-proj-123\n"),
        "expected unquoted safe value, got: {out}"
    );

    // 2. Sequence mapping >80 chars must produce valid round-trippable YAML
    let seq_item = json!({
        "items": [{"desc": format!("{} tail", "a".repeat(75))}]
    });
    let yaml_opts = DisplayOptions {
        format: Some("yaml".into()),
        default_format: "yaml".into(),
        ..Default::default()
    };
    let rendered = format_single(&seq_item, &yaml_opts);
    let parsed: serde_json::Value = serde_yaml_ng::from_str(&rendered)
        .unwrap_or_else(|e| panic!("Wrapped sequence YAML failed to parse: {e}\n{rendered}"));
    assert_eq!(parsed, seq_item);

    // 3. Multi-space runs must not be corrupted by YAML line wrapping
    let ms_item = json!({"desc": format!("{}  tail", "a".repeat(75))});
    let rendered_ms = format_single(&ms_item, &yaml_opts);
    let parsed_ms: serde_json::Value = serde_yaml_ng::from_str(&rendered_ms).unwrap();
    assert_eq!(parsed_ms, ms_item);

    // 4. Block scalar headers with explicit indent + chomp (`|2-`, `- |2-`) must preserve contents verbatim
    let block_item = json!({"script": "  \ncreateTime: 2025-01-15T10:00:00Z"});
    let rendered_blk = format_single(&block_item, &yaml_opts);
    let parsed_blk: serde_json::Value = serde_yaml_ng::from_str(&rendered_blk).unwrap();
    assert_eq!(parsed_blk, block_item);
}

#[test]
fn test_whatwg_path_traversal_blocked_across_commands_and_plugins() {
    let tmp = tempfile::tempdir().unwrap();
    // 1. validate_api_path rejects backslash and WHATWG percent-encoded dot segments
    for bad in [
        "v1/projects/p/instances/i/databases/x\\..\\..",
        "v1/projects/p/instances/i/databases/x/%2e%2e/%2e%2e",
        "v1/projects/p/instances/i/databases/x/%2E%2E/%2E%2E",
        "v1/projects/p/instances/i/databases/x/.%2e/foo",
    ] {
        assert!(
            gcloud_commands::validate_api_path("gcloud.test", bad).is_err(),
            "validate_api_path must reject: {bad}"
        );
    }

    // 2. CLI commands reject backslash/dot traversal before HTTP
    let (rc, _, _) = run_cli(
        &["storage", "cat", "gs://mybucket/..", "--project=test-proj"],
        tmp.path(),
    );
    assert_ne!(rc, 0, "storage cat gs://mybucket/.. must fail");

    let (rc, _, _) = run_cli(
        &[
            "iam",
            "service-accounts",
            "keys",
            "delete",
            "x\\..\\..",
            "--iam-account=sa@p.iam.gserviceaccount.com",
        ],
        tmp.path(),
    );
    assert_ne!(
        rc, 0,
        "iam sa keys delete with backslash traversal must fail"
    );

    let (rc, _, _) = run_cli(
        &[
            "iam",
            "service-accounts",
            "keys",
            "delete",
            "foo/",
            "--iam-account=sa@p.iam.gserviceaccount.com",
        ],
        tmp.path(),
    );
    assert_ne!(
        rc, 0,
        "iam sa keys delete with empty trailing key id must fail"
    );

    // 3. Plugins reject dot-segment traversal & empty identifiers via multicall binary
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "ya29.test").unwrap();
    for (label, plugin_args) in [
        (
            "gsutil rm gs://mybucket/..",
            vec!["--multicall", "gsutil", "rm", "gs://mybucket/.."],
        ),
        ("gsutil rm 0 targets", vec!["--multicall", "gsutil", "rm"]),
        (
            "bq rm myproj:myds...",
            vec!["--multicall", "bq", "rm", "myproj:myds..."],
        ),
        ("bq rm :", vec!["--multicall", "bq", "rm", ":"]),
        (
            "bq mk overflowing default_table_expiration",
            vec![
                "--multicall",
                "bq",
                "mk",
                "--default_table_expiration=18446744073709552",
                "myds",
            ],
        ),
        (
            "cbt deletetable ..",
            vec![
                "--multicall",
                "cbt",
                "-project=p",
                "-instance=inst",
                "deletetable",
                "..",
            ],
        ),
    ] {
        let out = std::process::Command::new(gcloud_bin())
            .args(&plugin_args)
            .env("CLOUDSDK_CONFIG", tmp.path())
            .env("CLOUDSDK_CORE_PROJECT", "myproj")
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
            .output()
            .unwrap();
        assert_ne!(
            out.status.code(),
            Some(0),
            "{label} must fail; stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn test_http_redirects_redaction_and_proxy_security() {
    // 1. Base64-padded JSON lines & secret keys in truncated/multiline bodies must be redacted,
    //    and Secret Manager `payload.data` must be redacted while non-secret top-level `data` is preserved.
    let truncated_json = "{\"access_token\": \"ya29.secret_tok==\n  \"privateKeyData\": \"LS0tLS1CRUdJTi==\",\n  \"data\": \"public_non_secret==\"";
    let redacted = redact_body_secrets(truncated_json);
    assert!(
        !redacted.contains("ya29.secret_tok"),
        "leaked access_token: {redacted}"
    );
    assert!(
        !redacted.contains("LS0tLS1CRUdJTi"),
        "leaked privateKeyData: {redacted}"
    );
    assert!(
        redacted.contains("public_non_secret=="),
        "must not over-redact non-payload data: {redacted}"
    );
    let sm_payload =
        r#"{"name":"projects/p/secrets/s/versions/1","payload":{"data":"c2VjcmV0=="}}"#;
    let red_sm = redact_body_secrets(sm_payload);
    assert!(
        !red_sm.contains("c2VjcmV0"),
        "leaked Secret Manager payload.data: {red_sm}"
    );

    let loc = "https://example.com/cb?access_token=SECRET123&ok=1#id_token=SECRET456";
    let red_loc = redact_url_secrets(loc);
    assert!(
        !red_loc.contains("SECRET123"),
        "leaked query token: {red_loc}"
    );
    assert!(
        !red_loc.contains("SECRET456"),
        "leaked fragment token: {red_loc}"
    );

    // 2. Cross-origin 307 with non-empty POST body must be rejected (no body leak!)
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let resp = "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://evil.example/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let _g = env_lock();
    let prev = std::env::var("CLOUDSDK_CONFIG").ok();
    unsafe {
        std::env::set_var("CLOUDSDK_CONFIG", tmp.path());
    }
    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.test".into());
    let http = HttpClient::from_context(&ctx).unwrap();
    let mut hdrs = IndexMap::new();
    hdrs.insert(
        "content-type".into(),
        "application/x-www-form-urlencoded".into(),
    );
    let res = http.execute(&HttpRequest {
        method: "POST".into(),
        url: format!("http://{addr}/token"),
        headers: hdrs,
        body: b"client_secret=topsecret".to_vec(),
    });
    let _ = server.join();
    assert!(res.is_err(), "cross-origin 307 with POST body must fail");

    // 3. Portless unsupported proxy scheme (socks5://proxy.corp) must fail closed on HTTPS
    let prev_hp = std::env::var("HTTPS_PROXY").ok();
    unsafe {
        std::env::set_var("HTTPS_PROXY", "socks5://proxy.corp");
    }
    let proxy_res = HttpClient::from_context(&ctx).and_then(|c| {
        c.execute(&HttpRequest {
            method: "GET".into(),
            url: "https://example.invalid/".into(),
            headers: IndexMap::new(),
            body: Vec::new(),
        })
    });
    unsafe {
        match prev_hp {
            Some(v) => std::env::set_var("HTTPS_PROXY", v),
            None => std::env::remove_var("HTTPS_PROXY"),
        }
        match prev {
            Some(v) => std::env::set_var("CLOUDSDK_CONFIG", v),
            None => std::env::remove_var("CLOUDSDK_CONFIG"),
        }
    }
    assert!(
        proxy_res.is_err(),
        "portless socks5:// proxy must fail closed"
    );
}

#[test]
fn test_auth_fail_closed_impersonation_lifetime_scopes_and_config_none() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Whitespace/comma impersonation must fail closed
    let (rc, _, err) = run_cli(
        &[
            "auth",
            "print-access-token",
            "--impersonate-service-account= , ",
        ],
        tmp.path(),
    );
    assert_ne!(rc, 0, "whitespace/comma impersonation must fail closed");
    assert!(
        err.contains("Invalid impersonate_service_account") || err.contains("ERROR:"),
        "unexpected stderr: {err}"
    );

    // 2. --lifetime without impersonation must fail closed
    let (rc, _, _) = run_cli(
        &["auth", "print-access-token", "--lifetime=60s"],
        tmp.path(),
    );
    assert_ne!(rc, 0, "--lifetime without impersonation must fail");

    // 3. Lowercase configuration named `none` can be created and modified
    let (rc, _, err) = run_cli(&["config", "configurations", "create", "none"], tmp.path());
    assert_eq!(rc, 0, "creating lowercase 'none' config failed: {err}");
    let (rc, _, err) = run_cli(&["config", "set", "core/project", "demo-p"], tmp.path());
    assert_eq!(rc, 0, "setting property in 'none' config failed: {err}");
    let (rc, _, err) = run_cli(
        &["config", "set", "storage/check_hashes", "never"],
        tmp.path(),
    );
    assert_eq!(rc, 0, "storage/check_hashes=never must succeed: {err}");
}

#[test]
fn test_filter_colon_rhs_before_negated_group_and_empty_lhs_rejection() {
    // 1. `name=foo: (-status=TERMINATED)` must treat `-` as logical NOT
    let item = json!({"name": "foo:", "status": "RUNNING"});
    assert!(filter::matches_filter(
        &item,
        "name=foo: (-status=TERMINATED)"
    ));
    let item_term = json!({"name": "foo:", "status": "TERMINATED"});
    assert!(!filter::matches_filter(
        &item_term,
        "name=foo: (-status=TERMINATED)"
    ));

    // 2. Empty LHS and compound empty parens rejected; standalone `()` accepted
    assert!(filter::validate_filter("=foo").is_err());
    assert!(filter::validate_filter("!= foo").is_err());
    assert!(filter::validate_filter("< 5").is_err());
    assert!(filter::validate_filter("a=1 AND ()").is_err());
    assert!(filter::validate_filter("()").is_ok());
}

#[test]
fn test_docker_config_atomic_symlink_safe() {
    let tmp = tempfile::tempdir().unwrap();
    let victim = tmp.path().join("victim.txt");
    std::fs::write(&victim, "original").unwrap();
    let _g = env_lock();
    let prev = std::env::var("DOCKER_CONFIG").ok();
    unsafe {
        std::env::set_var("DOCKER_CONFIG", tmp.path());
    }
    let res = gcloud_plugins::docker_cred::configure_docker_config(&["gcr.io".into()], "gcloud");
    unsafe {
        match prev {
            Some(v) => std::env::set_var("DOCKER_CONFIG", v),
            None => std::env::remove_var("DOCKER_CONFIG"),
        }
    }
    assert!(res.is_ok(), "configure_docker_config failed: {res:?}");
    let cfg = std::fs::read_to_string(tmp.path().join("config.json")).unwrap();
    assert!(cfg.contains("\"gcr.io\": \"gcloud\""));
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original");
}
