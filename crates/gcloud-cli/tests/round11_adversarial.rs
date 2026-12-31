use std::process::Command;

fn gcloud_bin() -> String {
    env!("CARGO_BIN_EXE_gcloud-rs").to_string()
}

#[test]
fn round11_format_filter_and_local_regressions() {
    // 1. Strict total order in sort (no driftsort panic on >2^53 ints mixed with floats and -0/0/0.0)
    let items: Vec<serde_json::Value> = vec![
        serde_json::json!({"k": "9007199254740993"}),
        serde_json::json!({"k": "9007199254740992.0"}),
        serde_json::json!({"k": "9007199254740992"}),
        serde_json::json!({"k": "-0"}),
        serde_json::json!({"k": "0.0"}),
        serde_json::json!({"k": "0"}),
        serde_json::json!({"k": "9007199254740991"}),
        serde_json::json!({"k": "-1.5"}),
        serde_json::json!({"k": "-2"}),
        serde_json::json!({"k": "-1"}),
    ];
    let opts = gcloud_format::DisplayOptions {
        format: Some("table[no-heading](k)".into()),
        sort_by: vec!["k".into()],
        ..Default::default()
    };
    let sorted = gcloud_format::format_list(items.clone(), &opts);
    let lines: Vec<&str> = sorted.lines().map(|l| l.trim()).collect();
    assert_eq!(lines[0], "-2");
    assert_eq!(lines[1], "-1.5");
    assert_eq!(lines[2], "-1");
    assert_eq!(lines[6], "9007199254740991");
    assert!(
        matches!(lines[7], "9007199254740992" | "9007199254740992.0")
            && matches!(lines[8], "9007199254740992" | "9007199254740992.0")
    );
    assert_eq!(lines[9], "9007199254740993");

    // Non-table formats use Python str() lexicographic sort order
    let lex_opts = gcloud_format::DisplayOptions {
        format: Some("value(k)".into()),
        sort_by: vec!["k".into()],
        ..Default::default()
    };
    let lex_sorted = gcloud_format::format_list(items, &lex_opts);
    let lex_lines: Vec<&str> = lex_sorted.lines().collect();
    assert_eq!(lex_lines[0], "-0");
    assert_eq!(lex_lines[1], "-1");

    // 2. insert_projected_path: nums[] no double-wrap, items[0].name and items[].name
    let rec = serde_json::json!({
        "nums": [1, 2],
        "items": [{"name": "a", "id": 1}, {"name": "b", "id": 2}]
    });
    let j1 = gcloud_format::format_single(
        &rec,
        &gcloud_format::DisplayOptions {
            format: Some("json(nums[])".into()),
            ..Default::default()
        },
    );
    let v1: serde_json::Value = serde_json::from_str(&j1).unwrap();
    assert_eq!(v1, serde_json::json!({"nums": [1, 2]}));

    let j2 = gcloud_format::format_single(
        &rec,
        &gcloud_format::DisplayOptions {
            format: Some("json(items[0].name)".into()),
            ..Default::default()
        },
    );
    let v2: serde_json::Value = serde_json::from_str(&j2).unwrap();
    assert_eq!(v2, serde_json::json!({"items": [{"name": "a"}]}));

    let j3 = gcloud_format::format_single(
        &rec,
        &gcloud_format::DisplayOptions {
            format: Some("json(items[].name)".into()),
            ..Default::default()
        },
    );
    let v3: serde_json::Value = serde_json::from_str(&j3).unwrap();
    assert_eq!(
        v3,
        serde_json::json!({"items": [{"name": "a"}, {"name": "b"}]})
    );

    // 3. --flatten consecutive [][]
    let m_items = vec![serde_json::json!({"name": "a", "matrix": [[1, 2], [3]]})];
    let flat_out = gcloud_format::format_list(
        m_items,
        &gcloud_format::DisplayOptions {
            format: Some("value(matrix)".into()),
            flatten: vec!["matrix[][]".into()],
            ..Default::default()
        },
    );
    assert_eq!(flat_out, "1\n2\n3\n");

    // 4. YAML date-only string quoting
    let y = gcloud_format::format_single(
        &serde_json::json!({"d": "2025-01-15"}),
        &gcloud_format::DisplayOptions {
            format: Some("yaml".into()),
            ..Default::default()
        },
    );
    assert_eq!(y.trim(), "d: '2025-01-15'");

    // 5. Transforms: basename on array, date(tz=UTC) + %Ez, sort numeric, duration P0 / PT24H, float, slice, yesno, headers
    let tf_rec = serde_json::json!({
        "urls": ["https://a/vm-1", "https://a/vm-2"],
        "ts": "2025-01-15T10:00:00-05:00",
        "nums": [10, 2, 100],
        "d0": "0s",
        "d24": "86400s",
        "d25": "90000s",
        "s": "alpha",
        "x": 10,
        "empty_obj": {},
        "str_false": "false",
        "platform": {"a.b": "ok"}
    });
    let check_val = |expr: &str, expected: &str| {
        let out = gcloud_format::format_single(
            &tf_rec,
            &gcloud_format::DisplayOptions {
                format: Some(format!("value({expr})")),
                ..Default::default()
            },
        );
        assert_eq!(out.trim_end_matches('\n'), expected, "expr={expr}");
    };
    check_val("urls.basename()", "vm-1;vm-2");
    check_val("ts.date(tz=UTC)", "2025-01-15T15:00:00");
    check_val(
        "ts.date('%Y-%m-%dT%H:%M:%S%Ez', tz=UTC)",
        "2025-01-15T15:00:00Z",
    );
    check_val("nums.sort()", "2;10;100");
    check_val("d0.duration()", "P0");
    check_val("d24.duration()", "PT24H");
    check_val("d25.duration()", "PT25H");
    check_val("s.float()", "");
    check_val("x.float(precision=2)", "10.0");
    check_val("s.slice(abc:def)", "");
    check_val("empty_obj.yesno(yes=Y, no=N)", "N");
    check_val("str_false.yesno(yes=Y, no=N)", "Y");

    let hdr_tbl = gcloud_format::format_list(
        vec![tf_rec.clone()],
        &gcloud_format::DisplayOptions {
            format: Some("table(platform.'a.b', firstof(missing, s))".into()),
            ..Default::default()
        },
    );
    let header_line = hdr_tbl.lines().next().unwrap_or("");
    assert!(
        header_line.contains("A.B") && !header_line.contains("B'") && header_line.contains("S"),
        "Unexpected headers: {header_line}"
    );

    // 6. Filter != / !~ on arrays & empty array, dangling op + bare op, firstof(), unary -10
    assert!(gcloud_format::filter::matches_filter(
        &serde_json::json!({"arr": ["a", "b"]}),
        "arr!=a"
    ));
    assert!(gcloud_format::filter::matches_filter(
        &serde_json::json!({"arr": ["a", "b"]}),
        "arr!~^a$"
    ));
    assert!(!gcloud_format::filter::matches_filter(
        &serde_json::json!({"arr": []}),
        "arr!~^a$"
    ));
    assert!(!gcloud_format::filter::matches_filter(
        &serde_json::json!({"id": "alpha"}),
        "id< = alpha"
    ));
    assert!(gcloud_format::filter::matches_filter(
        &serde_json::json!({"id": "core", "name": "Core"}),
        "firstof(id, name)=core"
    ));
    assert!(!gcloud_format::filter::matches_filter(
        &serde_json::json!({"a": -10}),
        "-10"
    ));
    assert!(gcloud_format::filter::matches_filter(
        &serde_json::json!({"a": 20}),
        "-10"
    ));
}

#[test]
fn round11_cli_auth_http_and_compiler_regressions() {
    // 1. redact_url_secrets handles unparseable scheme-relative URL
    let redacted =
        gcloud_http::redact_url_secrets("//user:supersecret@[bad-host/cb?access_token=TOK");
    assert!(
        !redacted.contains("supersecret"),
        "leaked userinfo: {redacted}"
    );
    assert!(!redacted.contains("TOK"), "leaked token: {redacted}");

    let tmp = tempfile::tempdir().unwrap();

    // 2. Standard gcloud auth print-access-token NEVER falls back to GOOGLE_APPLICATION_CREDENTIALS
    let sa_path = tmp.path().join("sa.json");
    std::fs::write(
        &sa_path,
        r#"{"type":"service_account","client_email":"x@y.iam.gserviceaccount.com"}"#,
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "print-access-token"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("GOOGLE_APPLICATION_CREDENTIALS", &sa_path)
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("active account"),
        "Expected active account error, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 3. Invalid core/universe_domain fails closed even on gsutil direct execute paths
    let gsutil_link = tmp.path().join("gsutil");
    std::os::unix::fs::symlink(gcloud_bin(), &gsutil_link).unwrap();
    let out = Command::new(&gsutil_link)
        .args(["ls", "gs://my-bucket"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_CORE_UNIVERSE_DOMAIN", "https://sovereign.example")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.secret")
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("universe_domain"),
        "Expected universe_domain error, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 4. Empty CLOUDSDK_API_ENDPOINT_OVERRIDES_= ignored in config list
    let out = Command::new(gcloud_bin())
        .args(["config", "list"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_", "https://example.com")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("example.com"));

    // 5. Explicit =value rejected on boolean flags (exit 2)
    for argv in [
        vec!["config", "list", "--all=true"],
        vec!["config", "list", "--no-all=true"],
        vec!["config", "list", "--quiet=true"],
        vec!["components", "list", "extra-pos"],
        vec!["projects", "list", "extra-pos"],
        vec![
            "workflows",
            "describe",
            "--workflow=wf1",
            "--location=us-central1",
            "--project=p",
        ],
        vec![
            "workflows",
            "list",
            "--location=us-central1",
            "--project=p",
            "--pageToken=abc",
        ],
        vec![
            "dataplex",
            "entries",
            "search",
            "foo",
            "--filter=bar",
            "--project=p",
        ],
        vec![
            "healthcare",
            "fhir-stores",
            "create",
            "s1",
            "--dataset=d1",
            "--location=us-central1",
            "--project=p",
        ],
        vec![
            "healthcare",
            "fhir-stores",
            "create",
            "s1",
            "--dataset=d1",
            "--location=us-central1",
            "--project=p",
            "--version=r4",
            "--enable-history-modifications",
        ],
        vec!["ml", "video", "detect-labels"],
        vec!["ml", "vision", "detect-labels"],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&argv)
            .env("CLOUDSDK_CONFIG", tmp.path())
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "Expected exit 2 for {:?}, got {:?}: {}",
            argv,
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 6. gcloud --version projects list and gcloud -v projects list exit 0
    for argv in [
        vec!["--version", "projects", "list"],
        vec!["-v", "projects", "list"],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&argv)
            .env("CLOUDSDK_CONFIG", tmp.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "Expected exit 0 for {:?}", argv);
        assert!(String::from_utf8_lossy(&out.stdout).contains("Google Cloud SDK"));
    }

    // 7. AIP-136 custom-method (:) injection & path smuggling blocked locally
    for argv in [
        vec![
            "pubsub",
            "topics",
            "describe",
            "my-topic:getIamPolicy",
            "--project=p",
        ],
        vec![
            "billing",
            "accounts",
            "describe",
            "012345-6789AB-CDEF01:getIamPolicy",
        ],
        vec!["compute", "instances", "list", "--project=p/extra"],
        vec!["pubsub", "topics", "list", "--project=p/extra"],
        vec!["storage", "buckets", "describe", "gs://my-bucket/some/obj"],
        vec![
            "storage",
            "buckets",
            "create",
            "gs://my-bucket/some/obj",
            "--project=p",
        ],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&argv)
            .env("CLOUDSDK_CONFIG", tmp.path())
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
            .output()
            .unwrap();
        assert_ne!(
            out.status.code(),
            Some(0),
            "Expected local validation failure for {:?}, got {:?}: {}",
            argv,
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("not allowed")
                || stderr.contains("Expected cloud bucket URL")
                || stderr.contains("not a valid project ID"),
            "Expected local validation error for {:?}, got: {stderr}",
            argv
        );
    }

    // 8. GCS object names with `#`, `?`, `\`, and interior `..` are allowed in validate_api_path
    assert!(
        gcloud_commands::validate_api_path(
            "gcloud.storage.cat",
            "storage/v1/b/my-bucket/o/notes%23draft"
        )
        .is_ok()
    );
    assert!(
        gcloud_commands::validate_api_path(
            "gcloud.storage.objects.describe",
            "storage/v1/b/my-bucket/o/report%3Fv%3D1"
        )
        .is_ok()
    );
    assert!(
        gcloud_commands::validate_api_path(
            "gcloud.storage.rm",
            "storage/v1/b/my-bucket/o/a%2F..%2Fb"
        )
        .is_ok()
    );
    // Exact `.` or `..` object name still rejected
    assert!(
        gcloud_commands::validate_api_path("gcloud.storage.cat", "storage/v1/b/my-bucket/o/..")
            .is_err()
    );
    assert!(
        gcloud_commands::validate_api_path("gcloud.storage.cat", "storage/v1/b/my-bucket/o/%2e%2e")
            .is_err()
    );

    // 9. info basic.architecture.id & datastore env-init 5 vars & auth ADC --lifetime validation
    let out = Command::new(gcloud_bin())
        .args(["info", "--format=value(basic.architecture.id)"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        std::env::consts::ARCH
    );

    let ds_dir = tmp.path().join("emulators/datastore");
    std::fs::create_dir_all(&ds_dir).unwrap();
    std::fs::write(
        ds_dir.join("env.yaml"),
        "DATASTORE_DATASET: local-project\nDATASTORE_EMULATOR_HOST: localhost:8081\nDATASTORE_EMULATOR_HOST_PATH: localhost:8081/datastore\nDATASTORE_HOST: http://localhost:8081\nDATASTORE_PROJECT_ID: local-project\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args([
            "beta",
            "emulators",
            "datastore",
            "env-init",
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let ds_json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for key in [
        "DATASTORE_DATASET",
        "DATASTORE_EMULATOR_HOST",
        "DATASTORE_EMULATOR_HOST_PATH",
        "DATASTORE_HOST",
        "DATASTORE_PROJECT_ID",
    ] {
        assert!(ds_json.get(key).is_some(), "missing {key} in {ds_json}");
    }

    // 10. gsutil global flags (-v works, --bogus fails) and mb/du empty target rejection
    let out = Command::new(&gsutil_link)
        .args(["--bogus"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let out = Command::new(&gsutil_link)
        .args(["mb"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let out = Command::new(&gsutil_link)
        .args(["du"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
}
