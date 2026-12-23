use gcloud_format::{DisplayOptions, filter, format_list, format_single};
use gcloud_http::redact_url_secrets;
use serde_json::json;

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
fn test_core_http_redaction_universe_domain_and_config_hardening_round10() {
    // 1. Unparseable URL with userinfo & delimiter transitions in redact_url_secrets
    let r1 = redact_url_secrets("https://admin:SUPERSECRET@bad host/token");
    assert!(!r1.contains("SUPERSECRET"), "userinfo leaked: {r1}");
    let r2 = redact_url_secrets("https://example.com/cb#state=ok?access_token=TOK123");
    assert!(!r2.contains("TOK123"), "fragment ? secret leaked: {r2}");
    let r3 = redact_url_secrets("http://[bad/cb?foo=1#access_token=TOK456");
    assert!(!r3.contains("TOK456"), "unparseable # secret leaked: {r3}");

    // 2. Invalid `--configuration=BAD_UPPER` fails closed and never mutates active config
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path();
    let (rc, _, _) = run_cli(&["config", "set", "core/project", "orig-proj"], cfg);
    assert_eq!(rc, 0);
    let (rc, _, _) = run_cli(
        &[
            "--configuration=BAD_UPPER",
            "config",
            "set",
            "core/project",
            "bad",
        ],
        cfg,
    );
    assert_ne!(rc, 0, "invalid --configuration must fail closed");
    let (_, out, _) = run_cli(&["config", "get-value", "core/project"], cfg);
    assert_eq!(out.trim(), "orig-proj");

    // 3. Invalid core/universe_domain rejected on config set
    let (rc, _, _) = run_cli(
        &[
            "config",
            "set",
            "core/universe_domain",
            "https://bad.example.com",
        ],
        cfg,
    );
    assert_ne!(rc, 0, "malformed universe_domain must fail closed");

    // 4. Unsetting property succeeds and removes property value (retaining INI section like Python configparser)
    let (rc, _, _) = run_cli(&["config", "set", "compute/zone", "us-central1-a"], cfg);
    assert_eq!(rc, 0);
    let (rc, _, _) = run_cli(&["config", "unset", "compute/zone"], cfg);
    assert_eq!(rc, 0);
    let (rc, z_out, _) = run_cli(&["config", "get-value", "compute/zone"], cfg);
    assert_eq!(rc, 0);
    assert!(z_out.trim().is_empty(), "zone must be unset: {z_out}");

    // 5. Nonexistent `--configuration=ghost` must not synthesize phantom config
    let fresh = tempfile::tempdir().unwrap();
    let (rc, _, _) = run_cli(
        &[
            "--configuration=ghost",
            "config",
            "configurations",
            "describe",
            "ghost",
        ],
        fresh.path(),
    );
    assert_ne!(rc, 0, "ghost configuration must not be synthesized");

    // 6. Implicit default cannot be deleted under --configuration=NONE when active_config is absent
    let def_only = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(def_only.path().join("configurations")).unwrap();
    std::fs::write(
        def_only
            .path()
            .join("configurations")
            .join("config_default"),
        "[core]\nproject = p\n",
    )
    .unwrap();
    let (rc, _, _) = run_cli(
        &[
            "--configuration=NONE",
            "config",
            "configurations",
            "delete",
            "default",
        ],
        def_only.path(),
    );
    assert_ne!(rc, 0, "implicitly active default must not be deleted");
}

#[test]
fn test_format_filter_stack_overflow_caps_and_semantics_round10() {
    let make_opts = |fmt: &str| DisplayOptions {
        format: Some(fmt.into()),
        default_format: "yaml".into(),
        ..Default::default()
    };

    // 1. Deeply chained `a.firstof(a.firstof(...))` hits depth cap cleanly without stack overflow
    let mut deep_chain = "a".to_string();
    for _ in 0..80 {
        deep_chain = format!("a.firstof({deep_chain},b)");
    }
    assert!(gcloud_format::validate_format(&format!("value({deep_chain})")).is_err());
    let _ = format_single(
        &json!({"a": {"b": "ok"}}),
        &make_opts(&format!("value({deep_chain})")),
    );

    // 2. Deeply dotted path with yesno in json(...) rejected cleanly without stack overflow
    let dots = vec!["a"; 100].join(".");
    let deep_json_fmt = format!("json({dots}.yesno(no=x))");
    assert!(gcloud_format::validate_format(&deep_json_fmt).is_err());

    // 3. Valid 2-char operators with operator-like RHS (`ip!=::1`, `msg!=!ok`)
    let items = [
        json!({"ip": "127.0.0.1", "msg": "ok", "ts": "2025-01-15T12:00:00+08:00", "name": "a"}),
        json!({"ip": "::1", "msg": "!ok", "ts": "2025-01-15T12:00:00Z", "name": "b"}),
    ];
    assert!(filter::validate_filter("ip!=::1").is_ok());
    assert!(filter::validate_filter("msg!=!ok").is_ok());
    assert!(filter::validate_filter("name=(a,OR,b)").is_ok());
    assert!(filter::validate_filter("- name=a").is_ok());
    assert_eq!(
        items
            .iter()
            .filter(|it| filter::matches_filter(it, "ip!=::1"))
            .count(),
        1
    );
    assert_eq!(
        items
            .iter()
            .filter(|it| filter::matches_filter(it, "- name=a"))
            .count(),
        1
    );
    // RFC3339 timezone instant comparison: 12:00+08:00 == 04:00Z < 05:00Z
    assert_eq!(
        items
            .iter()
            .filter(|it| filter::matches_filter(it, "ts < 2025-01-15T05:00:00Z"))
            .count(),
        1
    );

    // 4. multi(...) requires `:format=` and honors `[separator=...]`
    assert!(gcloud_format::validate_format("multi(name)").is_err());
    let multi_out = format_single(
        &json!({"a": {"x": 1}, "b": {"y": 2}}),
        &make_opts("multi[separator='---\n'](a:format='value(x)', b:format='value(y)')"),
    );
    assert_eq!(multi_out, "1\n---\n2\n");

    // 5. json(items[0], items[1]) produces array ["x", "y"]
    let arr_proj = format_single(
        &json!({"items": ["x", "y", "z"]}),
        &make_opts("json(items[0], items[1])"),
    );
    let parsed: serde_json::Value = serde_json::from_str(&arr_proj).unwrap();
    assert_eq!(parsed, json!({"items": ["x", "y"]}));

    // 6. --sort-by preserves 64-bit integer precision (> 2^53)
    let big_ids = vec![
        json!({"id": 9007199254740993i64}),
        json!({"id": 9007199254740992i64}),
    ];
    let sorted = format_list(
        big_ids,
        &DisplayOptions {
            format: Some("value(id)".into()),
            default_format: "yaml".into(),
            sort_by: vec!["id".into()],
            ..Default::default()
        },
    );
    assert_eq!(sorted, "9007199254740992\n9007199254740993\n");

    // 7. duration() formats ISO-8601 durations and rejects non-durations
    assert_eq!(
        format_single(&json!({"d": "3661s"}), &make_opts("value(d.duration())")),
        "PT1H1M1S\n"
    );
    assert_eq!(
        format_single(
            &json!({"d": "not-a-duration"}),
            &make_opts("value(d.duration())")
        ),
        "\n"
    );

    // 8. list[title=...] emits header
    let list_out = format_list(
        vec![json!("a@b.com")],
        &make_opts("list[title='Revoked credentials:']"),
    );
    assert_eq!(list_out, "Revoked credentials:\n - a@b.com\n");

    // 9. YAML single-quotes timestamps & underscore numbers in sequences
    let y_out = format_single(
        &json!({"dates": ["2025-01-15T10:00:00Z"], "nums": ["1_000"]}),
        &make_opts("yaml"),
    );
    assert!(y_out.contains("- '2025-01-15T10:00:00Z'"), "yaml: {y_out}");
    assert!(y_out.contains("- '1_000'"), "yaml: {y_out}");
}

#[test]
fn test_compiler_declarative_cli_and_security_round10() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path();

    // 1. Registry invariants: _PARTIALS_ no overwrite, async.collection sequence, multitype resources, request_id_field, positional params
    let reg = gcloud_registry::ShardedRegistryView::open(include_bytes!(
        "../../../registry/compiled/gcloud-registry.sharded.bin"
    ))
    .unwrap();

    let mem = reg
        .get_command("memorystore instances create")
        .unwrap()
        .declarative
        .unwrap();
    assert_eq!(mem.method, "create", "_PARTIALS_ must not be overwritten");
    assert!(
        mem.params.iter().any(|p| p.arg_name == "shard-count"),
        "memorystore instances create must keep --shard-count"
    );

    let vs_del = reg
        .get_command("vector-search collections delete")
        .unwrap()
        .declarative
        .unwrap();
    assert!(
        vs_del.async_collection.is_some(),
        "sequence async.collection must be compiled"
    );

    let vs_create = reg
        .get_command("vector-search collections create")
        .unwrap()
        .declarative
        .unwrap();
    assert_eq!(
        vs_create.request_id_field.as_deref(),
        Some("collectionId"),
        "request_id_field on params must be extracted"
    );

    let pam = reg
        .get_command("pam entitlements list")
        .unwrap()
        .declarative
        .unwrap();
    let pam_rref = pam.resource_ref.as_deref().unwrap();
    let pam_rs = reg
        .get_resource_spec(pam_rref)
        .expect("multitype resource spec must exist");
    assert!(
        pam_rs
            .attributes
            .iter()
            .any(|a| a.attribute_name == "location"),
        "multitype resource spec must expose location attribute"
    );

    let fb = reg
        .get_command("filestore backups describe")
        .unwrap()
        .declarative
        .unwrap();
    assert!(
        fb.params
            .iter()
            .any(|p| p.arg_name == "backup" && p.is_positional),
        "positional param must set is_positional=true"
    );

    // 2. Unknown long flag before command is rejected at the root parser (matching upstream gcloud)
    let (rc, _, err) = run_cli(&["--bogus", "projects", "list"], cfg);
    assert_eq!(rc, 2);
    assert!(
        err.contains("(gcloud)") && err.contains("--bogus"),
        "unexpected error: {err}"
    );

    // 3. Double-negated --no-no-activate rejected with exit 2
    let (rc, _, _) = run_cli(
        &[
            "config",
            "configurations",
            "create",
            "c1",
            "--no-no-activate",
        ],
        cfg,
    );
    assert_eq!(rc, 2);

    // 4. info --run-diagnostics --show-log mutex rejected
    let (rc, _, _) = run_cli(&["info", "--run-diagnostics", "--show-log"], cfg);
    assert_eq!(rc, 2);

    // 5. Native command path & custom-method injection blocked before HTTP
    for bad in [
        vec![
            "secrets",
            "describe",
            "my-secret/versions/latest:access",
            "--project=p",
        ],
        vec![
            "secrets",
            "describe",
            "my-secret:getIamPolicy",
            "--project=p",
        ],
        vec![
            "redis",
            "instances",
            "describe",
            "my-redis/authString",
            "--region=us-central1",
            "--project=p",
        ],
        vec![
            "composer",
            "environments",
            "describe",
            "my-env/userWorkloadsSecrets",
            "--location=us-central1",
            "--project=p",
        ],
        vec!["asset", "search-all-resources", "--scope=projects/p/extra"],
    ] {
        let (rc, _, _) = run_cli(&bad, cfg);
        assert_ne!(rc, 0, "expected path/method injection rejected for {bad:?}");
    }

    // 6. Empty IAM policy file rejected before HTTP
    let empty_pol = tmp.path().join("empty.yaml");
    std::fs::write(&empty_pol, "# comment only\n").unwrap();
    let (rc, _, err) = run_cli(
        &[
            "projects",
            "set-iam-policy",
            "p",
            empty_pol.to_str().unwrap(),
        ],
        cfg,
    );
    assert_ne!(rc, 0, "empty policy must fail client-side: {err}");

    // 7. gsutil rm rejects unknown flags like --dry-run, and cat/stat reject bare buckets
    for bad_gs in [
        vec!["--multicall", "gsutil", "rm", "--dry-run", "gs://b/obj"],
        vec!["--multicall", "gsutil", "cat"],
        vec!["--multicall", "gsutil", "cat", "gs://b/"],
        vec!["--multicall", "gsutil", "stat"],
        vec!["--multicall", "gsutil", "stat", "gs://b/"],
    ] {
        let (rc, _, _) = run_cli(&bad_gs, cfg);
        assert_ne!(rc, 0, "expected gsutil rejection for {bad_gs:?}");
    }

    // 8. bq query rejects invalid --max_rows and bq mk rejects unsupported --materialized_view
    let (rc, _, _) = run_cli(
        &[
            "--multicall",
            "bq",
            "--project_id=p",
            "query",
            "--max_rows=abc",
            "SELECT 1",
        ],
        cfg,
    );
    assert_ne!(rc, 0);
    let (rc, _, _) = run_cli(
        &[
            "--multicall",
            "bq",
            "--project_id=p",
            "mk",
            "--materialized_view=SELECT 1",
            "ds.mv",
        ],
        cfg,
    );
    assert_ne!(rc, 0);
}
