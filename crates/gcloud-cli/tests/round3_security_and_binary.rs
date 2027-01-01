//! Round-3 adversarial security, binary-safety, auth, HTTP, and plugin regression tests.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

fn gcloud_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

/// Minimal single-shot local HTTP server for testing binary downloads and SSRF rejection.
fn spawn_one_shot_http(
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut req_buf = [0u8; 4096];
        let n = stream.read(&mut req_buf).unwrap_or(0);
        let req_str = String::from_utf8_lossy(&req_buf[..n]).to_string();
        let resp_head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp_head.as_bytes());
        let _ = stream.write_all(&body);
        let _ = stream.flush();
        req_str
    });
    (format!("http://127.0.0.1:{}/", addr.port()), handle)
}

#[test]
fn test_storage_cat_and_gsutil_cat_preserve_raw_binary_bytes() {
    let raw_binary: Vec<u8> = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff, 0xfe, 0x80, 0x81, 0xc3, 0x28,
        0xde, 0xad, 0xbe, 0xef,
    ];
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.binary-test-token").unwrap();

    // 1) gcloud storage cat
    let (base_url, handle) =
        spawn_one_shot_http("200 OK", "application/octet-stream", raw_binary.clone());
    let out = Command::new(gcloud_bin())
        .args(["storage", "cat", "gs://my-bucket/image.png#42"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_url)
        .output()
        .unwrap();
    let req = handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "storage cat stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        out.stdout, raw_binary,
        "storage cat corrupted non-UTF-8 binary bytes!"
    );
    assert!(
        req.contains("generation=42"),
        "storage cat should forward #42 generation query param, got: {req}"
    );

    // 2) gsutil cat (invoked via multicall argv0)
    let gsutil_link = tmp.path().join("gsutil");
    #[cfg(unix)]
    std::os::unix::fs::symlink(gcloud_bin(), &gsutil_link).unwrap();
    let (base_url2, handle2) =
        spawn_one_shot_http("200 OK", "application/octet-stream", raw_binary.clone());
    let out2 = Command::new(&gsutil_link)
        .args(["cat", "gs://my-bucket/image.png"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_url2)
        .output()
        .unwrap();
    let _ = handle2.join().unwrap();
    assert_eq!(out2.status.code(), Some(0));
    assert_eq!(
        out2.stdout, raw_binary,
        "gsutil cat corrupted non-UTF-8 binary bytes!"
    );
}

#[test]
fn test_secrets_versions_access_preserves_raw_binary_bytes() {
    use base64::Engine;
    let raw_binary: Vec<u8> = vec![0x00, 0x01, 0xff, 0xfe, 0x80, 0x7f, 0xc0, 0xaf];
    let b64 = base64::engine::general_purpose::STANDARD.encode(&raw_binary);
    let resp_json =
        format!(r#"{{"name":"projects/p/secrets/s/versions/1","payload":{{"data":"{b64}"}}}}"#);
    let (base_url, handle) =
        spawn_one_shot_http("200 OK", "application/json", resp_json.into_bytes());
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.secret-test").unwrap();

    let out = Command::new(gcloud_bin())
        .args([
            "secrets",
            "versions",
            "access",
            "1",
            "--secret=my-bin-secret",
            "--project=demo-proj",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_SECRETMANAGER", &base_url)
        .output()
        .unwrap();
    let _ = handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "secrets access stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        out.stdout, raw_binary,
        "secrets versions access corrupted non-UTF-8 binary payload!"
    );
}

#[test]
fn test_git_credential_gcloud_rejects_cleartext_http() {
    let tmp = tempfile::tempdir().unwrap();
    let link = tmp.path().join("git-credential-gcloud.sh");
    #[cfg(unix)]
    std::os::unix::fs::symlink(gcloud_bin(), &link).unwrap();

    let mut child = Command::new(&link)
        .arg("get")
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.super-secret-token")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=http\nhost=source.developers.google.com\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("ya29.super-secret-token"),
        "git-credential-gcloud leaked token over cleartext http! stdout={stdout}"
    );
}

#[test]
fn test_crc32c_overflow_does_not_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("sample.bin");
    std::fs::write(&f, b"hello").unwrap();
    let link = tmp.path().join("gcloud-crc32c");
    #[cfg(unix)]
    std::os::unix::fs::symlink(gcloud_bin(), &link).unwrap();

    // i64::MAX does not overflow or panic
    let out = Command::new(&link)
        .args(["-o", "1", "-l", "9223372036854775807"])
        .arg(&f)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "gcloud-crc32c panicked or failed on large -l: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Values exceeding Go flag.Int64 (> i64::MAX) return exit 2 parse error
    let out_ovf = Command::new(&link)
        .args(["-o", "1", "-l", "18446744073709551615"])
        .arg(&f)
        .output()
        .unwrap();
    assert_eq!(out_ovf.status.code(), Some(2));
}

#[test]
fn test_auth_explicit_account_fails_closed_and_enforces_db_perms() {
    let tmp = tempfile::tempdir().unwrap();
    // Write a fake ADC file to verify explicit missing account NEVER falls back to ADC!
    let adc_path = tmp.path().join("adc.json");
    std::fs::write(
        &adc_path,
        r#"{"type":"authorized_user","client_id":"cid","client_secret":"csec","refresh_token":"rt"}"#,
    )
    .unwrap();

    // 1) Explicit missing account must fail closed (not fall back to ADC)
    let out = Command::new(gcloud_bin())
        .args([
            "auth",
            "print-access-token",
            "--account=missing-user@example.com",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("GOOGLE_APPLICATION_CREDENTIALS", &adc_path)
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE")
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("missing-user@example.com")
            || stderr.contains("do not have an active account"),
        "Expected explicit-account fail-closed error, got stderr: {stderr}"
    );

    // 2) Activate a service account key and verify credentials.db gets 0600 perms and evicts stale cached token
    let at_db = tmp.path().join("access_tokens.db");
    let conn = rusqlite::Connection::open(&at_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE access_tokens (
            account_id TEXT PRIMARY KEY,
            access_token TEXT,
            token_expiry TEXT,
            rapt_token TEXT,
            id_token TEXT
        );
        INSERT INTO access_tokens (account_id, access_token, token_expiry, rapt_token, id_token)
        VALUES ('alice@demo.iam.gserviceaccount.com', 'ya29.stale-token', '2099-01-01 00:00:00.000000', 'rapt-x', 'id-x');",
    )
    .unwrap();
    drop(conn);

    let pem_out = Command::new("openssl")
        .args([
            "genpkey",
            "-algorithm",
            "RSA",
            "-pkeyopt",
            "rsa_keygen_bits:2048",
        ])
        .output()
        .expect("openssl must be available to generate ephemeral test RSA key");
    assert!(pem_out.status.success(), "openssl genpkey failed");
    let pem_str = String::from_utf8(pem_out.stdout).unwrap();
    let sa_key = tmp.path().join("sa.json");
    let sa_doc = serde_json::json!({
        "type": "service_account",
        "project_id": "demo-proj",
        "private_key_id": "key1",
        "private_key": pem_str,
        "client_email": "alice@demo.iam.gserviceaccount.com",
        "client_id": "12345",
        "token_uri": "https://oauth2.googleapis.com/token"
    });
    std::fs::write(&sa_key, serde_json::to_string_pretty(&sa_doc).unwrap()).unwrap();
    let act = Command::new(gcloud_bin())
        .args([
            "auth",
            "activate-service-account",
            "--key-file",
            sa_key.to_str().unwrap(),
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_SERVICE_ACCOUNT_USE_SELF_SIGNED_JWT", "true")
        .output()
        .unwrap();
    assert_eq!(
        act.status.code(),
        Some(0),
        "activate-service-account stderr: {}",
        String::from_utf8_lossy(&act.stderr)
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(tmp.path().join("credentials.db"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "credentials.db must have 0600 permissions");
    }

    // Verify stale cached token for alice was evicted when key was rotated/activated
    let conn = rusqlite::Connection::open(&at_db).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM access_tokens WHERE account_id = 'alice@demo.iam.gserviceaccount.com'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        count, 0,
        "stale cached token must be evicted on activate-service-account"
    );
}

#[test]
fn test_cloudsdk_auth_access_token_never_leaked_in_config_list() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(gcloud_bin())
        .args(["config", "list"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.DO_NOT_LEAK_THIS_SECRET")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("DO_NOT_LEAK_THIS_SECRET"),
        "CLOUDSDK_AUTH_ACCESS_TOKEN leaked into `config list`! stdout={stdout}"
    );
}

#[test]
fn test_empty_cloudsdk_config_env_does_not_write_to_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let out = Command::new(gcloud_bin())
        .args(["config", "set", "core/project", "safe-proj"])
        .current_dir(tmp.path())
        .env("HOME", home.path())
        .env("CLOUDSDK_CONFIG", "")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        !tmp.path().join("configurations").exists(),
        "Empty CLOUDSDK_CONFIG wrote configurations/ into CWD!"
    );
    assert!(
        home.path()
            .join(".config/gcloud/configurations/config_default")
            .exists(),
        "Empty CLOUDSDK_CONFIG should fall back to $HOME/.config/gcloud"
    );
}

#[test]
fn test_configure_docker_refuses_corrupt_docker_config() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let docker_dir = home.path().join(".docker");
    std::fs::create_dir_all(&docker_dir).unwrap();
    let cfg_path = docker_dir.join("config.json");
    let corrupt = "{ not valid json !!!";
    std::fs::write(&cfg_path, corrupt).unwrap();

    let out = Command::new(gcloud_bin())
        .args(["auth", "configure-docker", "--quiet"])
        .env("HOME", home.path())
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_ne!(
        out.status.code(),
        Some(0),
        "configure-docker should refuse to overwrite unparseable ~/.docker/config.json"
    );
    assert_eq!(
        std::fs::read_to_string(&cfg_path).unwrap(),
        corrupt,
        "corrupt ~/.docker/config.json was overwritten!"
    );
}

#[test]
fn test_cloud_run_proxy_rejects_ssrf_authority_target() {
    let tmp = tempfile::tempdir().unwrap();
    let link = tmp.path().join("cloud-run-proxy");
    #[cfg(unix)]
    std::os::unix::fs::symlink(gcloud_bin(), &link).unwrap();

    // Grab a free non-ephemeral port (outside Linux's 32768-60999 ephemeral range)
    // so parallel `bind("127.0.0.1:0")` tests cannot race and steal the port.
    let mut port = 29421u16;
    while port < 30000 {
        if let Ok(probe) = TcpListener::bind(("127.0.0.1", port)) {
            drop(probe);
            break;
        }
        port += 1;
    }

    let mut proxy = Command::new(&link)
        .args(["-host=http://127.0.0.1:1", &format!("-port={port}")])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.proxy-secret")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    // Wait up to 2s for proxy to start listening
    let mut stream = None;
    for _ in 0..40 {
        if let Ok(s) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            stream = Some(s);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut s = stream.expect("cloud-run-proxy failed to start listening");
    s.set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    // Attempt SSRF by sending `@evil.example/` as the request-target
    s.write_all(b"GET @evil.example/steal HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut resp = [0u8; 512];
    let n = s.read(&mut resp).unwrap_or(0);
    let resp_str = String::from_utf8_lossy(&resp[..n]);
    let _ = proxy.kill();
    let _ = proxy.wait();
    assert!(
        resp_str.starts_with("HTTP/1.1 400"),
        "cloud-run-proxy must reject non-'/' request-target with 400 Bad Request, got: {resp_str:?}"
    );
}

#[test]
fn test_iam_sa_keys_create_writes_decoded_key_with_0600_perms() {
    let resp_json = r#"{
        "name": "projects/demo-proj/serviceAccounts/sa@demo-proj.iam.gserviceaccount.com/keys/deadbeef1234",
        "privateKeyType": "TYPE_GOOGLE_CREDENTIALS_FILE",
        "privateKeyData": "eyJ0eXBlIjoic2VydmljZV9hY2NvdW50In0="
    }"#;
    let (base_url, handle) =
        spawn_one_shot_http("200 OK", "application/json", resp_json.as_bytes().to_vec());
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.iam-key-test").unwrap();
    let out_key = tmp.path().join("sa-key.json");

    let out = Command::new(gcloud_bin())
        .args([
            "iam",
            "service-accounts",
            "keys",
            "create",
            out_key.to_str().unwrap(),
            "--iam-account=sa@demo-proj.iam.gserviceaccount.com",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAM", &base_url)
        .output()
        .unwrap();
    let _ = handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "keys create stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&out_key).unwrap(),
        r#"{"type":"service_account"}"#
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("created key [deadbeef1234] of type [json]"),
        "Unexpected stderr: {stderr}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&out_key).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "created SA key file must be 0600");
    }
}

#[test]
fn test_find_sdk_root_follows_nested_wrapper_scripts_and_properties() {
    let tmp = tempfile::tempdir().unwrap();
    // Simulate Nix-style `<pkg>/google-cloud-sdk/{properties,.install/alpha.snapshot.json}`
    // invoked via a two-hop shell wrapper in a separate `bin/` directory on PATH.
    let sdk_pkg = tmp.path().join("nix-google-cloud-sdk-594");
    let sdk_root = sdk_pkg.join("google-cloud-sdk");
    std::fs::create_dir_all(sdk_root.join("bin")).unwrap();
    std::fs::create_dir_all(sdk_root.join(".install")).unwrap();
    std::fs::write(
        sdk_root.join("properties"),
        "[component_manager]\ndisable_update_check = true\n[core]\ndisable_usage_reporting = True\n",
    )
    .unwrap();
    std::fs::write(
        sdk_root.join(".install/alpha.snapshot.json"),
        r#"{"components":[{"id":"alpha","is_hidden":false,"version":{"version_string":"2026.11.13"}}]}"#,
    )
    .unwrap();
    std::fs::write(sdk_root.join("bin/gcloud"), "#!/bin/sh\nexit 0\n").unwrap();

    let pkg_bin = sdk_pkg.join("bin");
    std::fs::create_dir_all(&pkg_bin).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(sdk_root.join("bin/gcloud"), pkg_bin.join("gcloud")).unwrap();

    let wrapper_dir = tmp.path().join("wrapper-bin");
    std::fs::create_dir_all(&wrapper_dir).unwrap();
    let wrapper_gcloud = wrapper_dir.join("gcloud");
    std::fs::write(
        &wrapper_gcloud,
        format!(
            "#!/bin/sh\nexec \"{}\" \"$@\"\n",
            pkg_bin.join("gcloud").display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapper_gcloud, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let cfg_dir = tmp.path().join("cfg");
    let out_cfg = Command::new(gcloud_bin())
        .args(["config", "list"])
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("PATH", &wrapper_dir)
        .env_remove("GCLOUD_SDK_ROOT")
        .output()
        .unwrap();
    assert_eq!(out_cfg.status.code(), Some(0));
    let cfg_stdout = String::from_utf8_lossy(&out_cfg.stdout);
    assert!(
        cfg_stdout.contains("disable_update_check = true")
            && cfg_stdout.contains("disable_usage_reporting = True"),
        "config list missed installation properties via wrapper script! stdout={cfg_stdout}"
    );

    let out_ver = Command::new(gcloud_bin())
        .args(["version"])
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("PATH", &wrapper_dir)
        .env_remove("GCLOUD_SDK_ROOT")
        .env_remove("GCLOUD_RS_COMPONENT_VERSIONS")
        .output()
        .unwrap();
    assert_eq!(out_ver.status.code(), Some(0));
    let ver_stdout = String::from_utf8_lossy(&out_ver.stdout);
    assert!(
        ver_stdout.contains("alpha 2026.11.13"),
        "version missed installed component via wrapper script! stdout={ver_stdout}"
    );
}
