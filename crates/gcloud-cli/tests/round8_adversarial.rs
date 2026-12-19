use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_format::{DisplayOptions, filter, format_list, format_single};
use gcloud_http::{
    HttpClient, HttpRequest, encode_resource_path, redact_body_secrets, redact_url_secrets,
};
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
fn test_http_redaction_escaped_quotes_hash_router_and_framing_smuggling() {
    // 1. Escaped quote `\"` before sensitive key must not bypass inline JSON redaction
    let payload = r#"payload={"note":"10\" rack","access_token":"ya29.SECRET_123"}"#;
    let red = redact_body_secrets(payload);
    assert!(
        !red.contains("ya29.SECRET_123"),
        "escaped quote bypassed redaction: {red}"
    );

    // 2. Hash-router fragment `Location: https://example.com/#/cb?access_token=SECRET` and unparseable URL
    let red_hash =
        redact_url_secrets("https://example.com/#/callback?access_token=ya29.HASH_SEC&state=ok");
    assert!(
        !red_hash.contains("ya29.HASH_SEC"),
        "hash-router secret leaked: {red_hash}"
    );
    assert!(red_hash.contains("state=ok"), "non-secret lost: {red_hash}");

    let red_bad = redact_url_secrets("http://[bad/cb?access_token=ya29.BAD_SEC&state=ok");
    assert!(
        !red_bad.contains("ya29.BAD_SEC"),
        "unparseable URL secret leaked: {red_bad}"
    );

    // 3. encode_resource_path rejects empty, leading/trailing/double slash
    for bad in [
        "",
        "/",
        "//evil.com/x",
        "projects/p//locations/us",
        "projects/p/",
    ] {
        assert!(
            encode_resource_path(bad).is_err(),
            "encode_resource_path must reject: {bad}"
        );
    }
    assert_eq!(
        encode_resource_path("projects/p/locations/us-central1").unwrap(),
        "projects/p/locations/us-central1"
    );

    // 4. HTTP/1.1 serializer rejects Transfer-Encoding, mismatched Content-Length, and duplicate Content-Length
    let tmp = tempfile::tempdir().unwrap();
    let _g = env_lock();
    let prev = std::env::var("CLOUDSDK_CONFIG").ok();
    unsafe {
        std::env::set_var("CLOUDSDK_CONFIG", tmp.path());
    }
    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.test".into());
    let http = HttpClient::from_context(&ctx).unwrap();

    let mut te_hdrs = IndexMap::new();
    te_hdrs.insert("Transfer-Encoding".into(), "chunked".into());
    assert!(
        http.execute(&HttpRequest {
            method: "GET".into(),
            url: "http://127.0.0.1:1/test".into(),
            headers: te_hdrs,
            body: Vec::new(),
        })
        .is_err()
    );

    let mut bad_cl = IndexMap::new();
    bad_cl.insert("Content-Length".into(), "999".into());
    assert!(
        http.execute(&HttpRequest {
            method: "POST".into(),
            url: "http://127.0.0.1:1/test".into(),
            headers: bad_cl,
            body: Vec::new(),
        })
        .is_err()
    );

    // 5. HTTP 101 Switching Protocols must return immediately (not hang until read timeout)
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
            );
            let _ = s.flush();
            // Keep socket open briefly to prove client doesn't block waiting for EOF
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    });
    let resp101 = http
        .execute(&HttpRequest {
            method: "GET".into(),
            url: format!("http://{addr}/ws"),
            headers: IndexMap::new(),
            body: Vec::new(),
        })
        .unwrap();
    assert_eq!(resp101.status, 101);
    server.join().unwrap();

    unsafe {
        match prev {
            Some(v) => std::env::set_var("CLOUDSDK_CONFIG", v),
            None => std::env::remove_var("CLOUDSDK_CONFIG"),
        }
    }
}

#[test]
fn test_filter_stack_overflow_cap_operators_semantics_and_transforms() {
    // 1. Deeply nested parens must fail validation cleanly (never SIGABRT stack overflow)
    let deep = format!("{}name=default{}", "(".repeat(1000), ")".repeat(1000));
    assert!(
        filter::validate_filter(&deep).is_err(),
        "deeply nested filter must fail validation cleanly"
    );
    let _ = filter::matches_filter(&json!({"name": "default"}), &deep);

    // 2. Base64 `==` in RHS is valid; malformed 2-char operators fail validation
    assert!(filter::validate_filter("name=YWJj==").is_ok());
    assert!(filter::matches_filter(
        &json!({"name": "YWJj=="}),
        "name=YWJj=="
    ));
    for bad in [
        "name:=default",
        "name=!default",
        "name=<5",
        "name=>5",
        "name<>5",
        "name::default",
        "name~~default",
        "name<<5",
        "name>>5",
        "name:d*a*t",
    ] {
        assert!(
            filter::validate_filter(bad).is_err(),
            "filter must reject malformed expr: {bad}"
        );
    }

    // 3. IN-list `=`-prefixed values and logical keywords inside `(...)`
    assert!(filter::validate_filter("name=(=foo)").is_ok());
    assert!(filter::matches_filter(
        &json!({"name": "=foo"}),
        "name=(=foo)"
    ));
    assert!(filter::validate_filter("name=(default OR other)").is_ok());
    assert!(filter::matches_filter(
        &json!({"name": "default"}),
        "name=(default OR other)"
    ));

    // 4. Semantic fixes: global search ignores JSON keys, null/missing eq, bool/numeric/64-bit int, object membership, key transforms
    let item = json!({
        "name": "Default",
        "is_active": true,
        "count": 1,
        "bigId": 9007199254740993i64,
        "emptyVal": null,
        "labels": {"env": "prod"}
    });
    assert!(
        !filter::matches_filter(&item, "is_active"),
        "global search must not match JSON key names"
    );
    assert!(filter::matches_filter(&item, "emptyVal=null"));
    assert!(filter::matches_filter(&item, "missingField=null"));
    assert!(filter::matches_filter(&item, "is_active=1"));
    assert!(filter::matches_filter(&item, "count=1.0"));
    assert!(filter::matches_filter(&item, "count=01"));
    assert!(filter::matches_filter(&item, "bigId>9007199254740992"));
    assert!(filter::matches_filter(&item, "labels=env"));
    assert!(filter::matches_filter(&item, "labels=prod"));
    assert!(filter::validate_filter("name.lower()=default").is_ok());
    assert!(filter::matches_filter(&item, "name.lower()=default"));
}

#[test]
fn test_format_yaml_sibling_block_json_dot_config_nest_flattened_escape_csv_and_projections() {
    // 1. YAML sequence of mappings where first key is a block scalar followed by sibling timestamp
    let yaml_item = json!({
        "items": [{"a": "line1\nline2", "createTime": "2025-01-15T10:00:00Z"}]
    });
    let yaml_out = format_single(
        &yaml_item,
        &DisplayOptions {
            format: Some("yaml".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert!(
        yaml_out.contains("createTime: '2025-01-15T10:00:00Z'"),
        "sibling timestamp after sequence block scalar must be quoted:\n{yaml_out}"
    );

    // 2. json(.) must not wrap under "" key
    let obj = json!({"core": {"project": "myproj"}});
    let json_dot = format_single(
        &obj,
        &DisplayOptions {
            format: Some("json(.)".into()),
            default_format: "json".into(),
            ..Default::default()
        },
    );
    let parsed: serde_json::Value = serde_json::from_str(&json_dot).unwrap();
    assert_eq!(parsed, obj);

    // 3. 3-level nested config format -> [properties.core]
    let nested_cfg =
        json!({"name": "default", "properties": {"core": {"project": "p1", "account": null}}});
    let cfg_out = format_single(
        &nested_cfg,
        &DisplayOptions {
            format: Some("config".into()),
            default_format: "config".into(),
            ..Default::default()
        },
    );
    assert!(
        cfg_out.contains("[properties.core]\naccount (unset)\nproject = p1\n"),
        "3-level config must recurse:\n{cfg_out}"
    );

    // 4. flattened escapes newlines and leading/trailing whitespace
    let flat_out = format_single(
        &json!({"core": {"project": "hello\nworld"}}),
        &DisplayOptions {
            format: Some("flattened".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert_eq!(flat_out, "core.project: \"hello\\nworld\"\n");

    // 5. csv quotes delimiter & surrounding whitespace; value[quote] quotes values
    let csv_out = format_single(
        &json!({"v": "  spaced;val  "}),
        &DisplayOptions {
            format: Some("csv[no-heading](v)".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert_eq!(csv_out, "\"  spaced;val  \"\n");

    let val_q = format_single(
        &json!({"v": "a;b"}),
        &DisplayOptions {
            format: Some("value[quote](v)".into()),
            default_format: "yaml".into(),
            ..Default::default()
        },
    );
    assert_eq!(val_q, "\"a;b\"\n");

    // 6. (proj)[attrs] order, yaml[no-undefined], --flatten with bracket index, projections
    assert!(gcloud_format::validate_format("table(name)[box]").is_ok());
    let no_undef = format_single(
        &json!({"a": 1, "b": null}),
        &DisplayOptions {
            format: Some("json[no-undefined]".into()),
            default_format: "json".into(),
            ..Default::default()
        },
    );
    assert!(
        !no_undef.contains("\"b\""),
        "no-undefined must drop null: {no_undef}"
    );

    let flat_bracket = format_list(
        vec![json!({"a": {"b": [{"c": [1, 2]}]}})],
        &DisplayOptions {
            format: Some("value(a.b[0].c)".into()),
            default_format: "yaml".into(),
            flatten: vec!["a.b[0].c[]".into()],
            ..Default::default()
        },
    );
    assert_eq!(flat_bracket, "1\n2\n");

    // Projections: split/join default `/`, size binary, float 6 sig figs, notnull array filter, slice(bogus)
    let p_item = json!({
        "path": "a/b/c",
        "sz": 1,
        "z": 0,
        "f": 1.23456789,
        "arr": [1, null, 2],
        "s": "abcdef"
    });
    assert_eq!(
        format_single(
            &p_item,
            &DisplayOptions {
                format: Some("value(path.split().join('-'))".into()),
                ..Default::default()
            }
        ),
        "a-b-c\n"
    );
    assert_eq!(
        format_single(
            &p_item,
            &DisplayOptions {
                format: Some("value(sz.size(units_in=K),z.size(),f.float(),s.slice(bogus))".into()),
                ..Default::default()
            }
        ),
        "1 KiB\t0\t1.23457\t\n"
    );
    assert_eq!(
        format_single(
            &p_item,
            &DisplayOptions {
                format: Some("json(arr.notnull())".into()),
                ..Default::default()
            }
        ),
        "{\n  \"arr\": [\n    1,\n    2\n  ]\n}\n"
    );
}

#[test]
fn test_declarative_and_cli_security_tracks_and_apis_map() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "ya29.test").unwrap();

    // 1. Cross-resource declarative DELETE redirection must be rejected before HTTP
    let (rc, _, err) = run_cli(
        &[
            "workflows",
            "delete",
            "projects/p/locations/us-central1/operations/victim-op",
            "--project=p",
        ],
        tmp.path(),
    );
    assert_ne!(rc, 0, "cross-resource workflows delete must fail");
    assert!(
        err.contains("does not match expected collection template"),
        "unexpected stderr: {err}"
    );

    // 2. Unvalidated full-resource prefix in firestore/iam/billing describe must fail
    for args in [
        &[
            "firestore",
            "databases",
            "describe",
            "projects/p/databases/(default)/documents/secrets/token",
            "--project=p",
        ][..],
        &[
            "iam",
            "roles",
            "describe",
            "projects/p/serviceAccounts/sa@p.iam.gserviceaccount.com/keys",
        ][..],
        &[
            "billing",
            "accounts",
            "describe",
            "billingAccounts/012345/projects",
        ][..],
    ] {
        let (rc, _, _) = run_cli(args, tmp.path());
        assert_ne!(rc, 0, "cross-resource describe {:?} must fail", args);
    }

    // 3. Native release-track isolation & __bare__ rejection
    for args in [
        &["preview", "auth", "list"][..],
        &["emulators", "pubsub", "env-init"][..],
        &["__bare__", "--help"][..],
        &["__bare__", "-h"][..],
        &["version", "--no-uri"][..],
        &["version", "--sort-by=name"][..],
        &["version", "--filter=a=b"][..],
        &["config", "list", "--no-uri"][..],
    ] {
        let (rc, _, _) = run_cli(args, tmp.path());
        assert_eq!(rc, 2, "Command {:?} must exit 2", args);
    }
    let (rc, out, _) = run_cli(&["preview", "config", "--help"], tmp.path());
    assert_eq!(rc, 0, "preview config --help must succeed");
    assert!(out.contains("gcloud preview config"));

    // 4. config configurations delete must be atomic (not delete `other` if `default` is active)
    let (rc, _, _) = run_cli(
        &["config", "configurations", "create", "default"],
        tmp.path(),
    );
    assert_eq!(rc, 0);
    let (rc, _, _) = run_cli(
        &[
            "config",
            "configurations",
            "create",
            "other",
            "--no-activate",
        ],
        tmp.path(),
    );
    assert_eq!(rc, 0);
    let (rc, _, _) = run_cli(
        &["config", "configurations", "delete", "other", "default"],
        tmp.path(),
    );
    assert_ne!(rc, 0, "deleting active config must fail");
    assert!(
        tmp.path()
            .join("configurations")
            .join("config_other")
            .exists(),
        "config_other must not be deleted when later arg fails validation"
    );

    // 5. Nonexistent configuration unset must fail (not silently exit 0)
    let (rc, _, _) = run_cli(
        &[
            "--configuration=does-not-exist",
            "config",
            "unset",
            "core/project",
        ],
        tmp.path(),
    );
    assert_ne!(rc, 0, "unset on nonexistent config must fail");

    // 6. Scalar YAML --flags-file must error (not silently succeed)
    let bad_ff = tmp.path().join("scalar.yaml");
    std::fs::write(&bad_ff, "plain scalar\n").unwrap();
    let (rc, _, _) = run_cli(
        &["--flags-file", bad_ff.to_str().unwrap(), "version"],
        tmp.path(),
    );
    assert_ne!(rc, 0, "scalar --flags-file must fail");

    // 7. Verified `apis_map.py` default_version: GA `compute` must default to `v1`, NOT `alpha`!
    let reg = gcloud_cli::get_registry();
    let compute_api = reg
        .get_api("compute", None)
        .expect("compute API in registry");
    assert_eq!(
        compute_api.version, "v1",
        "compute default API version must be v1 (parsed from _ApiDefMap)"
    );
    let dm_api = reg
        .get_api("deploymentmanager", None)
        .expect("deploymentmanager API in registry");
    assert_eq!(dm_api.version, "v2");
    let mon_api = reg
        .get_api("monitoring", None)
        .expect("monitoring API in registry");
    assert_eq!(mon_api.version, "v3");
}
