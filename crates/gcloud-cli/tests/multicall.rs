use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn test_multicall_single_binary_dispatches_all_plugins_via_symlinks() {
    let gcloud_bin = env!("CARGO_BIN_EXE_gcloud");
    let tmp = tempfile::tempdir().unwrap();
    let bin_dir = tmp.path().join("bin");
    let cfg_dir = tmp.path().join("cfg");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let tok_file = cfg_dir.join("tok");
    std::fs::write(&tok_file, "ya29.multicall-test-token").unwrap();

    // 1. Install all 10 multicall symlinks using `gcloud components install-links --dir=...`
    let install = Command::new(gcloud_bin)
        .args(["components", "install-links", "--dir"])
        .arg(&bin_dir)
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "install-links failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );

    // 2. Verify `--list-applets` lists all 10 applets
    let list = Command::new(gcloud_bin)
        .arg("--list-applets")
        .output()
        .unwrap();
    assert!(list.status.success());
    let listed = String::from_utf8_lossy(&list.stdout);
    for applet in gcloud_plugins::MULTICALL_APPLETS {
        assert!(listed.contains(applet), "missing applet {applet}");
        assert!(bin_dir.join(applet).exists(), "missing symlink {applet}");
    }

    // 3. Test symlink dispatch: gcloud-crc32c
    let crc = Command::new(bin_dir.join("gcloud-crc32c"))
        .args(["-d", "123456789"])
        .output()
        .unwrap();
    assert!(crc.status.success());
    assert_eq!(String::from_utf8_lossy(&crc.stdout).trim(), "3808858755");

    // 4. Test explicit `--multicall` dispatch without symlink
    let crc_explicit = Command::new(gcloud_bin)
        .args(["--multicall", "gcloud-crc32c", "-d", "123456789"])
        .output()
        .unwrap();
    assert!(crc_explicit.status.success());
    assert_eq!(
        String::from_utf8_lossy(&crc_explicit.stdout).trim(),
        "3808858755"
    );

    // 5. Test symlink dispatch: gke-gcloud-auth-plugin
    let gke = Command::new(bin_dir.join("gke-gcloud-auth-plugin"))
        .env("CLOUDSDK_CONFIG", &cfg_dir)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
        .output()
        .unwrap();
    assert!(gke.status.success());
    let gke_out = String::from_utf8_lossy(&gke.stdout);
    assert!(gke_out.contains("ExecCredential"));
    assert!(gke_out.contains("ya29.multicall-test-token"));

    // 6. Test symlink dispatch: docker-credential-gcloud & docker-credential-gcr
    for bin in ["docker-credential-gcloud", "docker-credential-gcr"] {
        let mut child = Command::new(bin_dir.join(bin))
            .arg("get")
            .env("CLOUDSDK_CONFIG", &cfg_dir)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"us-central1-docker.pkg.dev\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("ya29.multicall-test-token"));
    }

    // 7. Test symlink dispatch: git-credential-gcloud & git-credential-gcloud.sh
    for bin in ["git-credential-gcloud", "git-credential-gcloud.sh"] {
        let mut child = Command::new(bin_dir.join(bin))
            .arg("get")
            .env("CLOUDSDK_CONFIG", &cfg_dir)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", &tok_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"protocol=https\nhost=source.developers.google.com\n\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("password=ya29.multicall-test-token")
        );
    }

    // 8. Test symlink dispatch: bq, gsutil, cbt, cloud-run-proxy version/help
    let bq_ver = Command::new(bin_dir.join("bq"))
        .arg("version")
        .output()
        .unwrap();
    assert!(bq_ver.status.success());
    assert_eq!(
        String::from_utf8_lossy(&bq_ver.stdout),
        "This is BigQuery CLI 2.1.42\n"
    );

    let gsutil_ver = Command::new(bin_dir.join("gsutil"))
        .arg("version")
        .output()
        .unwrap();
    assert!(gsutil_ver.status.success());
    assert_eq!(
        String::from_utf8_lossy(&gsutil_ver.stdout),
        "gsutil version: 5.38\n"
    );

    for (bin, arg) in [("cbt", "version"), ("cloud-run-proxy", "-help")] {
        let out = Command::new(bin_dir.join(bin)).arg(arg).output().unwrap();
        assert!(
            out.status.success(),
            "multicall {bin} {arg} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
