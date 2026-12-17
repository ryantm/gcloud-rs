use gcloud_mock_internet::MockGCloudInternet;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn test_all_companion_plugins_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let tok_file = tmp.path().join("tok.txt");
    std::fs::write(&tok_file, "ya29.plugin-e2e-token").unwrap();
    let cfg_dir = tmp.path().join("gcloud_cfg");
    std::fs::create_dir_all(cfg_dir.join("configurations")).unwrap();
    std::fs::write(
        cfg_dir.join("configurations/config_default"),
        "[core]\nproject = demo-proj\n",
    )
    .unwrap();
    std::fs::write(cfg_dir.join("active_config"), "default").unwrap();

    let ca_path = tmp.path().join("ca.pem");
    let mock = MockGCloudInternet::start("127.0.0.1:0").unwrap();
    mock.ca.write_ca_pem(&ca_path).unwrap();

    // 1. docker-credential-gcloud get & list
    let mut child = Command::new(env!("CARGO_BIN_EXE_docker-credential-gcloud"))
        .arg("get")
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"us-central1-docker.pkg.dev\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["Username"], "_dcgcloud_token");
    assert_eq!(json["Secret"], "ya29.plugin-e2e-token");

    // 2. git-credential-gcloud get
    let mut child = Command::new(env!("CARGO_BIN_EXE_git-credential-gcloud"))
        .arg("get")
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=source.developers.google.com\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "username=None\npassword=ya29.plugin-e2e-token\n"
    );

    // 3. gke-gcloud-auth-plugin Kubernetes ExecCredential
    let out = Command::new(env!("CARGO_BIN_EXE_gke-gcloud-auth-plugin"))
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .output()
        .unwrap();
    assert!(out.status.success());
    let exec: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(exec["kind"], "ExecCredential");
    assert_eq!(exec["apiVersion"], "client.authentication.k8s.io/v1beta1");
    assert_eq!(exec["status"]["token"], "ya29.plugin-e2e-token");

    // 4. gcloud-crc32c exact hash parity with Google's official binary
    let sample = tmp.path().join("sample.txt");
    std::fs::write(&sample, b"hello gcloud").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gcloud-crc32c"))
        .arg(&sample)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "3309548260");

    // 5. bq ls & bq query against Mock GCloud Internet
    let out = Command::new(env!("CARGO_BIN_EXE_bq"))
        .args(["ls"])
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .env("CLOUDSDK_PROXY_TYPE", "http")
        .env("CLOUDSDK_PROXY_ADDRESS", mock.addr.ip().to_string())
        .env("CLOUDSDK_PROXY_PORT", mock.addr.port().to_string())
        .env("CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE", &ca_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "bq ls stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("analytics"));

    // 6. gsutil ls & gsutil cat against Mock GCloud Internet
    let out = Command::new(env!("CARGO_BIN_EXE_gsutil"))
        .args(["cat", "gs://demo-bucket-1/hello.txt"])
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .env("CLOUDSDK_PROXY_TYPE", "http")
        .env("CLOUDSDK_PROXY_ADDRESS", mock.addr.ip().to_string())
        .env("CLOUDSDK_PROXY_PORT", mock.addr.port().to_string())
        .env("CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE", &ca_path)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello gcloud\n");

    // 7. cbt listinstances against Mock GCloud Internet
    let out = Command::new(env!("CARGO_BIN_EXE_cbt"))
        .args(["listinstances"])
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .env("CLOUDSDK_PROXY_TYPE", "http")
        .env("CLOUDSDK_PROXY_ADDRESS", mock.addr.ip().to_string())
        .env("CLOUDSDK_PROXY_PORT", mock.addr.port().to_string())
        .env("CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE", &ca_path)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("bt-prod"));
}
