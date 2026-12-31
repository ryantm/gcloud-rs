use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_format::{DisplayOptions, filter, format_list, format_single};
use gcloud_http::{HttpClient, HttpRequest, redact_body_secrets};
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
fn test_core_config_ephemeral_flag_dangling_symlink_and_batch_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path();

    // Create default + staging configurations
    let (rc, _, err) = run_cli(&["config", "set", "core/project", "init-proj"], cfg_dir);
    assert_eq!(rc, 0, "init default failed: {err}");
    let (rc, _, err) = run_cli(&["config", "configurations", "create", "staging"], cfg_dir);
    assert_eq!(rc, 0, "create staging failed: {err}");
    let (rc, _, err) = run_cli(
        &["config", "configurations", "activate", "default"],
        cfg_dir,
    );
    assert_eq!(rc, 0, "activate default failed: {err}");

    // `config set --configuration=staging` must NOT overwrite active_config file
    let (rc, _, err) = run_cli(
        &[
            "config",
            "set",
            "core/project",
            "staging-proj",
            "--configuration=staging",
        ],
        cfg_dir,
    );
    assert_eq!(rc, 0, "set staging failed: {err}");
    let active = std::fs::read_to_string(cfg_dir.join("active_config")).unwrap();
    assert_eq!(active.trim(), "default");

    // Atomic create_configuration refuses dangling symlink
    #[cfg(unix)]
    {
        let link_path = cfg_dir.join("configurations").join("config_evil");
        let victim = tmp.path().join("victim.txt");
        std::os::unix::fs::symlink(&victim, &link_path).unwrap();
        let (rc, _, err) = run_cli(&["config", "configurations", "create", "evil"], cfg_dir);
        assert_ne!(rc, 0, "dangling symlink must be rejected");
        assert!(
            !victim.exists(),
            "dangling symlink target must not be created: {err}"
        );
    }

    // `config configurations delete foo default` must validate all targets before deleting any
    let (rc, _, err) = run_cli(
        &["config", "configurations", "delete", "staging", "default"],
        cfg_dir,
    );
    assert_ne!(rc, 0, "deleting active config must fail: {err}");
    assert!(
        cfg_dir
            .join("configurations")
            .join("config_staging")
            .exists(),
        "staging must still exist when batch delete fails validation"
    );

    // Duplicate targets in delete are deduplicated
    let (rc, _, err) = run_cli(
        &[
            "config",
            "configurations",
            "delete",
            "staging",
            "staging",
            "-q",
        ],
        cfg_dir,
    );
    assert_eq!(rc, 0, "duplicate delete targets should succeed: {err}");
}

#[test]
fn test_auth_identity_token_fail_closed_and_http_smuggling_unicode_redaction() {
    let _g = env_lock();
    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "ya29.ACCESS_ONLY_TOKEN\n").unwrap();

    // `auth print-identity-token` must fail closed when CLOUDSDK_AUTH_ACCESS_TOKEN is set
    let out = std::process::Command::new(gcloud_bin())
        .args(["auth", "print-identity-token"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.ACCESS_ONLY_TOKEN")
        .output()
        .unwrap();
    assert_ne!(
        out.status.code().unwrap_or(0),
        0,
        "identity token must fail closed with CLOUDSDK_AUTH_ACCESS_TOKEN"
    );

    // Unicode-escaped JSON keys in redact_body_secrets must be redacted
    let escaped = r#"prefix {"\u0061ccess_token":"ya29.UNICODE_SECRET","ok":"1"}"#;
    let red = redact_body_secrets(escaped);
    assert!(
        !red.contains("ya29.UNICODE_SECRET"),
        "unicode-escaped key bypassed redaction: {red}"
    );

    // HTTP/1.1 serializer rejects signed Content-Length `+5`
    let prev = std::env::var("CLOUDSDK_CONFIG").ok();
    unsafe {
        std::env::set_var("CLOUDSDK_CONFIG", tmp.path());
    }
    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.test".into());
    let http = HttpClient::from_context(&ctx).unwrap();

    let mut signed_cl = IndexMap::new();
    signed_cl.insert("Content-Length".into(), "+5".into());
    assert!(
        http.execute(&HttpRequest {
            method: "POST".into(),
            url: "http://127.0.0.1:1/test".into(),
            headers: signed_cl,
            body: b"hello".to_vec(),
        })
        .is_err(),
        "signed Content-Length `+5` must be rejected"
    );

    // HTTP/1.1 serializer auto-emits Content-Length on non-empty DELETE body
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let n = s.read(&mut buf).unwrap_or(0);
            let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            return req_str;
        }
        String::new()
    });
    let resp = http
        .execute(&HttpRequest {
            method: "DELETE".into(),
            url: format!("http://{addr}/item"),
            headers: IndexMap::new(),
            body: b"abcde".to_vec(),
        })
        .unwrap();
    assert_eq!(resp.status, 200);
    let captured = server.join().unwrap();
    assert!(
        captured.to_ascii_lowercase().contains("content-length: 5"),
        "DELETE with body must emit Content-Length: {captured}"
    );

    unsafe {
        if let Some(p) = prev {
            std::env::set_var("CLOUDSDK_CONFIG", p);
        } else {
            std::env::remove_var("CLOUDSDK_CONFIG");
        }
    }
}

#[test]
fn test_commands_path_injection_iam_policy_and_plugins_round9() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path();

    // Encoded dot-segment traversal blocked in services disable / iam sa keys delete / secrets versions access
    for args in [
        vec!["services", "disable", "a%2F..%2F..%2Fvictim", "--project=p"],
        vec![
            "iam",
            "service-accounts",
            "keys",
            "delete",
            "projects/p/serviceAccounts/other@p.iam.gserviceaccount.com/keys/k1",
            "--iam-account=sa@p.iam.gserviceaccount.com",
            "--project=p",
        ],
        vec![
            "secrets",
            "versions",
            "access",
            "projects/other/secrets/s2/versions/latest",
            "--secret=s1",
            "--project=p",
        ],
        vec![
            "scheduler",
            "jobs",
            "pause",
            "foo/bar",
            "--location=us-central1",
            "--project=p",
        ],
        vec![
            "projects",
            "remove-iam-policy-binding",
            "p",
            "--member=user:a@b.com",
            "--role=roles/viewer",
            "--all",
            "--condition=expression=true,title=t",
        ],
    ] {
        let (rc, _, _) = run_cli(&args, cfg);
        assert_ne!(rc, 0, "expected failure for {args:?}");
    }

    // bq rm rejects -r on table (-t) and rejects unsupported -j flag
    let out_bq1 = std::process::Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", cfg)
        .args(["--multicall", "bq", "rm", "-t", "-r", "p:ds.tbl"])
        .output()
        .unwrap();
    assert_ne!(out_bq1.status.code().unwrap_or(0), 0);

    let out_bq2 = std::process::Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", cfg)
        .args(["--multicall", "bq", "rm", "-j", "job_123"])
        .output()
        .unwrap();
    assert_ne!(out_bq2.status.code().unwrap_or(0), 0);

    // git-credential-gcloud returns username=git-account for googlesource.com
    let mut child = std::process::Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.TEST_GIT_TOKEN")
        .args(["--multicall", "git-credential-gcloud", "get"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=chromium.googlesource.com\n\n")
        .unwrap();
    let out_git = child.wait_with_output().unwrap();
    assert_eq!(out_git.status.code(), Some(0));
    let git_stdout = String::from_utf8_lossy(&out_git.stdout);
    assert!(
        git_stdout.contains("username=git-account\n"),
        "expected username=git-account for googlesource.com, got: {git_stdout}"
    );
}

#[test]
fn test_format_filter_depth_caps_semantics_and_yaml_round9() {
    // 1. Deeply nested multi(...) and firstof(...) hit depth cap cleanly (no stack overflow)
    let mut deep_multi = "x:format='value(a)'".to_string();
    for _ in 0..80 {
        deep_multi = format!("x:format=\"multi({deep_multi})\"");
    }
    let deep_multi_fmt = format!("multi({deep_multi})");
    assert!(gcloud_format::validate_format(&deep_multi_fmt).is_err());

    let make_opts = |fmt: &str| DisplayOptions {
        format: Some(fmt.into()),
        default_format: "yaml".into(),
        ..Default::default()
    };

    let mut deep_firstof = "a".to_string();
    for _ in 0..80 {
        deep_firstof = format!("firstof({deep_firstof},b)");
    }
    let _ = format_single(
        &json!({"b": "ok"}),
        &make_opts(&format!("value({deep_firstof})")),
    );

    // 2. multi(...) invalid sub-format rejected; missing key produces empty output
    assert!(gcloud_format::validate_format("multi(a:format='bogus')").is_err());
    assert_eq!(
        format_single(
            &json!({"a": 1}),
            &make_opts("multi(missing:format='table(x)')")
        ),
        ""
    );

    // 3. Filter spaced RHS values with !, ::, ^!, ==; reject unquoted AND/OR/NOT & operatorless transforms
    let items = vec![
        json!({"name": "hello!world", "ip": "::1", "gdu_only": false, "tags": [], "desc": "line1\nfoo\nline3"}),
        json!({"name": "other", "ip": "127.0.0.1", "gdu_only": true, "tags": ["a"], "desc": "bar"}),
    ];
    let count_matching = |expr: &str| -> usize {
        items
            .iter()
            .filter(|it| filter::matches_filter(it, expr))
            .count()
    };
    assert!(filter::validate_filter("name = hello!world").is_ok());
    assert_eq!(count_matching("name = hello!world"), 1);
    assert!(filter::validate_filter("ip = ::1").is_ok());
    assert_eq!(count_matching("ip = ::1"), 1);
    assert_eq!(count_matching("gdu_only > 0"), 1);
    assert_eq!(count_matching("tags = null"), 0);
    assert_eq!(count_matching("desc:*foo*"), 1);
    assert!(filter::validate_filter("name=AND").is_err());
    assert!(filter::validate_filter("name.basename()").is_err());

    // 4. flattened projection escapes control characters
    let flat = format_single(&json!({"a": "hello\nworld"}), &make_opts("flattened(a)"));
    assert!(
        flat.contains("hello\\nworld"),
        "flattened not escaped: {flat}"
    );

    // 5. config[export] prints (unset) for nulls and _I0 for array elements
    let cfg_exp = format_single(
        &json!({"core": {"verbosity": null}, "items": ["x", "y"]}),
        &make_opts("config[export]"),
    );
    assert!(
        cfg_exp.contains("verbosity (unset)"),
        "missing unset: {cfg_exp}"
    );
    assert!(
        cfg_exp.contains("export items_I0=x"),
        "missing _I0: {cfg_exp}"
    );

    // 6. YAML nested sequence block scalar (`- - |-`) preserves sibling key indentation
    let yaml_out = format_single(
        &json!({"a": [["hello\nworld"]], "z": 1}),
        &make_opts("yaml"),
    );
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&yaml_out).unwrap();
    assert_eq!(parsed["z"].as_i64(), Some(1));

    // 7. json(labels."a.b") keeps dotted key intact and json(nonexistent) returns null
    let j_dotted = format_single(
        &json!({"labels": {"a.b": "val"}}),
        &make_opts(r#"json(labels."a.b")"#),
    );
    let j_parsed: serde_json::Value = serde_json::from_str(&j_dotted).unwrap();
    assert_eq!(j_parsed["labels"]["a.b"], "val");
    let j_missing = format_single(&json!({"a": 1}), &make_opts("json(nonexistent)"));
    assert_eq!(j_missing.trim(), "null");
    let _ = format_list(items, &make_opts("json(name)"));
}

#[test]
fn test_cli_and_compiler_round9_invariants() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path();

    // 1. preview topic rejected with exit 2
    let (rc, _, err) = run_cli(&["preview", "topic", "formats"], cfg);
    assert_eq!(rc, 2, "preview topic must exit 2: {err}");

    // 2. gcloud help --bogus and gcloud compute --bogus exit 2 with unrecognized arguments
    let (rc, _, err) = run_cli(&["help", "--bogus"], cfg);
    assert_eq!(rc, 2);
    assert!(err.contains("unrecognized arguments: --bogus"), "{err}");

    let (rc, _, err) = run_cli(&["compute", "--bogus"], cfg);
    assert_eq!(rc, 2);
    assert!(err.contains("unrecognized arguments: --bogus"), "{err}");

    // 3. gcloud --version -x exits 0 (matching upstream Python)
    let (rc, out, _) = run_cli(&["--version", "-x"], cfg);
    assert_eq!(rc, 0);
    assert!(out.contains("Google Cloud SDK"));

    // 4. Nonexistent SDK 594.0.0 subcommands exit 2
    for bad_cmd in [
        vec!["beta", "emulators", "pubsub", "env-unset"],
        vec!["ai", "datasets", "list"],
        vec!["emulators", "spanner", "env-unset"],
    ] {
        let (rc, _, _) = run_cli(&bad_cmd, cfg);
        assert_eq!(rc, 2, "{bad_cmd:?} must exit 2");
    }

    // 5. Compiled registry has implicit *_messages.py bool types, autogen KV dict, track-specific collection/method
    let reg = gcloud_registry::ShardedRegistryView::open(include_bytes!(
        "../../../registry/compiled/gcloud-registry.sharded.bin"
    ))
    .unwrap();

    let wip = reg
        .get_command("iam workload-identity-pools create")
        .unwrap()
        .declarative
        .unwrap();
    let disabled_param = wip
        .params
        .iter()
        .find(|p| p.arg_name == "disabled")
        .expect("missing disabled param");
    assert_eq!(
        disabled_param.param_type, "bool",
        "implicit bool field from *_messages.py must be inferred as bool"
    );

    let topo = reg
        .get_command("compute tpus topologies list")
        .unwrap()
        .declarative
        .unwrap();
    assert!(
        !topo.collection.is_empty(),
        "track-specific collection must be extracted"
    );
    assert!(topo.is_list, "LIST command must set is_list=true");

    let acm = reg
        .get_command("access-context-manager levels replace-all")
        .unwrap()
        .declarative
        .unwrap();
    assert_eq!(
        acm.method, "replaceAll",
        "track-specific method must be extracted"
    );
}
