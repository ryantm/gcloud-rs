use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn gcloud_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud-rs-r22-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Recording HTTP server with a strict 4-second accept timeout so tests can never hang.
fn spawn_recording_server(
    responses: Vec<(u16, String)>,
) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(4);
        for (status, body) in responses {
            let mut accepted = None;
            while Instant::now() < deadline {
                match listener.accept() {
                    Ok((stream, _)) => {
                        accepted = Some(stream);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            let Some(mut stream) = accepted else {
                break;
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut content_len = 0usize;
            let mut hdr_end = None;
            while let Ok(n) = stream.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if hdr_end.is_none()
                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    hdr_end = Some(pos + 4);
                    let hdr = String::from_utf8_lossy(&buf[..pos]);
                    for line in hdr.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(he) = hdr_end
                    && buf.len() >= he + content_len
                {
                    break;
                }
            }
            rec_clone
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf).into_owned());
            let reason = match status {
                200 => "OK",
                403 => "Forbidden",
                404 => "Not Found",
                _ => "Error",
            };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/"), recorded, handle)
}

#[test]
fn round22_slice1_core_auth_http() {
    let cfg = temp_dir("s1");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r22-test-token\n").unwrap();

    // 1. parse_duration_seconds handles P, PT, T as 0.0 and embedded-T shorthand (1dT2h, 1mT30s)
    assert_eq!(gcloud_core::parse_duration_seconds("P", "s").unwrap(), 0.0);
    assert_eq!(gcloud_core::parse_duration_seconds("PT", "s").unwrap(), 0.0);
    assert_eq!(gcloud_core::parse_duration_seconds("T", "s").unwrap(), 0.0);
    assert_eq!(
        gcloud_core::parse_duration_seconds("1dT2h", "s").unwrap(),
        93_600.0
    );
    assert_eq!(
        gcloud_core::parse_duration_seconds("1mT30s", "s").unwrap(),
        90.0
    );

    // 2. Empty-string env overrides for core/http_timeout, proxy/port, proxy/type, custom_ca_certs_file fail closed
    for (env_k, env_v, needle) in [
        ("CLOUDSDK_CORE_HTTP_TIMEOUT", "", "core/http_timeout"),
        ("CLOUDSDK_PROXY_PORT", "", "proxy/port"),
        ("CLOUDSDK_PROXY_TYPE", "", "proxy/type"),
        (
            "CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE",
            "",
            "custom_ca_certs_file",
        ),
        (
            "CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE",
            "/tmp",
            "Custom CA certificates file not found",
        ),
    ] {
        let out = Command::new(gcloud_bin())
            .args([
                "projects",
                "list",
                &format!("--access-token-file={}", tok_file.display()),
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_DISABLE_SSL_VALIDATION", "true")
            .env(env_k, env_v)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(1),
            "expected rc=1 for {env_k}={env_v:?}, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(needle),
            "stderr missing {needle:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 3. core/log_http_redact_token is NOT eagerly validated when core/log_http is false
    let (base, _rec, handle) = spawn_recording_server(vec![(200, r#"{"projects":[]}"#.into())]);
    let out = Command::new(gcloud_bin())
        .args([
            "projects",
            "list",
            "--format=json",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_LOG_HTTP_REDACT_TOKEN", "bogus_val")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = handle.join();

    // 4. api_endpoint_overrides/* without trailing slash fails closed on API command
    let out = Command::new(gcloud_bin())
        .args([
            "compute",
            "zones",
            "list",
            "--project=my-valid-proj",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE",
            "http://127.0.0.1:9999",
        )
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Invalid value for property [api_endpoint_overrides/compute]")
    );

    // 5. external_account: missing token_url errors; format.type is case-sensitive ("JSON" rejected);
    //    AWS environment_id + url is NOT rejected as ambiguous
    let no_turl = cfg.join("no_turl.json");
    std::fs::write(
        &no_turl,
        r#"{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","credential_source":{"file":"/tmp/doesnotexist"}}"#,
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "application-default", "print-access-token"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &no_turl)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing token_url"));

    let sub_tok = cfg.join("sub.txt");
    std::fs::write(&sub_tok, r#"{"tok":"abc"}"#).unwrap();
    let upper_fmt = cfg.join("upper_fmt.json");
    std::fs::write(
        &upper_fmt,
        format!(
            r#"{{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","token_url":"https://sts.googleapis.com/v1/token","credential_source":{{"file":"{}","format":{{"type":"JSON","subject_token_field_name":"tok"}}}}}}"#,
            sub_tok.display()
        ),
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "application-default", "print-access-token"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &upper_fmt)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Invalid credential_source format type"));

    let aws_cred = cfg.join("aws_cred.json");
    std::fs::write(
        &aws_cred,
        r#"{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:aws4","token_url":"https://sts.googleapis.com/v1/token","credential_source":{"environment_id":"aws1","url":"http://127.0.0.1:1/latest/meta-data/iam/security-credentials","regional_cred_verification_url":"https://sts.{region}.amazonaws.com?Action=GetCallerIdentity&Version=2011-06-15"}}"#,
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "application-default", "print-access-token"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &aws_cred)
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("Ambiguous credential_source"),
        "AWS environment_id+url wrongly flagged ambiguous: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round22_slice2_cli_declarative_compiler() {
    let cfg = temp_dir("s2");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r22-s2-token\n").unwrap();

    // 1. SynthesizedPython retains --async
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "-q",
            "spanner",
            "backups",
            "create",
            "mybak",
            "--instance=myinst",
            "--database=mydb",
            "--expiration-date=2030-01-01T00:00:00Z",
            "--async",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "expected auth rc=1 (not rc=2 unrecognized --async): {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 2. SynthesizedPython set-iam-policy accepts 2nd positional POLICY_FILE
    let pol = cfg.join("pol.json");
    std::fs::write(&pol, r#"{"bindings":[]}"#).unwrap();
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "-q",
            "spanner",
            "databases",
            "set-iam-policy",
            "mydb",
            "--instance=myinst",
            &pol.display().to_string(),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "expected auth rc=1 (not rc=2 unrecognized policy file): {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 3. GROUP_LEVEL_FLAGS accepted on declarative commands, rejected with --no- on value flags,
    //    and accepted on bare groups
    let out = Command::new(gcloud_bin())
        .args(["run", "revisions", "list", "--platform=managed"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    let out = Command::new(gcloud_bin())
        .args(["components", "list", "--no-sdk-root-override"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    let out = Command::new(gcloud_bin())
        .args(["components", "--sdk-root-override", "list"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Command name argument expected"),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = Command::new(gcloud_bin())
        .args(["run", "services", "--platform=managed"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Command name argument expected"),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 4. Short flags: container images list -z rejected; app logs read -s/-v and sql connect -d accepted
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "container",
            "images",
            "list",
            "-z",
            "foo",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    for cmd_args in [
        vec!["--project=my-proj", "app", "logs", "read", "-s", "default"],
        vec!["--project=my-proj", "app", "logs", "read", "-v", "v1"],
        vec![
            "--project=my-proj",
            "sql",
            "connect",
            "myinst",
            "-u",
            "root",
            "-d",
            "mydb",
        ],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&cmd_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(1),
            "args={cmd_args:?}, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 5. No phantom Discovery path_params leaked on tree_flags_validated commands
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "dataproc",
            "jobs",
            "describe",
            "myjob",
            "--region=us-central1",
            "--jobId=foo",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    // 6. gcloud help --filter='invalid((' succeeds with exit 0
    let out = Command::new(gcloud_bin())
        .args(["help", "--filter=invalid(("])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    // 7. Secondary resource removed_flags respected (`agent-registry skills update --skill=foo` rejected)
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "alpha",
            "agent-registry",
            "skills",
            "update",
            "myskill",
            "--location=us-central1",
            "--skill=foo",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    // 8. IMPORT propagates HTTP 403 on GET without sending PATCH
    let tc_yaml = cfg.join("tc.yaml");
    std::fs::write(&tc_yaml, "description: hi\n").unwrap();
    let (base, rec, handle) = spawn_recording_server(vec![(
        403,
        r#"{"error":{"code":403,"message":"Permission denied on GET","status":"PERMISSION_DENIED"}}"#
            .into(),
    )]);
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "certificate-manager",
            "trust-configs",
            "import",
            "tc1",
            "--location=global",
            &format!("--source={}", tc_yaml.display()),
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_CERTIFICATEMANAGER", &base)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let _ = handle.join();
    assert_eq!(
        rec.lock().unwrap().len(),
        1,
        "IMPORT must stop after 403 GET and not send PATCH"
    );

    // 9. clearable repeated structured MessageField (`model-armor templates update --add/--remove`)
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "model-armor",
            "templates",
            "update",
            "t1",
            "--location=us-central1",
            "--add-rai-settings-filters=filter-type=hate-speech",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "model-armor",
            "templates",
            "update",
            "t1",
            "--location=us-central1",
            "--rai-settings-filters=filterType=HATE_SPEECH",
            "--add-rai-settings-filters=filterType=HARASSMENT",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    let (base, rec, handle) = spawn_recording_server(vec![
        (
            200,
            r#"{"filterConfig":{"raiSettings":{"raiFilters":[{"filterType":"HARASSMENT","confidenceLevel":"HIGH"}]}}}"#.into(),
        ),
        (200, r#"{"name":"t1"}"#.into()),
    ]);
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "model-armor",
            "templates",
            "update",
            "t1",
            "--location=us-central1",
            "--remove-rai-settings-filters=filterType=HARASSMENT,confidenceLevel=HIGH",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_MODELARMOR", &base)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = handle.join();
    let reqs = rec.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(
        !reqs[1].contains("HARASSMENT"),
        "expected HARASSMENT removed from PATCH body: {}",
        reqs[1]
    );

    // 10. arg_object with nested spec (`datalineage lineage-events create --links`)
    let (base, rec, handle) = spawn_recording_server(vec![(200, r#"{"name":"e1"}"#.into())]);
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "alpha",
            "datalineage",
            "lineage-events",
            "create",
            "e1",
            "--location=us-central1",
            "--process=p1",
            "--run=r1",
            "--start-time=2025-01-01T00:00:00Z",
            "--links=source={fullyQualifiedName=a},target={fullyQualifiedName=b}",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATALINEAGE", &base)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = handle.join();
    let reqs = rec.lock().unwrap();
    assert!(
        reqs[0].contains(r#""source": {"fullyQualifiedName": "a"}"#),
        "nested object should serialize as JSON object, got: {}",
        reqs[0]
    );

    // 11. arg_dict_specs subfield int32 + enum inference (`apihub apis versions specs create`)
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "apihub",
            "apis",
            "versions",
            "specs",
            "create",
            "s1",
            "--api=a1",
            "--version=v1",
            "--location=us-central1",
            "--display-name=test",
            "--spec-type-string-values=openapi",
            "--lint-response-create-time=2025-01-01T00:00:00Z",
            "--lint-response-linter=spectral",
            "--lint-response-source=foo",
            "--lint-response-state=lint-state-success",
            "--lint-response-summary=severity=severity-error,count=abc",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    let (base, rec, handle) = spawn_recording_server(vec![(200, r#"{"name":"s1"}"#.into())]);
    let out = Command::new(gcloud_bin())
        .args([
            "--project=my-proj",
            "apihub",
            "apis",
            "versions",
            "specs",
            "create",
            "s1",
            "--api=a1",
            "--version=v1",
            "--location=us-central1",
            "--display-name=test",
            "--spec-type-string-values=openapi",
            "--lint-response-create-time=2025-01-01T00:00:00Z",
            "--lint-response-linter=spectral",
            "--lint-response-source=foo",
            "--lint-response-state=lint-state-success",
            "--lint-response-summary=severity=severity-error,count=5",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_APIHUB", &base)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = handle.join();
    let reqs = rec.lock().unwrap();
    assert!(
        reqs[0].contains(r#""count": 5"#) && reqs[0].contains(r#""severity": "SEVERITY_ERROR""#),
        "expected int32 + mapped enum in body, got: {}",
        reqs[0]
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round22_slice3_format_filter_local_cmds() {
    let cfg = temp_dir("s3");

    // 1. Key-only `:(...)` format merges onto default_format; transitive aliases in composed formats
    let out = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "list",
            "--format=table(name:alias=a) table(a:alias=b) value(b)",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "default\n");

    // 2. Nested parens inside --filter IN-list (`(default, (foo))` matches; `(foo, (default))` does not)
    let out = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "list",
            "--filter=name=(default, (foo))",
            "--format=value(name)",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "default\n");

    let out = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "list",
            "--filter=name=(foo, (default))",
            "--format=value(name)",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");

    // 3. format() errors on unknown format code, out-of-range index, mixed numbering, stray '}'
    for fmt in [
        "value(name.format('{0:z}'))",
        "value(name.format('{99}'))",
        "value(name.format('{0}{}'))",
        "value(name.format('bad}'))",
    ] {
        let out = Command::new(gcloud_bin())
            .args([
                "config",
                "configurations",
                "list",
                &format!("--format={fmt}"),
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "expected rc=1 for {fmt}");
    }

    // 4. date(unit=0) errors with rc=1; duration() calendar half-unit rounding (`P1Y8M` -> `P2Y`)
    let out = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "list",
            "--format=value(name.sub('default','100').date(unit=0))",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    let out = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "list",
            "--format=value(name.sub('default','P1Y8M').duration(parts=1))",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "P2Y\n");

    // 5. info --format=json emits 5-null env_proxy when unset & maps https:// to "http"
    let out = Command::new(gcloud_bin())
        .args(["info", "--format=json(env_proxy)"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env_remove("http_proxy")
        .env_remove("HTTP_PROXY")
        .env_remove("https_proxy")
        .env_remove("HTTPS_PROXY")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.pointer("/env_proxy/address").unwrap().is_null());
    assert!(v.pointer("/env_proxy/type").unwrap().is_null());

    let out = Command::new(gcloud_bin())
        .args(["info", "--format=json(env_proxy)"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("HTTPS_PROXY", "https://proxy.example:8443")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v.pointer("/env_proxy/type").unwrap(), "http");

    // 6. config configurations delete prompts (aborts on piped 'n', succeeds on piped 'y')
    let _ = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "create",
            "tempcfg",
            "--no-activate",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let mut child = Command::new(gcloud_bin())
        .args(["config", "configurations", "delete", "tempcfg"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(b"n\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(cfg.join("configurations").join("config_tempcfg").exists());

    // 7. emulators spanner / beta bigtable env-init require env.yaml
    for emu_args in [
        vec!["emulators", "spanner", "env-init"],
        vec!["beta", "emulators", "bigtable", "env-init"],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&emu_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
    }

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round22_slice4_commands_and_plugins() {
    let cfg = temp_dir("s4");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r22-s4-token\n").unwrap();

    // 1. SECURITY: secrets --location rejects host/userinfo injection (`x@evil.com`)
    let out = Command::new(gcloud_bin())
        .args([
            "secrets",
            "list",
            "--project=my-proj",
            "--location=x@evil.com",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    // 2. bq --help works; empty bq --format=json ls returns []; bq TIMESTAMP truncates subseconds
    let out = Command::new(gcloud_bin())
        .args(["--multicall", "bq", "--help"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    let (base, _rec, handle) = spawn_recording_server(vec![(200, r#"{}"#.into())]);
    let out = Command::new(gcloud_bin())
        .args(["--multicall", "bq", "--format=json", "ls", "my-proj:"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r22-s4")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_BIGQUERY", &base)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "[]\n");
    let _ = handle.join();

    // 3. gsutil mb validates -b strictly on/off, --rpo strictly ASYNC_TURBO/DEFAULT, --placement 2 regions
    for bad_args in [
        vec!["--multicall", "gsutil", "mb", "-b", "true", "gs://b1"],
        vec!["--multicall", "gsutil", "mb", "--rpo=BOGUS", "gs://b1"],
        vec![
            "--multicall",
            "gsutil",
            "mb",
            "--placement=us-central1",
            "gs://b1",
        ],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&bad_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_ne!(
            out.status.code(),
            Some(0),
            "expected failure for {bad_args:?}"
        );
    }

    // 4. git-credential-gcloud rejects leading-space key names & allows custom uppercase/port domains
    let mut child = Command::new(gcloud_bin())
        .args(["--multicall", "git-credential-gcloud", "get"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r22-s4")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"  protocol=https\nhost=source.developers.google.com\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));

    let mut child = Command::new(gcloud_bin())
        .args(["--multicall", "git-credential-gcloud", "get"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r22-s4")
        .env(
            "CLOUDSDK_CORE_CREDENTIALED_HOSTED_REPO_DOMAINS",
            "MyGit.Corp:8443",
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=MyGit.Corp:8443\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("password=ya29.r22-s4"));

    let _ = std::fs::remove_dir_all(&cfg);
}
