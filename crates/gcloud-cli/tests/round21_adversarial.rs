use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn gcloud_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r21_{prefix}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn_recording_server(
    responses: Vec<(u16, String)>,
) -> (String, Arc<Mutex<Vec<String>>>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let mut idx = 0usize;
        while idx < responses.len() && std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = vec![0u8; 32768];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    rec_clone.lock().unwrap().push(raw);
                    let (status, body) = &responses[idx];
                    idx += 1;
                    let resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(_) => break,
            }
        }
    });
    (format!("http://127.0.0.1:{port}/"), recorded, handle)
}

#[test]
fn round21_slice1_core_auth_http() {
    let cfg = temp_dir("s1");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r21-test-token").unwrap();

    // 1. Dynamic storage/*_directory defaults use CLOUDSDK_CONFIG (not hardcoded /home/ryantm)
    let out = Command::new(gcloud_bin())
        .args(["config", "get-value", "storage/tracker_files_directory"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let got_dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(
        got_dir,
        cfg.join("surface_data/storage/tracker_files")
            .to_string_lossy()
    );

    // 2. ISO-8601 duration P1MT10S, P1Y2MT3H, T10S & whitespace rejection on non-integers
    assert!(gcloud_core::parse_duration_seconds("P1MT10S", "s").is_ok());
    assert!(gcloud_core::parse_duration_seconds("P1Y2MT3H", "s").is_ok());
    assert_eq!(
        gcloud_core::parse_duration_seconds("T10S", "s").unwrap(),
        10.0
    );
    assert_eq!(
        gcloud_core::parse_duration_seconds(" 10 ", "s").unwrap(),
        10.0
    );
    assert!(gcloud_core::parse_duration_seconds(" 10s", "s").is_err());
    assert!(gcloud_core::parse_duration_seconds("10s ", "s").is_err());

    // 3. Unknown INI sections/keys & [DEFAULT]-inherited unknown keys are filtered from config list
    let conf_dir = cfg.join("configurations");
    std::fs::create_dir_all(&conf_dir).unwrap();
    std::fs::write(
        conf_dir.join("config_default"),
        "[DEFAULT]\nbogus_default = leaked\n\n[core]\nproject = my-valid-proj\nunknown_key = nope\n\n[fake_section]\nfoo = bar\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["config", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let cfg_json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(cfg_json.get("fake_section").is_none());
    assert!(cfg_json.pointer("/core/unknown_key").is_none());
    assert!(cfg_json.pointer("/core/bogus_default").is_none());
    assert_eq!(
        cfg_json.pointer("/core/project").and_then(|v| v.as_str()),
        Some("my-valid-proj")
    );

    // 4. Invalid core/project fails locally with ProjectValidator error (rc=1)
    let out = Command::new(gcloud_bin())
        .args(["config", "get-value", "core/project"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "BAD_UPPER")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not the project name [BAD_UPPER]"), "{err}");

    // 5. context_aware/use_client_certificate=true fails closed before HTTP
    let out = Command::new(gcloud_bin())
        .args([
            "projects",
            "list",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CONTEXT_AWARE_USE_CLIENT_CERTIFICATE", "true")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Use of client certificate requires endpoint verification agent")
    );

    // 6. CLOUDSDK_CORE_DRY_RUN=1 blocks outbound HTTP and exits 0 cleanly
    let (base, recorded, handle) = spawn_recording_server(vec![]);
    let out = Command::new(gcloud_bin())
        .args([
            "projects",
            "list",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_DRY_RUN", "1")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(recorded.lock().unwrap().is_empty());
    let _ = handle.join();

    // 7. custom_ca_certs_file validated even when disable_ssl_validation=true
    let out = Command::new(gcloud_bin())
        .args([
            "projects",
            "list",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_DISABLE_SSL_VALIDATION", "true")
        .env("CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE", "relative/ca.pem")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("The provided path must exist."));

    // 8. proxy/type rejects whitespace-padded values like " http "
    let out = Command::new(gcloud_bin())
        .args([
            "projects",
            "list",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_PROXY_TYPE", " http ")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Invalid value for property [proxy/type]")
    );

    // 9. external_account rejects invalid credential_source.format.type and ambiguous credential_source
    let bad_ext = cfg.join("bad_ext.json");
    std::fs::write(
        &bad_ext,
        r#"{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","token_url":"https://sts.googleapis.com/v1/token","credential_source":{"file":"/tmp/a","url":"http://127.0.0.1/t"}}"#,
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "application-default", "print-access-token"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &bad_ext)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Ambiguous credential_source"));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round21_slice2_cli_declarative_compiler() {
    let cfg = temp_dir("s2");

    // 1. --help short-circuits before --verbosity validation (matching upstream Python gcloud rc=0)
    let out = Command::new(gcloud_bin())
        .args(["--verbosity=bogus", "--help"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    // 2. --format deferred on bare gcloud / help / topic (must NOT exit 1)
    let out = Command::new(gcloud_bin())
        .args(["help", "--format=bogusformat()"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    let out = Command::new(gcloud_bin())
        .args(["--format=bogusformat()"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    // 3. GROUP_LEVEL_FLAGS allowed after leaf subcommand on native commands
    let out = Command::new(gcloud_bin())
        .args([
            "run",
            "services",
            "list",
            "--platform=managed",
            "--project=my-valid-proj",
            "--verbosity=none",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_DRY_RUN", "1")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .output()
        .unwrap();
    // Should NOT fail with exit 2 unrecognized --platform
    assert_ne!(
        out.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 4. Short flags (-z on dns/container, -v on app instances list not hijacked as --version)
    let out = Command::new(gcloud_bin())
        .args([
            "dns",
            "record-sets",
            "list",
            "-z",
            "my-zone",
            "--project=my-valid-proj",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_DRY_RUN", "1")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.dummy")
        .output()
        .unwrap();
    assert_ne!(
        out.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 5. SET_IAM_POLICY validates non-object POLICY_FILE locally before auth
    let bad_pol = cfg.join("bad_policy.json");
    std::fs::write(&bad_pol, "[]").unwrap();
    let out = Command::new(gcloud_bin())
        .args([
            "pubsub",
            "topics",
            "set-iam-policy",
            "my-topic",
            bad_pol.to_str().unwrap(),
            "--project=my-valid-proj",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("must contain a YAML or JSON object"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 6. Zero-flag SynthesizedPython command rejects bogus flags with exit 2
    let out = Command::new(gcloud_bin())
        .args([
            "access-approval",
            "requests",
            "get",
            "projects/p/approvalRequests/r1",
            "--bogus-xyz",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unrecognized arguments"));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round21_slice3_format_and_local_cmds() {
    let cfg = temp_dir("s3");

    // 1. config get/set/unset reject empty property string ""
    for args in [
        vec!["config", "get-value", ""],
        vec!["config", "set", "", "val"],
        vec!["config", "unset", ""],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "args={args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("Must be in the form: [SECTION/]PROPERTY")
        );
    }

    // 2. gcloud info --anonymize scrubs env_proxy.username & env_proxy.password
    let out = Command::new(gcloud_bin())
        .args(["info", "--anonymize", "--format=json(env_proxy)"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("https_proxy", "http://alice:supersecret@proxy.example:8080")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let info_json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        info_json
            .pointer("/env_proxy/password")
            .and_then(|v| v.as_str()),
        Some("PASSWORD")
    );
    assert_ne!(
        info_json
            .pointer("/env_proxy/username")
            .and_then(|v| v.as_str()),
        Some("alice")
    );

    // 3. auth print-access-token --format=json emits {"token": ...} (NOT "id_token")
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r21-tok").unwrap();
    let out = Command::new(gcloud_bin())
        .args([
            "auth",
            "print-access-token",
            &format!("--access-token-file={}", tok_file.display()),
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let tok_json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        tok_json.get("token").and_then(|v| v.as_str()),
        Some("ya29.r21-tok")
    );
    assert!(tok_json.get("id_token").is_none());

    // 4. auth print-access-token --lifetime=0s does NOT require --impersonate-service-account
    let out = Command::new(gcloud_bin())
        .args([
            "auth",
            "print-access-token",
            "--lifetime=0s",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    // 5. auth application-default revoke requires --quiet in non-TTY and rejects unknown type
    let adc_path = cfg.join("application_default_credentials.json");
    std::fs::write(
        &adc_path,
        r#"{"type":"authorized_user","refresh_token":"r"}"#,
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args(["auth", "application-default", "revoke"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        adc_path.exists(),
        "ADC file must NOT be deleted without --quiet in non-TTY"
    );

    // 6. emulators pubsub env-init fails with NoEnvYamlError when env.yaml is missing
    let out = Command::new(gcloud_bin())
        .args(["beta", "emulators", "pubsub", "env-init"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unable to find env.yaml"));

    // 7. Format/Filter unit checks: container ord=false, mid-token quotes, natural flattened sort, !r, negative frac epoch
    let rec = serde_json::json!({"obj": {"a": 1}, "name": "alpha", "ts": -0.5, "tags": ["a0","a1","a2","a3","a4","a5","a6","a7","a8","a9","a10"]});
    assert!(!gcloud_format::filter::matches_filter(&rec, "obj>0"));
    assert!(gcloud_format::filter::matches_filter(
        &rec,
        r#"name=al"pha""#
    ));
    let opts = gcloud_format::DisplayOptions {
        format: Some("value(ts.date('%Y-%m-%dT%H:%M:%S.%3f', tz_default=UTC))".into()),
        ..Default::default()
    };
    assert_eq!(
        gcloud_format::format_single(&rec, &opts).trim(),
        "1969-12-31T23:59:59.500"
    );
    let fopts = gcloud_format::DisplayOptions {
        format: Some("flattened".into()),
        ..Default::default()
    };
    let flat = gcloud_format::format_single(&rec, &fopts);
    let pos2 = flat.find("tags[2]").unwrap();
    let pos10 = flat.find("tags[10]").unwrap();
    assert!(
        pos2 < pos10,
        "tags[2] must precede tags[10] in flattened:\n{flat}"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round21_slice4_commands_and_plugins() {
    let cfg = temp_dir("s4");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "ya29.r21-s4").unwrap();

    // 1. CRITICAL SECURITY: gsutil cp blocks `../` path traversal on GCS download into directory
    let dst_dir = cfg.join("downloads");
    std::fs::create_dir_all(&dst_dir).unwrap();
    let escaped_file = cfg.join("escaped.txt");
    let (base, _rec, handle) = spawn_recording_server(vec![
        (200, r#"{"items":[{"name":"../escaped.txt"}]}"#.to_string()),
        (200, "pwned".to_string()),
    ]);
    let out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "gsutil",
            "cp",
            "-r",
            "gs://my-bucket/",
            &format!("{}/", dst_dir.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r21-s4")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert!(
        !escaped_file.exists(),
        "path traversal wrote outside destination dir!"
    );
    let _ = handle.join();

    // 2. HIGH SECURITY: git-credential-gcloud rejects port-smuggled & uppercase hosts
    let mut child = Command::new(gcloud_bin())
        .args(["--multicall", "git-credential-gcloud", "get"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r21-s4")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=source.developers.google.com:8443\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.stdout.is_empty(), "port-smuggled host leaked creds!");

    // 3. storage buckets create serializes --default-encryption-key, --labels, --enable-autoclass
    let (base, recorded, handle) = spawn_recording_server(vec![(200, r#"{"name":"bkt1"}"#.into())]);
    let out = Command::new(gcloud_bin())
        .args([
            "storage",
            "buckets",
            "create",
            "gs://bkt1",
            "--project=my-valid-proj",
            "--default-encryption-key=projects/p/locations/l/keyRings/r/cryptoKeys/k",
            "--labels=env=prod",
            "--enable-autoclass",
            &format!("--access-token-file={}", tok_file.display()),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].contains("defaultKmsKeyName"));
    assert!(reqs[0].contains("autoclass"));
    assert!(
        reqs[0].contains("\"labels\"")
            && reqs[0].contains("\"env\"")
            && reqs[0].contains("\"prod\"")
    );
    let _ = handle.join();

    // 4. storage ls rejects mutually exclusive --long --json
    let out = Command::new(gcloud_bin())
        .args([
            "storage",
            "ls",
            "--long",
            "--json",
            "--project=my-valid-proj",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    // 5. beta pubsub subscriptions pull rejects both --limit and --max-messages
    let out = Command::new(gcloud_bin())
        .args([
            "beta",
            "pubsub",
            "subscriptions",
            "pull",
            "sub1",
            "--limit=2",
            "--max-messages=5",
            "--project=my-valid-proj",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("arguments not allowed simultaneously: --max-messages, --limit")
    );

    // 6. bq rejects unknown leading global flag with FATAL Flags parsing error
    let out = Command::new(gcloud_bin())
        .args(["--multicall", "bq", "--bogus_flag", "ls"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Unknown command line flag 'bogus_flag'")
    );

    // 7. bq show --schema rejects non-json format
    let out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "bq",
            "--format=csv",
            "show",
            "--schema",
            "my-proj:ds.tbl",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r21-s4")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Table schema output format must be json or prettyjson.")
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
