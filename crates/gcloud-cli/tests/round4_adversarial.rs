//! Round-4 adversarial security, SSRF, storage safety, SQLite read-only,
//! HTTP secret redaction, and companion plugin regression tests.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

fn gcloud_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn spawn_multi_http(
    responses: Vec<(&'static str, &'static str, Vec<u8>)>,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut reqs = Vec::new();
        for (status, ct, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 4096];
            let n = stream.read(&mut req_buf).unwrap_or(0);
            reqs.push(String::from_utf8_lossy(&req_buf[..n]).to_string());
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
        reqs
    });
    (format!("http://127.0.0.1:{}/", addr.port()), handle)
}

#[test]
fn test_ssrf_region_injection_rejected_on_run_and_ai() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.test").unwrap();

    for args in [
        vec![
            "run",
            "services",
            "list",
            "--project=p",
            "--region=evil.com#",
        ],
        vec![
            "run",
            "services",
            "describe",
            "svc",
            "--project=p",
            "--region=us-central1@evil.com",
        ],
        vec![
            "ai",
            "models",
            "list",
            "--project=p",
            "--region=attacker.com/x?",
        ],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&args)
            .env("CLOUDSDK_CONFIG", tmp.path())
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 SSRF rejection for {:?}, got stderr: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn test_docker_and_git_credential_helpers_block_userinfo_and_cleartext_smuggling() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.secret-cred-token").unwrap();

    // 1) docker-credential-gcloud must reject @-userinfo smuggling and http://
    for payload in [
        "https://gcr.io@evil.com\n",
        "http://us-docker.pkg.dev\n",
        "https://user:pass@gcr.io\n",
    ] {
        let mut child = Command::new(gcloud_bin())
            .args(["--multicall", "docker-credential-gcloud", "get"])
            .env("CLOUDSDK_CONFIG", tmp.path())
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_ne!(
            out.status.code(),
            Some(0),
            "docker-credential-gcloud must reject {payload:?}"
        );
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("ya29.secret-cred-token"),
            "token leaked for {payload:?}"
        );
    }

    // 2) git-credential-gcloud must fail closed when protocol= is omitted or host contains @
    for payload in [
        "host=source.developers.google.com\n\n",
        "protocol=https\nhost=source.developers.google.com@evil.com\n\n",
        "url=http://source.developers.google.com/p/proj\n\n",
    ] {
        let mut child = Command::new(gcloud_bin())
            .args(["--multicall", "git-credential-gcloud", "get"])
            .env("CLOUDSDK_CONFIG", tmp.path())
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("ya29.secret-cred-token"),
            "git-credential-gcloud leaked token for {payload:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[test]
fn test_storage_rm_recursive_never_deletes_sibling_prefix_and_blocks_bare_bucket_rm() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.test").unwrap();

    // 1) Bare `storage rm gs://my-bucket` without -r must fail with exit 1 (never DELETE bucket!)
    let out_bare = Command::new(gcloud_bin())
        .args(["storage", "rm", "gs://my-bucket"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .output()
        .unwrap();
    assert_eq!(out_bare.status.code(), Some(1));

    // 2) `storage rm -r gs://my-bucket/dir` must delete `dir/a.txt` and NOT `dir2/keep.txt`!
    let list_body = serde_json::json!({
        "items": [
            {"name": "dir/a.txt"},
            {"name": "dir2/keep.txt"}
        ]
    })
    .to_string()
    .into_bytes();
    let (base_url, handle) = spawn_multi_http(vec![
        ("200 OK", "application/json", list_body),
        ("204 No Content", "application/json", vec![]),
    ]);
    let out = Command::new(gcloud_bin())
        .args(["storage", "rm", "-r", "gs://my-bucket/dir"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base_url)
        .output()
        .unwrap();
    let reqs = handle.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        reqs.len(),
        2,
        "must issue 1 LIST + 1 DELETE (NOT 2 DELETEs!)"
    );
    assert!(
        reqs[1].contains("DELETE") && reqs[1].contains("dir%2Fa.txt"),
        "expected DELETE for dir/a.txt, got: {}",
        reqs[1]
    );
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("dir2/keep.txt"),
        "sibling prefix dir2/keep.txt must NOT be deleted!"
    );
}

#[test]
fn test_emulators_env_init_shell_quotes_host_port() {
    let data_dir = std::env::temp_dir().join(format!("gcloud_rs_r4_emu_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&data_dir);
    std::fs::write(
        data_dir.join("env.yaml"),
        "PUBSUB_EMULATOR_HOST: 'localhost:8085;echo PWNED'\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .args([
            "beta",
            "emulators",
            "pubsub",
            "env-init",
            &format!("--data-dir={}", data_dir.display()),
        ])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&data_dir);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("export PUBSUB_EMULATOR_HOST='localhost:8085;echo PWNED'"),
        "expected single-quoted shell export, got: {stdout}"
    );
}

#[test]
fn test_log_http_redacts_oidc_token_and_query_key_secrets() {
    let redacted_body = gcloud_http::redact_body_secrets(
        r#"{"token":"eyJhbGciOiJSUzI1NiJ9.secret","privateKeyData":"LS0tLS1CRUdJTi0t","nested":{"client_secret":"s3cr3t","ok":"visible"}}"#,
    );
    assert!(!redacted_body.contains("eyJhbGciOiJSUzI1NiJ9.secret"));
    assert!(!redacted_body.contains("LS0tLS1CRUdJTi0t"));
    assert!(!redacted_body.contains("s3cr3t"));
    assert!(redacted_body.contains("visible"));

    let redacted_url = gcloud_http::redact_url_secrets(
        "https://user:pass@example.googleapis.com/v1/items?key=AIzaSecretKey&alt=json&access_token=ya29.leak",
    );
    assert!(!redacted_url.contains("AIzaSecretKey"));
    assert!(!redacted_url.contains("ya29.leak"));
    assert!(!redacted_url.contains("pass"));
    assert!(redacted_url.contains("alt=json"));
}

#[test]
fn test_sqlite_auth_reads_work_on_readonly_config_dir() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("ro-gcloud");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let cred_db = cfg_dir.join("credentials.db");
        let conn = rusqlite::Connection::open(&cred_db).unwrap();
        conn.execute(
            "CREATE TABLE credentials (account_id TEXT PRIMARY KEY, value BLOB)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO credentials (account_id, value) VALUES ('ro@example.com', '{}')",
            [],
        )
        .unwrap();
        drop(conn);
        // Make both DB file and parent directory strictly read-only (0o444 / 0o555)
        std::fs::set_permissions(&cred_db, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::set_permissions(&cfg_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let out = Command::new(gcloud_bin())
            .args(["auth", "list", "--format=json"])
            .env("CLOUDSDK_CONFIG", &cfg_dir)
            .output()
            .unwrap();

        // Restore perms before assertions so tempdir cleanup always succeeds
        let _ = std::fs::set_permissions(&cfg_dir, std::fs::Permissions::from_mode(0o755));
        let _ = std::fs::set_permissions(&cred_db, std::fs::Permissions::from_mode(0o644));

        assert_eq!(
            out.status.code(),
            Some(0),
            "auth list must succeed on read-only mount, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("ro@example.com"),
            "stdout: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[test]
fn test_bq_mk_requires_dataset_and_gke_auth_rejects_invalid_bool() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_path = tmp.path().join("tok.txt");
    std::fs::write(&tok_path, "ya29.test").unwrap();

    // bq mk without dataset arg must fail with exit 1 (upstream absl.flags/appcommands never creates "dataset"!)
    let bq_out = Command::new(gcloud_bin())
        .args(["--multicall", "bq", "--project_id=demo-proj", "mk"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_path)
        .output()
        .unwrap();
    assert_eq!(bq_out.status.code(), Some(1));

    // gke-gcloud-auth-plugin rejects invalid boolean
    let gke_out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "gke-gcloud-auth-plugin",
            "--use_application_default_credentials=bogus",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(gke_out.status.code(), Some(2));
}

#[test]
fn test_config_set_rejects_ini_newline_injection_and_cloudsdk_noise_not_leaked() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(gcloud_bin())
        .args([
            "config",
            "set",
            "core/project",
            "good\n[auth]\ndisable_credentials = true",
        ])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "newline injection in config set must fail!"
    );

    let out2 = Command::new(gcloud_bin())
        .args(["config", "list"])
        .env("CLOUDSDK_CONFIG", tmp.path())
        .env("CLOUDSDK_PYTHON_SITEPACKAGES", "1")
        .env("CLOUDSDK_ROOT_DIR", "/tmp/fake")
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out2.stdout);
    assert!(
        !stdout.contains("sitepackages"),
        "leaked CLOUDSDK_PYTHON_SITEPACKAGES: {stdout}"
    );
    assert!(
        !stdout.contains("root_dir"),
        "leaked CLOUDSDK_ROOT_DIR: {stdout}"
    );
}
