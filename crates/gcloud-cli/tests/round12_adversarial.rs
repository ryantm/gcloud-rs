use std::process::Command;

fn gcloud_bin() -> String {
    env!("CARGO_BIN_EXE_gcloud-rs").to_string()
}

fn temp_config_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r12_{}_{}_{}",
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

#[test]
fn round12_core_properties_and_config_rename() {
    // 1. Property registry matches upstream SDK 594.0.0: auth/disable_ssl_validation (not core), no sql/region
    let prop_reg = gcloud_core::properties::PropertyRegistry::new();
    assert!(prop_reg.is_valid_property("auth", "disable_ssl_validation"));
    assert!(!prop_reg.is_valid_property("core", "disable_ssl_validation"));
    assert!(!prop_reg.is_valid_property("sql", "region"));

    // 2. config configurations rename rejects active configuration (both persisted and via --configuration)
    let cfg = temp_config_dir("rename");
    let _ = Command::new(gcloud_bin())
        .args(["config", "set", "core/project", "init-proj"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["config", "configurations", "create", "other"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Active is now "other"; renaming "other" must fail with exit 1
    let r1 = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "rename",
            "other",
            "--new-name=other2",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(r1.status.code(), Some(1));

    // Selecting "default" via --configuration and renaming "default" must also fail
    let r2 = Command::new(gcloud_bin())
        .args([
            "--configuration=default",
            "config",
            "configurations",
            "rename",
            "default",
            "--new-name=default2",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(r2.status.code(), Some(1));

    // Renaming inactive "default" while "other" is active succeeds
    let r3 = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "rename",
            "default",
            "--new-name=archived",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(r3.status.code(), Some(0));

    // 3. Empty section suppression in `config list` after unsetting last property in a section
    let _ = Command::new(gcloud_bin())
        .args(["config", "set", "compute/zone", "us-central1-a"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let _ = Command::new(gcloud_bin())
        .args(["config", "unset", "compute/zone"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let list_out = Command::new(gcloud_bin())
        .args(["config", "list"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let stdout = String::from_utf8_lossy(&list_out.stdout);
    assert!(
        !stdout.contains("[compute]"),
        "empty [compute] section should not appear in config list: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round12_http_proxy_and_trace_token_header() {
    // 1. Partial proxy config fails closed (missing proxy/type)
    let cfg = temp_config_dir("proxy");
    let _ = Command::new(gcloud_bin())
        .args(["config", "set", "proxy/address", "127.0.0.1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let _ = Command::new(gcloud_bin())
        .args(["config", "set", "proxy/port", "8888"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["projects", "list"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("proxy/type") || stderr.contains("proxy"),
        "expected partial proxy error, got: {stderr}"
    );

    // 2. core/trace_token sent as Cookie header, NOT ?trace=token:... query param
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = vec![0u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let body = r#"{"projects":[]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
        req
    });

    let cfg2 = temp_config_dir("trace");
    let out2 = Command::new(gcloud_bin())
        .args([
            "projects",
            "list",
            "--format=json",
            "--trace-token=tok-r12-abc",
        ])
        .env("CLOUDSDK_CONFIG", &cfg2)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            format!("http://{addr}/"),
        )
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let raw_req = handle.join().unwrap();
    let req_line = raw_req.lines().next().unwrap_or("");
    assert!(
        !req_line.contains("trace="),
        "trace token must NOT be placed in URL query string: {req_line}"
    );
    assert!(
        raw_req.to_ascii_lowercase().contains("cookie: tok-r12-abc"),
        "trace token must be sent in Cookie header: {raw_req}"
    );
    let _ = std::fs::remove_dir_all(&cfg);
    let _ = std::fs::remove_dir_all(&cfg2);
}

#[test]
fn round12_auth_token_precedence_and_token_host() {
    // 1. CLOUDSDK_AUTH_ACCESS_TOKEN overrides auth/access_token_file
    let cfg = temp_config_dir("auth_prec");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.from_file\n").unwrap();
    let _ = Command::new(gcloud_bin())
        .args([
            "config",
            "set",
            "auth/access_token_file",
            tok_file.to_str().unwrap(),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "print-access-token"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.from_env_wins")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "ya29.from_env_wins"
    );

    // 2. auth/token_host overrides token endpoint for authorized_user ADC refresh
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = vec![0u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let body =
            r#"{"access_token":"ya29.custom_token_host","expires_in":3600,"token_type":"Bearer"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
        req
    });

    let adc_file = cfg.join("adc.json");
    std::fs::write(
        &adc_file,
        r#"{"type":"authorized_user","client_id":"cid","client_secret":"csec","refresh_token":"rtok"}"#,
    )
    .unwrap();
    let out2 = Command::new(gcloud_bin())
        .args(["auth", "application-default", "print-access-token"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &adc_file)
        .env("CLOUDSDK_AUTH_TOKEN_HOST", format!("http://{addr}/token"))
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out2.stdout).trim(),
        "ya29.custom_token_host"
    );
    let raw_req = handle.join().unwrap();
    assert!(raw_req.starts_with("POST /token "));

    // 3. ADC print-access-token --lifetime without impersonation fails closed for authorized_user
    let out3 = Command::new(gcloud_bin())
        .args([
            "auth",
            "application-default",
            "print-access-token",
            "--lifetime=600s",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &adc_file)
        .env("CLOUDSDK_AUTH_TOKEN_HOST", format!("http://{addr}/token"))
        .output()
        .unwrap();
    assert_ne!(out3.status.code(), Some(0));
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round12_format_and_filter_regressions() {
    // 1. Multi-byte UTF-8 tz offset in date() must NOT panic
    let rec = serde_json::json!({"t": "2026-01-01T00:00:00Z"});
    let _ = gcloud_format::format_single(
        &rec,
        &gcloud_format::DisplayOptions {
            format: Some("value(t.date(tz='+\u{2603}00'))".into()),
            ..Default::default()
        },
    );

    // 2. Indexed array projection preserves exact index slot & supports negative indices
    let arr_rec = serde_json::json!({"a": [10, 20, 30]});
    let j_pos = gcloud_format::format_single(
        &arr_rec,
        &gcloud_format::DisplayOptions {
            format: Some("json(a[2])".into()),
            ..Default::default()
        },
    );
    let v_pos: serde_json::Value = serde_json::from_str(&j_pos).unwrap();
    assert_eq!(v_pos, serde_json::json!({"a": [null, null, 30]}));

    let j_neg = gcloud_format::format_single(
        &arr_rec,
        &gcloud_format::DisplayOptions {
            format: Some("json(a[-1])".into()),
            ..Default::default()
        },
    );
    let v_neg: serde_json::Value = serde_json::from_str(&j_neg).unwrap();
    assert_eq!(v_neg, serde_json::json!({"a": [null, null, 30]}));

    // 3. Multiple [...] attribute blocks parsed properly
    let list_recs = vec![serde_json::json!({"id": "alpha"})];
    let tbl = gcloud_format::format_list(
        list_recs,
        &gcloud_format::DisplayOptions {
            format: Some("table[box][no-heading](id)".into()),
            ..Default::default()
        },
    );
    assert!(tbl.contains("┌"), "expected box border: {tbl}");
    assert!(!tbl.contains("ID"), "expected no heading: {tbl}");

    // 4. Empty comma-separated columns rejected in format validation
    for bad in ["table(,)", "csv(,)", "value(,)", "get(,)", "multi(,)"] {
        assert!(
            gcloud_format::validate_format(bad).is_err(),
            "expected error for {bad}"
        );
    }

    // 5. duration(): bare numeric seconds use P1D, suffixed seconds use PT24H, NaN/Inf safe
    let dur_rec = serde_json::json!({"bare": "86400", "suff": "86400s", "huge": "1e300"});
    let dur_out = gcloud_format::format_single(
        &dur_rec,
        &gcloud_format::DisplayOptions {
            format: Some("value(bare.duration(), suff.duration(), huge.duration())".into()),
            ..Default::default()
        },
    );
    assert_eq!(dur_out.trim(), "P1D\tPT24H");

    // 6. size(): uses "bytes" (not "B") and auto-scales when units_out is unset or B
    let sz_rec = serde_json::json!({"small": 512, "kb": 2048});
    let sz_out = gcloud_format::format_single(
        &sz_rec,
        &gcloud_format::DisplayOptions {
            format: Some("value(small.size(), kb.size())".into()),
            ..Default::default()
        },
    );
    assert_eq!(sz_out.trim(), "512 bytes\t2 KiB");

    // 7. scope(): only falls back to basename on https:// URLs
    let sc_rec = serde_json::json!({"rel": "foo/bar", "url": "https://example.com/a/b"});
    let sc_out = gcloud_format::format_single(
        &sc_rec,
        &gcloud_format::DisplayOptions {
            format: Some("value(rel.scope(other), url.scope(other))".into()),
            ..Default::default()
        },
    );
    assert_eq!(sc_out.trim(), "foo/bar\tb");

    // 8. Filter: NOT(id=core) without space after NOT
    let f_items = vec![
        serde_json::json!({"id": "core"}),
        serde_json::json!({"id": "bq"}),
    ];
    let f_out = gcloud_format::format_list(
        f_items,
        &gcloud_format::DisplayOptions {
            format: Some("value(id)".into()),
            filter: Some("NOT(id=core)".into()),
            ..Default::default()
        },
    );
    assert_eq!(f_out.trim(), "bq");
}

#[test]
fn round12_emulators_env_init_shell_quoting() {
    let cfg = temp_config_dir("emu_quote");
    let ds_dir = cfg.join("emulators/datastore");
    std::fs::create_dir_all(&ds_dir).unwrap();
    std::fs::write(
        ds_dir.join("env.yaml"),
        "DATASTORE_PROJECT_ID: \"p';touch /tmp/pwned;'\"\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["beta", "emulators", "datastore", "env-init"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("export DATASTORE_PROJECT_ID=p';touch"),
        "unquoted shell metacharacters in env-init: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round12_cli_and_declarative_validations() {
    let cfg = temp_config_dir("cli_decl");

    // 1. gcloud --version beta & gcloud -v alpha exit 0; gcloud beta --version exits 2
    for ok_args in [&["--version", "beta"][..], &["-v", "alpha"][..]] {
        let out = Command::new(gcloud_bin())
            .args(ok_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "failed for {ok_args:?}");
    }
    let bad_ver = Command::new(gcloud_bin())
        .args(["beta", "--version"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bad_ver.status.code(), Some(2));

    // 2. gcloud beta help alpha exits 0
    let help_out = Command::new(gcloud_bin())
        .args(["beta", "help", "alpha"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(help_out.status.code(), Some(0));

    // 3. Global list flag gating (--limit on storage ls, --page-size on iam sa list, --no-uri on scheduler update http)
    for bad_args in [
        &["storage", "ls", "--limit=1"][..],
        &["logging", "read", "--page-size=5"][..],
        &["iam", "service-accounts", "list", "--page-size=5"][..],
        &["services", "list", "--uri"][..],
        &["scheduler", "jobs", "update", "http", "j1", "--no-uri"][..],
        &[
            "workflows",
            "describe",
            "wf1",
            "EXTRA",
            "--location=us-central1",
        ][..],
        &["ml", "video", "detect-labels", "gs://b/o", "EXTRA"][..],
        &[
            "workflows",
            "describe",
            "wf1",
            "--location=us-central1",
            "--name=bogus",
        ][..],
        &[
            "workflows",
            "deploy",
            "wf1",
            "--location=us-central1",
            "--labels=notakv",
        ][..],
        &[
            "workflows",
            "deploy",
            "wf1",
            "--location=us-central1",
            "--labels==val",
        ][..],
        &[
            "access-context-manager",
            "perimeters",
            "create",
            "p1",
            "--title=t",
            "--policy=123",
            "--perimeter-type=PERIMETER_TYPE_REGULAR",
        ][..],
        &[
            "workflows",
            "deploy",
            "wf1",
            "--location=us-central1",
            "--call-log-level=bogus",
        ][..],
    ] {
        let out = Command::new(gcloud_bin())
            .args(bad_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for {bad_args:?}, got {:?} stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 4. Mutually exclusive flags rejected pre-auth across native commands
    for mutex_args in [
        &["projects", "create", "p1", "--organization=1", "--folder=2"][..],
        &[
            "resource-manager",
            "folders",
            "list",
            "--organization=1",
            "--folder=2",
        ][..],
        &["iam", "roles", "list", "--organization=1", "--project=p1"][..],
        &[
            "iam",
            "roles",
            "describe",
            "myRole",
            "--organization=1",
            "--project=p1",
        ][..],
        &[
            "logging",
            "read",
            "severity>=ERROR",
            "--organization=1",
            "--folder=2",
        ][..],
        &[
            "compute",
            "disks",
            "list",
            "--zones=us-central1-a",
            "--regions=us-central1",
        ][..],
        &[
            "compute",
            "disks",
            "describe",
            "d1",
            "--zone=us-central1-a",
            "--region=us-central1",
        ][..],
        &[
            "compute",
            "addresses",
            "list",
            "--global",
            "--regions=us-central1",
        ][..],
        &[
            "compute",
            "operations",
            "list",
            "--global",
            "--zones=us-central1-a",
        ][..],
        &[
            "spanner",
            "instances",
            "create",
            "i1",
            "--config=c1",
            "--description=d",
            "--nodes=1",
            "--processing-units=100",
        ][..],
    ] {
        let out = Command::new(gcloud_bin())
            .args(mutex_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for mutex {mutex_args:?}, got {:?} stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 5. Encoded colon `%3A` rejected in validate_resource_id
    assert!(gcloud_commands::validate_resource_id("secret%3AgetIamPolicy", "SECRET").is_err());
    assert!(gcloud_commands::validate_resource_id("secret%3agetIamPolicy", "SECRET").is_err());
    assert!(gcloud_commands::validate_resource_id("valid-secret_1", "SECRET").is_ok());

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round12_plugins_bq_and_gsutil_regressions() {
    use std::os::unix::process::CommandExt;
    let cfg = temp_config_dir("plugins");

    // 1. gsutil -h rejects CRLF header injection and invalid header names before network I/O
    let out1 = Command::new(gcloud_bin())
        .arg0("gsutil")
        .args(["-h", "X-Evil: foo\r\nX-Injected: bar", "version"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out1.status.code(), Some(1));

    let out2 = Command::new(gcloud_bin())
        .arg0("gsutil")
        .args(["-h", "Bad Header: val", "version"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(1));

    // 2. gsutil mb rejects object URLs before network I/O
    let out3 = Command::new(gcloud_bin())
        .arg0("gsutil")
        .args(["mb", "-p", "proj", "gs://my-bucket/some-obj"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out3.status.code(), Some(1));

    // 3. gsutil mb writes Creating... to stderr (not stdout), and -q suppresses it
    let gcs_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let gcs_addr = gcs_listener.local_addr().unwrap();
    let gcs_handle = std::thread::spawn(move || {
        use std::io::{Read, Write};
        for _ in 0..2 {
            let (mut stream, _) = gcs_listener.accept().unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = r#"{"name":"bkt1"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    let mb_out = Command::new(gcloud_bin())
        .arg0("gsutil")
        .args(["mb", "-p", "proj", "gs://bkt1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .env("STORAGE_EMULATOR_HOST", format!("http://{gcs_addr}"))
        .output()
        .unwrap();
    assert!(mb_out.status.success());
    assert!(mb_out.stdout.is_empty(), "gsutil mb stdout must be empty");
    assert!(
        String::from_utf8_lossy(&mb_out.stderr).contains("Creating gs://bkt1/..."),
        "expected Creating line on stderr"
    );
    let mb_q = Command::new(gcloud_bin())
        .arg0("gsutil")
        .args(["-q", "mb", "-p", "proj", "gs://bkt1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .env("STORAGE_EMULATOR_HOST", format!("http://{gcs_addr}"))
        .output()
        .unwrap();
    assert!(mb_q.status.success());
    assert!(mb_q.stdout.is_empty());
    assert!(mb_q.stderr.is_empty(), "gsutil -q mb must suppress stderr");
    gcs_handle.join().unwrap();

    // 4. bq ls -j <project_id> hits /projects/<project_id>/jobs
    // 5. bq ls -- -j hits datasets/-j/tables (NOT /jobs)
    // 6. bq query fails non-zero when errors[] is returned
    let bq_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bq_addr = bq_listener.local_addr().unwrap();
    let bq_handle = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let mut reqs = Vec::new();
        for idx in 0..3 {
            let (mut stream, _) = bq_listener.accept().unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            reqs.push(String::from_utf8_lossy(&buf[..n]).to_string());
            let body = match idx {
                0 => r#"{"jobs":[]}"#,
                1 => r#"{"tables":[]}"#,
                _ => {
                    r#"{"jobComplete":true,"errors":[{"reason":"invalidQuery","message":"Syntax error"}]}"#
                }
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
        reqs
    });
    let bq1 = Command::new(gcloud_bin())
        .arg0("bq")
        .args([
            "--project_id=default-proj",
            &format!("--api=http://{bq_addr}"),
            "ls",
            "-j",
            "other-proj",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .output()
        .unwrap();
    assert!(bq1.status.success());

    let bq2 = Command::new(gcloud_bin())
        .arg0("bq")
        .args([
            "--project_id=default-proj",
            &format!("--api=http://{bq_addr}"),
            "ls",
            "--",
            "-j",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .output()
        .unwrap();
    assert!(bq2.status.success());

    let bq3 = Command::new(gcloud_bin())
        .arg0("bq")
        .args([
            "--project_id=default-proj",
            &format!("--api=http://{bq_addr}"),
            "query",
            "SELECT BAD",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .output()
        .unwrap();
    assert_ne!(bq3.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&bq3.stderr).contains("Syntax error"),
        "expected BQ error message on stderr"
    );

    let reqs = bq_handle.join().unwrap();
    assert!(
        reqs[0].contains("/bigquery/v2/projects/other-proj/jobs"),
        "expected jobs endpoint for other-proj, got: {}",
        reqs[0]
    );
    assert!(
        reqs[1].contains("/bigquery/v2/projects/default-proj/datasets/-j/tables"),
        "expected datasets/-j/tables after --, got: {}",
        reqs[1]
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
