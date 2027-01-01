use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn gcloud_bin() -> &'static str {
    env!("CARGO_BIN_EXE_gcloud-rs")
}

fn new_tmp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r25_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type MockResp = (u16, String, String);
type RecordedReqs = Arc<Mutex<Vec<(String, String, String, String)>>>;

fn start_mock_http<F>(
    expected_reqs: usize,
    handler: F,
) -> (String, RecordedReqs, thread::JoinHandle<()>)
where
    F: Fn(&str, &str, &str, &str, usize) -> MockResp + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let recorded: RecordedReqs = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut count = 0usize;
        while count < expected_reqs && Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut header_end = None;
                    let mut content_len = 0usize;
                    while let Ok(n) = stream.read(&mut tmp) {
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if header_end.is_none()
                            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            header_end = Some(pos + 4);
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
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
                    let he = header_end.unwrap_or(buf.len());
                    let hdr_str = String::from_utf8_lossy(&buf[..he]).into_owned();
                    let body_str =
                        String::from_utf8_lossy(&buf[he..buf.len().min(he + content_len)])
                            .into_owned();
                    let first_line = hdr_str.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET").to_string();
                    let path = parts.next().unwrap_or("/").to_string();
                    rec_clone.lock().unwrap().push((
                        method.clone(),
                        path.clone(),
                        hdr_str.clone(),
                        body_str.clone(),
                    ));
                    let (status, ct, resp_body) =
                        handler(&method, &path, &hdr_str, &body_str, count);
                    let resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    count += 1;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        recorded,
        handle,
    )
}

fn run_gcloud(
    cfg: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> (i32, String, String) {
    let mut cmd = Command::new(gcloud_bin());
    cmd.args(args)
        .env("CLOUDSDK_CONFIG", cfg)
        .env("NO_GCE_CHECK", "true")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .env_remove("GOOGLE_APPLICATION_CREDENTIALS")
        .env_remove("GCE_METADATA_HOST")
        .env_remove("GCE_METADATA_ROOT")
        .env_remove("GCE_METADATA_IP")
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .env_remove("HTTPS_PROXY")
        .env_remove("https_proxy")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(bytes) = stdin_bytes
        && let Some(mut si) = child.stdin.take()
    {
        let _ = si.write_all(bytes);
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn test_r25_slice1_core_auth_http() {
    let cfg = new_tmp_dir("s1");

    // 1. P0DT8784H and P0DT10.6S do not trigger calendar drift or +1s rounding drift
    let secs_8784h = gcloud_core::parse_duration_seconds("P0DT8784H", "s").unwrap();
    assert_eq!(secs_8784h as i64, 31_622_400);
    let secs_10_6 = gcloud_core::parse_duration_seconds("P0DT10.6S", "s").unwrap();
    assert!((secs_10_6 - 10.6).abs() < 1e-6, "got {secs_10_6}");

    // 2. Unicode decimal digits in suffixed duration
    let secs_uni = gcloud_core::parse_duration_seconds("१०s", "s").unwrap();
    assert_eq!(secs_uni, 10.0);

    // 3. Malformed INI in configurations/config_broken fails closed with exit 1
    let cfgs_dir = cfg.join("configurations");
    std::fs::create_dir_all(&cfgs_dir).unwrap();
    std::fs::write(cfg.join("active_config"), "default").unwrap();
    std::fs::write(cfgs_dir.join("config_default"), "[core]\nproject = p1\n").unwrap();
    std::fs::write(
        cfgs_dir.join("config_broken"),
        "not valid ini without section\n",
    )
    .unwrap();
    let (rc, _, _) = run_gcloud(
        &cfg,
        &["config", "configurations", "list", "--format=json"],
        &[],
        None,
    );
    assert_eq!(rc, 1, "malformed config INI must fail configurations list");
    let (rc, _, _) = run_gcloud(
        &cfg,
        &[
            "config",
            "configurations",
            "describe",
            "broken",
            "--format=json",
        ],
        &[],
        None,
    );
    assert_eq!(
        rc, 1,
        "malformed config INI must fail configurations describe"
    );
    let _ = std::fs::remove_file(cfgs_dir.join("config_broken"));

    // 4 & 5. GCE metadata callbacks for core/account, core/project, and auth list
    let (meta_base, _, meta_h) = start_mock_http(4, |_m, path, _h, _b, _i| {
        if path.ends_with("/instance/service-accounts/default/email") {
            (
                200,
                "text/plain".into(),
                "meta-sa@example.iam.gserviceaccount.com".into(),
            )
        } else if path.ends_with("/project/project-id") {
            (200, "text/plain".into(), "meta-proj".into())
        } else if path.ends_with("/instance/service-accounts/") {
            (
                200,
                "text/plain".into(),
                "default/\nmeta-sa@example.iam.gserviceaccount.com/\n".into(),
            )
        } else {
            (404, "text/plain".into(), "not found".into())
        }
    });
    let meta_host = meta_base
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let empty_cfg = new_tmp_dir("s1_meta");
    let (rc, out, _) = run_gcloud(
        &empty_cfg,
        &["config", "get-value", "account"],
        &[("NO_GCE_CHECK", "false"), ("GCE_METADATA_HOST", meta_host)],
        None,
    );
    assert_eq!(rc, 0);
    assert_eq!(out.trim(), "meta-sa@example.iam.gserviceaccount.com");
    let (rc, out, _) = run_gcloud(
        &empty_cfg,
        &["config", "get-value", "project"],
        &[("NO_GCE_CHECK", "false"), ("GCE_METADATA_HOST", meta_host)],
        None,
    );
    assert_eq!(rc, 0);
    assert_eq!(out.trim(), "meta-proj");
    let (rc, out, _) = run_gcloud(
        &empty_cfg,
        &["auth", "list", "--format=json"],
        &[("NO_GCE_CHECK", "false"), ("GCE_METADATA_HOST", meta_host)],
        None,
    );
    assert_eq!(rc, 0);
    assert!(
        out.contains("meta-sa@example.iam.gserviceaccount.com"),
        "got: {out}"
    );
    let _ = meta_h.join();

    // 6. HTTP 401 does NOT refresh & retry valid external_account credentials
    let subj_file = cfg.join("subj.json");
    std::fs::write(&subj_file, r#"{"tok": "  my-tok-with-spaces  "}"#).unwrap();
    let (api_base, api_recs, api_h) = start_mock_http(3, |_m, path, _h, _b, _i| {
        if path.contains("/v1/token") {
            (
                200,
                "application/json".into(),
                r#"{"access_token":"sts-tok-1","expires_in":3600,"token_type":"Bearer"}"#.into(),
            )
        } else {
            (
                401,
                "application/json".into(),
                r#"{"error":{"code":401,"message":"Unauth"}}"#.into(),
            )
        }
    });
    let ext_file = cfg.join("ext.json");
    std::fs::write(
        &ext_file,
        format!(
            r#"{{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","token_url":"{api_base}v1/token","credential_source":{{"file":"{}","format":{{"type":"json","subject_token_field_name":"tok"}}}}}}"#,
            subj_file.display()
        ),
    )
    .unwrap();
    let (rc, _, _) = run_gcloud(
        &cfg,
        &[
            "projects",
            "list",
            "--format=json",
            &format!("--credential-file-override={}", ext_file.display()),
        ],
        &[(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &api_base,
        )],
        None,
    );
    assert_eq!(rc, 1, "external_account must not retry HTTP 401");
    let _ = api_h.join();
    {
        let recs = api_recs.lock().unwrap();
        assert_eq!(
            recs.len(),
            2,
            "expected 1 STS token + 1 API call (no 401 retry): {recs:?}"
        );
        // 7. JSON subject token preserves leading/trailing whitespace
        assert!(
            recs[0].3.contains("my-tok-with-spaces")
                && (recs[0].3.contains("++my-tok-with-spaces++")
                    || recs[0].3.contains("%20%20my-tok-with-spaces%20%20")),
            "expected preserved spaces in STS subject_token, got: {}",
            recs[0].3
        );
    }

    // 10 & 11. Trailing dot on universe_domain and IPv6 regex endpoint override
    let (rc, _, err) = run_gcloud(
        &cfg,
        &["config", "set", "core/universe_domain", "googleapis.com."],
        &[],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "config",
            "set",
            "api_endpoint_overrides/compute",
            "https://cafe:babe/",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0, "err={err}");

    // 12 & 13. CLOUDSDK_FROM_GOCLOUD=1 User-Agent fragment + whitespace-only authorization_token_file
    let at_file = cfg.join("at.txt");
    std::fs::write(&at_file, "   \n").unwrap();
    let (ua_base, ua_recs, ua_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (200, "application/json".into(), r#"{"projects":[]}"#.into())
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "projects",
            "list",
            "--format=json",
            &format!("--authorization-token-file={}", at_file.display()),
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "static-tok"),
            ("CLOUDSDK_FROM_GOCLOUD", "1"),
            ("CLOUDSDK_GOCLOUD_GO_VERSION", "1.22"),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
                &ua_base,
            ),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    let _ = ua_h.join();
    let hdrs = &ua_recs.lock().unwrap()[0].2;
    assert!(
        hdrs.contains("gl-go/1.22"),
        "missing gl-go/1.22 in headers: {hdrs}"
    );
    assert!(
        hdrs.to_ascii_lowercase()
            .contains("x-goog-iam-authorization-token:"),
        "missing x-goog-iam-authorization-token header on whitespace-only file: {hdrs}"
    );

    let _ = std::fs::remove_dir_all(&cfg);
    let _ = std::fs::remove_dir_all(&empty_cfg);
}

#[test]
fn test_r25_slice2_cli_declarative_compiler() {
    let cfg = new_tmp_dir("s2");

    // 1. Ancestor group-level flag accepted on child subgroup
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "components",
            "repositories",
            "--sdk-root-override=/tmp",
            "list",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0, "ancestor group flag rejected: {err}");

    // 2. `gcloud help compute -- foo` invokes search rather than dumping compute group help
    let (rc, out, _) = run_gcloud(&cfg, &["help", "compute", "--", "foo"], &[], None);
    assert_eq!(rc, 0);
    assert!(
        !out.contains("gcloud compute - create and manipulate Compute Engine resources"),
        "expected search output, not group help: {out}"
    );

    // 3, 4, 5, 9. apihub apis update: shared anchor (`--api`), map-of-messages `--attributes` / `--update-attributes`,
    // `--clear-documentation` + child flag, empty `updateMask=`, and non-positional `create` `apiId`
    let (rc, _, _) = run_gcloud(
        &cfg,
        &[
            "apihub",
            "apis",
            "update",
            "a1",
            "--location=us-central1",
            "--project=p1",
            "--description=hi",
        ],
        &[],
        None,
    );
    assert_eq!(
        rc, 2,
        "positional API must be rejected on apihub apis update"
    );

    let (base, recs, h) = start_mock_http(7, |m, _p, _h, _b, _i| {
        if m == "GET" {
            (
                200,
                "application/json".into(),
                r#"{"name":"projects/p1/locations/us-central1/apis/a1","attributes":{}}"#.into(),
            )
        } else {
            (
                200,
                "application/json".into(),
                r#"{"name":"projects/p1/locations/us-central1/apis/a1"}"#.into(),
            )
        }
    });
    let env_apihub = [
        ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
        ("CLOUDSDK_API_ENDPOINT_OVERRIDES_APIHUB", &base),
    ];
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "apihub",
            "apis",
            "create",
            "--api=a1",
            "--location=us-central1",
            "--project=p1",
            "--display-name=test",
        ],
        &env_apihub,
        None,
    );
    assert_eq!(rc, 0, "apihub create failed: {err}");
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "apihub",
            "apis",
            "update",
            "--api=a1",
            "--location=us-central1",
            "--project=p1",
            "--update-attributes=k1={stringValues={values=[v1]}}",
        ],
        &env_apihub,
        None,
    );
    assert_eq!(rc, 0, "apihub --update-attributes failed: {err}");
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "apihub",
            "apis",
            "update",
            "--api=a1",
            "--location=us-central1",
            "--project=p1",
            "--clear-documentation",
            "--documentation-external-uri=https://a.com",
        ],
        &env_apihub,
        None,
    );
    assert_eq!(rc, 0, "apihub --clear-documentation failed: {err}");
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "apihub",
            "apis",
            "update",
            "--api=a1",
            "--location=us-central1",
            "--project=p1",
        ],
        &env_apihub,
        None,
    );
    assert_eq!(rc, 0, "apihub no-op update failed: {err}");
    let _ = h.join();
    {
        let r = recs.lock().unwrap();
        assert!(
            r[0].1.contains("apiId=a1"),
            "missing apiId=a1 on create: {}",
            r[0].1
        );
        let patch_attr = r
            .iter()
            .find(|x| x.0 == "PATCH" && x.3.contains("stringValues"))
            .expect("expected attributes PATCH");
        assert!(patch_attr.3.contains(r#""k1""#), "body={}", patch_attr.3);
        let patch_doc = r
            .iter()
            .find(|x| x.0 == "PATCH" && x.1.contains("updateMask=documentation"))
            .expect("expected doc PATCH");
        assert!(
            !patch_doc.1.contains("documentation.externalUri"),
            "redundant child mask: {}",
            patch_doc.1
        );
        assert!(
            patch_doc.3.contains("https://a.com"),
            "child flag wiped by --clear-documentation: {}",
            patch_doc.3
        );
        let patch_noop = r.last().unwrap();
        assert!(
            patch_noop.1.contains("updateMask="),
            "missing empty updateMask= on no-op PATCH: {}",
            patch_noop.1
        );
    }

    // 6. --remove-labels beats --update-labels
    let (nc_base, nc_recs, nc_h) = start_mock_http(2, |m, _p, _h, _b, _i| {
        if m == "GET" {
            (
                200,
                "application/json".into(),
                r#"{"name":"s1","labels":{"a":"1","b":"0"}}"#.into(),
            )
        } else {
            (200, "application/json".into(), r#"{"name":"op1"}"#.into())
        }
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "network-connectivity",
            "spokes",
            "linked-vpn-tunnels",
            "update",
            "s1",
            "--region=us-central1",
            "--project=p1",
            "--remove-labels=a",
            "--update-labels=a=2",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKCONNECTIVITY",
                &nc_base,
            ),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    let _ = nc_h.join();
    {
        let r = nc_recs.lock().unwrap();
        assert_eq!(r[1].0, "PATCH");
        assert!(
            !r[1].3.contains(r#""a""#),
            "--remove-labels must win over --update-labels: {}",
            r[1].3
        );
    }

    // 11. Mixed YAML+Python `network-connectivity hubs update` hits v1 and sends labels
    let (hub_base, hub_recs, hub_h) = start_mock_http(2, |m, _p, _h, _b, _i| {
        if m == "GET" {
            (
                200,
                "application/json".into(),
                r#"{"name":"h1","labels":{"orig":"0"}}"#.into(),
            )
        } else {
            (200, "application/json".into(), r#"{"name":"op1"}"#.into())
        }
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "network-connectivity",
            "hubs",
            "update",
            "h1",
            "--project=p1",
            "--update-labels=a=1",
            "--update-labels=b=2",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_NETWORKCONNECTIVITY",
                &hub_base,
            ),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    let _ = hub_h.join();
    {
        let r = hub_recs.lock().unwrap();
        assert!(r[0].1.starts_with("/v1/"), "expected v1, got {}", r[0].1);
        assert!(
            r[1].3.contains(r#""a":"1""#) || r[1].3.contains(r#""a": "1""#),
            "labels dropped: {}",
            r[1].3
        );
    }

    // 12. Declarative IAM: --condition-from-file=- and SET_IAM_POLICY invalid base64 etag
    let (dep_base, _, dep_h) = start_mock_http(2, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"version":3,"etag":"Bw==","bindings":[]}"#.into(),
        )
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "deploy",
            "targets",
            "add-iam-policy-binding",
            "t1",
            "--region=us-central1",
            "--project=p1",
            "--member=user:a@b.com",
            "--role=roles/clouddeploy.viewer",
            "--condition-from-file=-",
            "--format=json",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDDEPLOY", &dep_base),
        ],
        Some(br#"{"expression":"true","title":"t"}"#),
    );
    assert_eq!(rc, 0, "stdin --condition-from-file=- failed: {err}");
    let _ = dep_h.join();

    let bad_pol = cfg.join("bad_pol.json");
    std::fs::write(&bad_pol, r#"{"version":1,"etag":"e1","bindings":[]}"#).unwrap();
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "deploy",
            "targets",
            "set-iam-policy",
            "t1",
            bad_pol.to_str().unwrap(),
            "--region=us-central1",
            "--project=p1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
        None,
    );
    assert_eq!(rc, 1, "invalid base64 etag must fail: {err}");

    // 14, 15, 16, 17. Firestore fallthrough, active-directory CREATE --async empty stdout & bool default,
    // dataplex entries search, domains registrations operations wait
    let (fs_base, fs_recs, fs_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (200, "application/json".into(), r#"{"fields":[]}"#.into())
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "firestore",
            "fields",
            "ttls",
            "list",
            "--project=p1",
            "--format=json",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_FIRESTORE", &fs_base),
        ],
        None,
    );
    assert_eq!(rc, 0, "firestore fallthrough failed: {err}");
    let _ = fs_h.join();
    assert!(
        fs_recs.lock().unwrap()[0]
            .1
            .contains("/collectionGroups/-/fields")
    );

    let (ad_base, ad_recs, ad_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"name":"projects/p1/locations/global/operations/op1"}"#.into(),
        )
    });
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "active-directory",
            "domains",
            "create",
            "a.com",
            "--project=p1",
            "--region=us-central1",
            "--reserved-ip-range=10.0.0.0/24",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_MANAGEDIDENTITIES",
                &ad_base,
            ),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert!(
        out.is_empty(),
        "CREATE --async should emit empty stdout, got: {out}"
    );
    let _ = ad_h.join();
    assert!(
        ad_recs.lock().unwrap()[0].3.contains("auditLogsEnabled"),
        "missing false default: {}",
        ad_recs.lock().unwrap()[0].3
    );

    let (dp_base, dp_recs, dp_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (200, "application/json".into(), r#"{"results":[]}"#.into())
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "dataplex",
            "entries",
            "search",
            "myquery",
            "--project=p1",
            "--page-size=5",
            "--limit=2",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATAPLEX", &dp_base),
        ],
        None,
    );
    assert_eq!(rc, 0, "dataplex entries search failed: {err}");
    let _ = dp_h.join();
    assert!(
        dp_recs.lock().unwrap()[0]
            .1
            .contains("/locations/global:searchEntries")
    );

    let (dom_base, dom_recs, dom_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"name":"projects/p1/locations/global/operations/op1","done":true}"#.into(),
        )
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "domains",
            "registrations",
            "operations",
            "wait",
            "op1",
            "--project=p1",
            "--format=json",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DOMAINS", &dom_base),
        ],
        None,
    );
    assert_eq!(rc, 0, "domains wait failed: {err}");
    let _ = dom_h.join();
    assert!(
        dom_recs.lock().unwrap()[0]
            .1
            .contains("/locations/global/operations/op1")
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn test_r25_slice3_format_filter_local() {
    let cfg = new_tmp_dir("s3");
    let cfgs_dir = cfg.join("configurations");
    std::fs::create_dir_all(&cfgs_dir).unwrap();
    std::fs::write(cfg.join("active_config"), "default").unwrap();
    let cfg_file = cfgs_dir.join("config_default");
    std::fs::write(
        &cfg_file,
        "[core]\nproject = 100\ncustom_ca_certs_file = {\"a\":1234567.89,\"b\":0.0000123456789}\n",
    )
    .unwrap();

    // 11. Float values formatted via TransformFloat across value/yaml/table
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "config",
            "configurations",
            "list",
            "--format=value[json-decode](properties.core.custom_ca_certs_file.a,properties.core.custom_ca_certs_file.b)",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert_eq!(out, "1234567.9\t1.23457e-05\n");

    // 12. config[export] omits numeric indices for list of dicts
    std::fs::write(
        &cfg_file,
        "[core]\nproject = 100\ncustom_ca_certs_file = {\"items\":[{\"a\":1},{\"a\":2}]}\n",
    )
    .unwrap();
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "config",
            "configurations",
            "list",
            "--format=config[export,json-decode](properties.core.custom_ca_certs_file)",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert!(
        out.contains("export properties_core_custom_ca_certs_file_items_a=1\n"),
        "got: {out}"
    );
    assert!(
        !out.contains("_items_0_a"),
        "unexpected numeric index: {out}"
    );

    // 13. json-decode does not decode `{}` or `{ "a": 1 }`
    std::fs::write(
        &cfg_file,
        "[core]\nproject = 100\ncustom_ca_certs_file = { \"a\": 1 }\n",
    )
    .unwrap();
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "config",
            "configurations",
            "describe",
            "default",
            "--format=json[json-decode](properties.core.custom_ca_certs_file)",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert!(
        out.contains(r#""{ \"a\": 1 }""#),
        "expected raw string, got: {out}"
    );

    // 18. --filter `:` does not recursively coerce nested dict numbers
    let (rc, out, _) = run_gcloud(
        &cfg,
        &[
            "config",
            "configurations",
            "list",
            "--filter=properties:100.0",
            "--format=value(name)",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0);
    assert!(out.is_empty(), "expected no match, got: {out}");

    // 19. gcloud info ignores http_proxy/HTTP_PROXY
    let (rc, out, _) = run_gcloud(
        &cfg,
        &["info", "--format=json(env_proxy)"],
        &[("http_proxy", "http://u:p@127.0.0.1:8080")],
        None,
    );
    assert_eq!(rc, 0);
    assert!(
        out.contains(r#""address": null"#),
        "http_proxy leaked into env_proxy: {out}"
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn test_r25_slice4_commands_and_plugins() {
    let cfg = new_tmp_dir("s4");

    // 1. projects add-iam-policy-binding fails closed on conditional policy without --condition
    let (crm_base, crm_recs, crm_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"version":3,"etag":"Bw==","bindings":[{"role":"roles/viewer","members":["user:a@b.com"],"condition":{"expression":"true","title":"c"}}]}"#.into(),
        )
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "projects",
            "add-iam-policy-binding",
            "p1",
            "--member=user:x@y.com",
            "--role=roles/browser",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
                &crm_base,
            ),
        ],
        None,
    );
    assert_eq!(
        rc, 1,
        "expected exit 1 on conditional policy without --condition, err={err}"
    );
    let _ = crm_h.join();
    assert_eq!(
        crm_recs.lock().unwrap().len(),
        1,
        "must NOT call setIamPolicy"
    );

    // 2. container clusters get-credentials --dns-endpoint
    let kc_path = cfg.join("kubeconfig");
    let (gke_base, _, gke_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"name":"c1","endpoint":"1.2.3.4","masterAuth":{"clusterCaCertificate":"AAAA"},"controlPlaneEndpointsConfig":{"dnsEndpointConfig":{"endpoint":"c1.gke.goog"}}}"#.into(),
        )
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "container",
            "clusters",
            "get-credentials",
            "c1",
            "--zone=us-central1-a",
            "--project=p1",
            "--dns-endpoint",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CONTAINER", &gke_base),
            ("KUBECONFIG", kc_path.to_str().unwrap()),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    let _ = gke_h.join();
    let kc_txt = std::fs::read_to_string(&kc_path).unwrap();
    assert!(kc_txt.contains("https://c1.gke.goog"), "kc={kc_txt}");
    assert!(
        !kc_txt.contains("certificate-authority-data"),
        "DNS endpoint must omit CA: {kc_txt}"
    );

    // 3. compute instances stop --format=json emits []
    let (cmp_base, _, cmp_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"name":"op1","status":"DONE","targetLink":"https://compute/i1"}"#.into(),
        )
    });
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "compute",
            "instances",
            "stop",
            "i1",
            "--zone=us-central1-a",
            "--project=p1",
            "--format=json",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &cmp_base),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert_eq!(out.trim(), "[]");
    let _ = cmp_h.join();

    // 5. pubsub topics create --message-encoding=JSON (case-insensitive)
    let (ps_base, _, ps_h) = start_mock_http(1, |_m, _p, _h, _b, _i| {
        (
            200,
            "application/json".into(),
            r#"{"name":"projects/p1/topics/t1"}"#.into(),
        )
    });
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "pubsub",
            "topics",
            "create",
            "t1",
            "--project=p1",
            "--schema=s1",
            "--message-encoding=JSON",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &ps_base),
        ],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    let _ = ps_h.join();

    // 6 & 7. docker-credential-gcloud rejects bogus verbosity & list flags, honors --format=yaml & --no-user-output-enabled
    let (rc, _, _) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "docker-credential-gcloud",
            "--verbosity=bogus",
            "list",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 2);
    let (rc, _, _) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "docker-credential-gcloud",
            "--limit=1",
            "list",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 2);
    let (rc, out, _) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "docker-credential-gcloud",
            "--no-user-output-enabled",
            "list",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0);
    assert!(out.is_empty());
    let (rc, out, _) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "docker-credential-gcloud",
            "--format=yaml",
            "list",
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0);
    assert!(out.contains("gcr.io: _dcgcloud_token"), "got: {out}");

    // 8, 9, 10, 11. bq rm prompt, --nosynchronous_mode, single-dash global flags, bq cancel
    let (bq_base, bq_recs, bq_h) = start_mock_http(2, |_m, p, _h, _b, _i| {
        if p.contains("/cancel") {
            (
                200,
                "application/json".into(),
                r#"{"job":{"jobReference":{"jobId":"j1"}}}"#.into(),
            )
        } else {
            (
                200,
                "application/json".into(),
                r#"{"jobReference":{"jobId":"j1","projectId":"p1"},"jobComplete":false}"#.into(),
            )
        }
    });
    // bq rm declines on 'n' -> 0 DELETE requests
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "bq",
            &format!("-api={bq_base}"),
            "-project_id=p1",
            "rm",
            "p1:ds1.tbl1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
        Some(b"n\n"),
    );
    assert_eq!(rc, 0, "err={err}");
    // bq --nosynchronous_mode query returns immediately with 1 POST
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "bq",
            "-nosynchronous_mode",
            &format!("-api={bq_base}"),
            "-project_id=p1",
            "query",
            "SELECT 1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert!(
        out.contains("Successfully started query p1:j1"),
        "got: {out}"
    );
    // bq cancel works
    let (rc, out, err) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "bq",
            &format!("--api={bq_base}"),
            "--project_id=p1",
            "cancel",
            "j1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")],
        None,
    );
    assert_eq!(rc, 0, "err={err}");
    assert!(out.contains("cancelled"), "got: {out}");
    let _ = bq_h.join();
    assert_eq!(
        bq_recs.lock().unwrap().len(),
        2,
        "bq rm declined should send 0 DELETE, query async 1 POST, cancel 1 POST"
    );

    // 12, 13, 14. gsutil local-to-local cp without auth, -o GSUtil:default_project_id, help <subcmd>
    let src_f = cfg.join("src.txt");
    let dst_f = cfg.join("dst.txt");
    std::fs::write(&src_f, "hello local cp").unwrap();
    let (rc, _, err) = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "gsutil",
            "cp",
            src_f.to_str().unwrap(),
            dst_f.to_str().unwrap(),
        ],
        &[],
        None,
    );
    assert_eq!(rc, 0, "local gsutil cp failed: {err}");
    assert_eq!(std::fs::read_to_string(&dst_f).unwrap(), "hello local cp");
    let (rc, out, _) = run_gcloud(&cfg, &["--multicall", "gsutil", "help", "rsync"], &[], None);
    assert_eq!(rc, 0);
    assert!(out.contains("rsync"));

    let _ = std::fs::remove_dir_all(&cfg);
}
