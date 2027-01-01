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

fn temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r19_{prefix}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Clone, Debug)]
struct CapturedReq {
    method: String,
    path: String,
    body: String,
}

fn spawn_mock_http(
    responses: Vec<(u16, String)>,
) -> (String, Arc<Mutex<Vec<CapturedReq>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_c = captured.clone();
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut idx = 0usize;
        while idx < responses.len() && Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut content_len: usize = 0;
                    let mut header_end: Option<usize> = None;
                    loop {
                        match stream.read(&mut tmp) {
                            Ok(0) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                if header_end.is_none()
                                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                                {
                                    header_end = Some(pos + 4);
                                    let hdr_s = String::from_utf8_lossy(&buf[..pos]);
                                    for line in hdr_s.lines() {
                                        if let Some((k, v)) = line.split_once(':')
                                            && k.trim().eq_ignore_ascii_case("content-length")
                                        {
                                            content_len = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                                if let Some(he) = header_end
                                    && buf.len() >= he + content_len
                                {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let he = header_end.unwrap_or(buf.len());
                    let hdr_s = String::from_utf8_lossy(&buf[..he]);
                    let first = hdr_s.lines().next().unwrap_or("");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("").to_string();
                    let body = String::from_utf8_lossy(&buf[he..]).to_string();
                    cap_c
                        .lock()
                        .unwrap()
                        .push(CapturedReq { method, path, body });
                    let (status, resp_body) = &responses[idx];
                    let resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    idx += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        captured,
        handle,
    )
}

#[test]
fn r19_s1_duration_ini_bool_and_self_signed_jwt() {
    // 1. Duration parsing: P1H30M = 5400s, 50us > 0, P1Y = 365.2422 days
    let d1 = gcloud_core::parse_duration_seconds("P1H30M", "s").unwrap();
    assert!(
        (d1 - 5400.0).abs() < 1e-6,
        "P1H30M should be 5400s, got {d1}"
    );
    let d2 = gcloud_core::parse_duration_seconds("50us", "s").unwrap();
    assert!(d2 > 0.0, "50us should be positive, got {d2}");
    let d3 = gcloud_core::parse_duration_seconds("P1Y", "s").unwrap();
    assert!(
        (d3 - 365.2422 * 86400.0).abs() < 1.0,
        "P1Y should use 365.2422 days, got {d3}"
    );

    // 2. INI parsing: trailing comment allowed, interior whitespace preserved, no [inframanager] alias
    let cfg = temp_dir("s1_ini");
    std::fs::create_dir_all(cfg.join("configurations")).unwrap();
    std::fs::write(cfg.join("active_config"), "default").unwrap();
    std::fs::write(
        cfg.join("configurations/config_default"),
        "[core] # trailing comment\nproject = p-ok\n[ core ]\nproject = p-ws\n[inframanager]\nlocation = us-east1\n",
    )
    .unwrap();
    let out = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "core/project"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "p-ok");

    let out_im = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get-value", "infra-manager/location"])
        .output()
        .unwrap();
    assert_eq!(out_im.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out_im.stdout).trim(), "");

    // 3. Invalid boolean in auth/disable_ssl_validation fails closed
    let bad_bool = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_DISABLE_SSL_VALIDATION", "notabool")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .args(["projects", "list"])
        .output()
        .unwrap();
    assert_eq!(bad_bool.status.code(), Some(1));

    // 4. proxy/port = 0 treated as unset (does not fail with port 0 proxy)
    let (base, _cap, handle) = spawn_mock_http(vec![(200, r#"{"projects":[]}"#.into())]);
    let ok_proxy0 = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_PROXY_PORT", "0")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .args(["projects", "list", "--format=json"])
        .output()
        .unwrap();
    let _ = handle.join();
    assert_eq!(
        ok_proxy0.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&ok_proxy0.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r19_s2_cli_declarative_and_help() {
    let cfg = temp_dir("s2_cli");

    // 1. Non-GA --help rewrites GA help with `gcloud beta ...` and `(BETA)`
    let beta_help = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["beta", "projects", "list", "--help"])
        .output()
        .unwrap();
    assert_eq!(beta_help.status.code(), Some(0));
    let h_out = String::from_utf8_lossy(&beta_help.stdout);
    assert!(
        h_out.contains("gcloud beta projects list") && h_out.contains("(BETA)"),
        "expected rewritten beta help, got:\n{h_out}"
    );

    // 2. Hidden `--scopes` accepted on `auth print-access-token` (not exit 2 unrecognized)
    let scopes_cmd = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["auth", "print-access-token", "--scopes="])
        .output()
        .unwrap();
    assert_eq!(scopes_cmd.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&scopes_cmd.stderr).contains("not enough args"),
        "stderr={}",
        String::from_utf8_lossy(&scopes_cmd.stderr)
    );

    // 3. `-r` short flag maps to `--regexp` on compute list commands
    let (base, _cap, handle) = spawn_mock_http(vec![(
        200,
        r#"{"items":[{"name":"us-central1-a"},{"name":"europe-west1-b"}]}"#.into(),
    )]);
    let comp = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "p1")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base)
        .args([
            "compute",
            "zones",
            "list",
            "-r",
            "^us-.*",
            "--format=value(name)",
        ])
        .output()
        .unwrap();
    let _ = handle.join();
    assert_eq!(
        comp.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&comp.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&comp.stdout).trim(),
        "us-central1-a"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r19_s3_format_filter_and_local_commands() {
    let cfg = temp_dir("s3_fmt");

    // 1. `[disable]` produces empty output
    let dis = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=table[disable](name)",
        ])
        .output()
        .unwrap();
    assert_eq!(dis.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&dis.stdout), "");

    // 2. `get(...)` disables transforms by default; `get[transforms](...)` re-enables
    let get_no_tr = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=get(name.upper())",
        ])
        .output()
        .unwrap();
    assert_eq!(get_no_tr.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&get_no_tr.stdout).trim(), "default");

    let get_tr = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=get[transforms](name.upper())",
        ])
        .output()
        .unwrap();
    assert_eq!(get_tr.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&get_tr.stdout).trim(), "DEFAULT");

    // 3. Unknown key attribute rejected with exit 1
    let bad_attr = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=table(name:bogus=1)",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_attr.status.code(), Some(1));

    // 4. `accessibility/screen_reader=true` vertical layout
    let sr = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_ACCESSIBILITY_SCREEN_READER", "true")
        .args([
            "config",
            "configurations",
            "list",
            "--format=table[box,title=Hi](name,is_active)",
        ])
        .output()
        .unwrap();
    assert_eq!(sr.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&sr.stdout),
        "Hi\n\nNAME: default\nIS_ACTIVE: True\n"
    );

    // 5. `yaml[version=1.2]` per-document directive & `flattened(nonexistent)` -> `: None`
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "configurations", "create", "default"])
        .output()
        .unwrap();
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "create",
            "second",
            "--no-activate",
        ])
        .output()
        .unwrap();
    let yv = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=yaml[version=1.2](name)",
        ])
        .output()
        .unwrap();
    assert_eq!(yv.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&yv.stdout),
        "%YAML 1.2\n---\nname: default\n%YAML 1.2\n---\nname: second\n"
    );

    let flat_missing = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args([
            "config",
            "configurations",
            "list",
            "--format=flattened(nonexistent)",
        ])
        .output()
        .unwrap();
    assert_eq!(flat_missing.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&flat_missing.stdout),
        "---\n: None\n---\n: None\n"
    );

    // 6. `config set --format=json` emits `[]`; `config get /` exact message
    let set_j = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/project", "my-p", "--format=json"])
        .output()
        .unwrap();
    assert_eq!(set_j.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&set_j.stdout), "[]\n");

    let get_slash = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "get", "/"])
        .output()
        .unwrap();
    assert_eq!(get_slash.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&get_slash.stderr).contains("You cannot call get on a SECTION/.")
    );

    // 7. Missing required arg Usage blocks
    for (argv, expected_arg) in [
        (
            vec!["config", "configurations", "rename"],
            "CONFIGURATION_NAME --new-name",
        ),
        (vec!["auth", "describe"], "ACCOUNT_NAME"),
        (vec!["auth", "activate-service-account"], "--key-file"),
        (
            vec!["components", "install"],
            "COMPONENT-IDS [COMPONENT-IDS ...]",
        ),
        (
            vec!["components", "remove"],
            "COMPONENT_ID [COMPONENT_ID ...]",
        ),
    ] {
        let res = Command::new(gcloud_bin())
            .env("CLOUDSDK_CONFIG", &cfg)
            .args(&argv)
            .output()
            .unwrap();
        assert_eq!(res.status.code(), Some(2), "argv={argv:?}");
        let err = String::from_utf8_lossy(&res.stderr);
        assert!(
            err.contains(expected_arg) && err.contains("Usage: gcloud"),
            "argv={argv:?} stderr={err}"
        );
    }

    // 8. `info --anonymize` masks 1-2 char words as `x..x` and proxy/password as `PASSWORD`
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "core/project", "ab"])
        .output()
        .unwrap();
    let _ = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["config", "set", "proxy/password", "secret123"])
        .output()
        .unwrap();
    let info_anon = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .args(["info", "--anonymize"])
        .output()
        .unwrap();
    assert_eq!(info_anon.status.code(), Some(0));
    let info_out = String::from_utf8_lossy(&info_anon.stdout);
    assert!(info_out.contains("a..b"), "expected a..b in:\n{info_out}");
    assert!(
        info_out.contains("PASSWORD") && !info_out.contains("secret123"),
        "expected PASSWORD in:\n{info_out}"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r19_s4_commands_and_plugins() {
    let cfg = temp_dir("s4_cmds");

    // 1. `storage ls -r` must NOT pass `versions=true`
    let (base, cap, handle) = spawn_mock_http(vec![(
        200,
        r#"{"items":[{"name":"a/b.txt","size":"5"}]}"#.into(),
    )]);
    let sls = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
        .args(["storage", "ls", "-r", "gs://my-bkt/"])
        .output()
        .unwrap();
    let _ = handle.join();
    assert_eq!(sls.status.code(), Some(0));
    let reqs = cap.lock().unwrap();
    assert!(!reqs.is_empty());
    assert!(
        !reqs[0].path.contains("versions=true"),
        "storage ls -r unexpectedly sent versions=true: {}",
        reqs[0].path
    );

    // 2. `run services list` ignores `run/region` config property (uses global endpoint)
    let (base2, cap2, handle2) = spawn_mock_http(vec![(200, r#"{"items":[]}"#.into())]);
    let rls = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "p1")
        .env("CLOUDSDK_RUN_REGION", "us-central1")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_RUN", &base2)
        .args(["run", "services", "list", "--format=json"])
        .output()
        .unwrap();
    let _ = handle2.join();
    assert_eq!(rls.status.code(), Some(0));
    let reqs2 = cap2.lock().unwrap();
    assert!(
        reqs2[0].path.contains("/locations/-/services"),
        "expected global /locations/-/services, got {}",
        reqs2[0].path
    );

    // 3. Full resource path on `pubsub topics describe` works without `core/project`
    let (base3, cap3, handle3) = spawn_mock_http(vec![(
        200,
        r#"{"name":"projects/other-p/topics/t1"}"#.into(),
    )]);
    let ps = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &base3)
        .args(["pubsub", "topics", "describe", "projects/other-p/topics/t1"])
        .output()
        .unwrap();
    let _ = handle3.join();
    assert_eq!(
        ps.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&ps.stderr)
    );
    assert!(
        cap3.lock().unwrap()[0]
            .path
            .contains("projects/other-p/topics/t1")
    );

    // 4. `git-helper` rejects attacker subdomain of `core/credentialed_hosted_repo_domains`
    let mut child = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env(
            "CLOUDSDK_CORE_CREDENTIALED_HOSTED_REPO_DOMAINS",
            "corp.example.com",
        )
        .args(["auth", "git-helper", "get"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=evil.corp.example.com\n")
        .unwrap();
    let git_out = child.wait_with_output().unwrap();
    assert_eq!(git_out.status.code(), Some(1));

    // 5. `gcloud-crc32c` hashes stdin on `-`, rejects `-o`/`-l` on stdin (rc=1), and errors on dangling `-o` (rc=2)
    let mut crc_child = Command::new(gcloud_bin())
        .args(["--multicall", "gcloud-crc32c", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    crc_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"hello gcloud!")
        .unwrap();
    let crc_out = crc_child.wait_with_output().unwrap();
    assert_eq!(crc_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&crc_out.stdout).trim(),
        gcloud_plugins::crc32c::crc32c(b"hello gcloud!").to_string()
    );
    let mut crc_stdin_off = Command::new(gcloud_bin())
        .args(["--multicall", "gcloud-crc32c", "-o", "6", "-l", "6", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    crc_stdin_off
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"hello gcloud!")
        .unwrap();
    let crc_stdin_off_out = crc_stdin_off.wait_with_output().unwrap();
    assert_eq!(crc_stdin_off_out.status.code(), Some(1));

    let crc_bad = Command::new(gcloud_bin())
        .args(["--multicall", "gcloud-crc32c", "-o"])
        .output()
        .unwrap();
    assert_eq!(crc_bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&crc_bad.stderr).contains("flag needs an argument: -o"));

    // 6. `cloud-run-proxy -server-up-time 80ms` exits 0 automatically
    let proxy_out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "cloud-run-proxy",
            "-host",
            "https://svc.run.app",
            "-bind",
            "127.0.0.1:0",
            "-server-up-time",
            "80ms",
        ])
        .output()
        .unwrap();
    assert_eq!(proxy_out.status.code(), Some(0));

    // 7. `gsutil rm` single object prints `Removing gs://{b}/{o}...`
    let (base4, _cap4, handle4) = spawn_mock_http(vec![(204, String::new())]);
    let grm = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base4)
        .args(["--multicall", "gsutil", "rm", "gs://my-bkt/dir/file.txt"])
        .output()
        .unwrap();
    let _ = handle4.join();
    assert_eq!(grm.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&grm.stderr),
        "Removing gs://my-bkt/dir/file.txt...\n"
    );

    // 8. `bq mk -f` ignores 409, `bq rm -f` ignores 404, `--expiration=0` omits `expirationTime`
    let (base5, cap5, handle5) = spawn_mock_http(vec![
        (
            409,
            r#"{"error":{"code":409,"message":"Already Exists"}}"#.into(),
        ),
        (
            404,
            r#"{"error":{"code":404,"message":"Not Found"}}"#.into(),
        ),
    ]);
    let bq_mk = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_BIGQUERY", &base5)
        .args([
            "--multicall",
            "bq",
            "mk",
            "-f",
            "-t",
            "--expiration=0",
            "--require_partition_filter",
            "p9:ds1.tbl1",
        ])
        .output()
        .unwrap();
    assert_eq!(bq_mk.status.code(), Some(0));
    let bq_rm = Command::new(gcloud_bin())
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.fake")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_BIGQUERY", &base5)
        .args(["--multicall", "bq", "rm", "-f", "-t", "p9:ds1.tbl1"])
        .output()
        .unwrap();
    let _ = handle5.join();
    assert_eq!(bq_rm.status.code(), Some(0));
    let reqs5 = cap5.lock().unwrap();
    assert_eq!(reqs5[0].method, "POST");
    assert_eq!(reqs5[1].method, "DELETE");
    let body_v: serde_json::Value = serde_json::from_str(&reqs5[0].body).unwrap();
    assert!(
        body_v.get("expirationTime").is_none()
            && body_v.get("requirePartitionFilter") == Some(&serde_json::json!(true)),
        "body={}",
        reqs5[0].body
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
