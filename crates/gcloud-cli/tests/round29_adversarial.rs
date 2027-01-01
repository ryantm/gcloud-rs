use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn new_tmp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "gcloud-rs-r29-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&p);
    p
}

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    path: String,
    #[allow(dead_code)]
    headers: Vec<(String, String)>,
    body: String,
}

fn spawn_mock_http_full<F>(
    max_requests: usize,
    handler: F,
) -> (String, Arc<Mutex<Vec<RecordedReq>>>, thread::JoinHandle<()>)
where
    F: Fn(&RecordedReq, usize) -> (u16, Vec<(String, String)>, String) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut count = 0usize;
        while count < max_requests && Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut header_end = None;
                    let mut content_len = 0usize;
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
                                    for line in hdr_s.lines().skip(1) {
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
                    let mut lines = hdr_s.lines();
                    let first = lines.next().unwrap_or("GET / HTTP/1.1");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("GET").to_string();
                    let path = parts.next().unwrap_or("/").to_string();
                    let mut headers = Vec::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            headers.push((k.trim().to_string(), v.trim().to_string()));
                        }
                    }
                    let body = String::from_utf8_lossy(&buf[he..]).to_string();
                    let req = RecordedReq {
                        method,
                        path,
                        headers,
                        body,
                    };
                    let (status, extra_hdrs, resp_body) = handler(&req, count);
                    rec_clone.lock().unwrap().push(req);
                    count += 1;
                    let status_text = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        403 => "Forbidden",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let mut hdr_block = format!(
                        "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                        resp_body.len()
                    );
                    for (hk, hv) in extra_hdrs {
                        hdr_block.push_str(&format!("{hk}: {hv}\r\n"));
                    }
                    hdr_block.push_str("\r\n");
                    let _ = stream.write_all(hdr_block.as_bytes());
                    let _ = stream.write_all(resp_body.as_bytes());
                    let _ = stream.flush();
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

fn spawn_mock_http<F>(
    max_requests: usize,
    handler: F,
) -> (String, Arc<Mutex<Vec<RecordedReq>>>, thread::JoinHandle<()>)
where
    F: Fn(&RecordedReq, usize) -> (u16, String) + Send + 'static,
{
    spawn_mock_http_full(max_requests, move |req, i| {
        let (st, body) = handler(req, i);
        (st, Vec::new(), body)
    })
}

#[test]
fn r29_s1_core_http_auth_gce_retry_and_delegates() {
    let cfg = new_tmp_dir("s1");

    // 1. Property validators wrap errors with `Invalid value for property [section/name]:`
    let bad_timeout = Command::new(bin())
        .args(["config", "set", "builds/timeout", "0"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bad_timeout.status.code(), Some(1));
    let bt_err = String::from_utf8_lossy(&bad_timeout.stderr);
    assert!(
        bt_err.contains("Invalid value for property [builds/timeout]:"),
        "stderr={bt_err}"
    );

    let bad_proxy_port = Command::new(bin())
        .args(["projects", "list"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_PROXY_TYPE", "http")
        .env("CLOUDSDK_PROXY_ADDRESS", "127.0.0.1")
        .env("CLOUDSDK_PROXY_PORT", "abc")
        .output()
        .unwrap();
    assert_eq!(bad_proxy_port.status.code(), Some(1));
    let bp_err = String::from_utf8_lossy(&bad_proxy_port.stderr);
    assert!(
        bp_err.contains("ERROR: (gcloud.projects.list)")
            && bp_err.contains("The property [proxy/port] must have an integer value: [abc]"),
        "stderr={bp_err}"
    );

    // 2. Negative core/http_timeout deferred past dry-run
    let dry_neg = Command::new(bin())
        .args(["projects", "list"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_CORE_HTTP_TIMEOUT", "-5")
        .env("CLOUDSDK_CORE_DRY_RUN", "1")
        .output()
        .unwrap();
    assert_eq!(
        dry_neg.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&dry_neg.stderr)
    );

    // 3. Invalid core/universe_domain ignored when api_endpoint_overrides/* is active
    let (crm_base, _, crm_h) = spawn_mock_http(1, |_req, _| (200, r#"{"projects":[]}"#.into()));
    let ov_univ = Command::new(bin())
        .args(["projects", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_CORE_UNIVERSE_DOMAIN", "bad/domain")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &crm_base,
        )
        .output()
        .unwrap();
    let _ = crm_h.join();
    assert_eq!(
        ov_univ.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&ov_univ.stderr)
    );

    // 4. Retry-After on HTTP 403 triggers retry and succeeds
    let (ra_base, ra_reqs, ra_h) = spawn_mock_http_full(2, |_req, i| {
        if i == 0 {
            (
                403,
                vec![("Retry-After".into(), "1".into())],
                r#"{"error":{"code":403,"message":"rate limit"}}"#.into(),
            )
        } else {
            (
                200,
                Vec::new(),
                r#"{"projects":[{"projectId":"ok-p"}]}"#.into(),
            )
        }
    });
    let ra_out = Command::new(bin())
        .args(["projects", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &ra_base,
        )
        .output()
        .unwrap();
    let _ = ra_h.join();
    assert_eq!(
        ra_out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&ra_out.stderr)
    );
    assert!(String::from_utf8_lossy(&ra_out.stdout).contains("ok-p"));
    assert_eq!(ra_reqs.lock().unwrap().len(), 2);

    // 5. Multi-hop impersonation sends bare delegate emails (not `projects/-/serviceAccounts/...`)
    let (iam_base, iam_reqs, iam_h) = spawn_mock_http(1, |_req, _| {
        (
            200,
            r#"{"accessToken":"ya29.imp","expireTime":"2030-01-01T00:00:00Z"}"#.into(),
        )
    });
    let imp_out = Command::new(bin())
        .args([
            "auth",
            "print-access-token",
            "--impersonate-service-account=a@p.iam.gserviceaccount.com,b@p.iam.gserviceaccount.com",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.src")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAMCREDENTIALS", &iam_base)
        .output()
        .unwrap();
    let _ = iam_h.join();
    assert_eq!(
        imp_out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&imp_out.stderr)
    );
    let iam_body: serde_json::Value =
        serde_json::from_str(&iam_reqs.lock().unwrap()[0].body).unwrap();
    assert_eq!(
        iam_body["delegates"],
        serde_json::json!(["a@p.iam.gserviceaccount.com"])
    );

    // 6. GCE metadata: `auth revoke --all` rejects GCE accounts; `--scopes` falls back with warning;
    // explicit empty `CLOUDSDK_CORE_PROJECT=""` suppresses GCE project fallback in `config list`.
    let (meta_base, _, meta_h) = spawn_mock_http_full(12, |req, _| {
        let hdrs = vec![("Metadata-Flavor".into(), "Google".into())];
        if req.path.ends_with("/instance/service-accounts/") {
            (
                200,
                hdrs,
                "default/\ngce-sa@p.iam.gserviceaccount.com/\n".into(),
            )
        } else if req
            .path
            .ends_with("/instance/service-accounts/default/email")
        {
            (200, hdrs, "gce-sa@p.iam.gserviceaccount.com".into())
        } else if req.path.ends_with("/project/project-id") {
            (200, hdrs, "gce-proj".into())
        } else if req.path.ends_with("/universe/universe-domain") {
            (200, hdrs, "googleapis.com".into())
        } else if req.path.contains("/token") {
            (
                200,
                hdrs,
                r#"{"access_token":"ya29.gce-scoped","expires_in":3600,"token_type":"Bearer"}"#
                    .into(),
            )
        } else {
            (404, hdrs, "not found".into())
        }
    });
    let meta_host = meta_base
        .trim_start_matches("http://")
        .trim_end_matches('/');

    let rev_all = Command::new(bin())
        .args(["auth", "revoke", "--all"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("NO_GCE_CHECK", "false")
        .env("GCE_METADATA_HOST", meta_host)
        .output()
        .unwrap();
    assert_eq!(rev_all.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&rev_all.stderr)
            .contains("Cannot revoke GCE-provided credentials."),
        "stderr={}",
        String::from_utf8_lossy(&rev_all.stderr)
    );

    let scoped = Command::new(bin())
        .args([
            "auth",
            "print-access-token",
            "--scopes=https://www.googleapis.com/auth/cloud-platform",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("NO_GCE_CHECK", "false")
        .env("GCE_METADATA_HOST", meta_host)
        .output()
        .unwrap();
    assert_eq!(
        scoped.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&scoped.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&scoped.stdout).trim(),
        "ya29.gce-scoped"
    );
    assert!(
        String::from_utf8_lossy(&scoped.stderr)
            .contains("`--scopes` flag may not work as expected"),
        "stderr={}",
        String::from_utf8_lossy(&scoped.stderr)
    );

    let empty_proj = Command::new(bin())
        .args(["config", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("NO_GCE_CHECK", "false")
        .env("GCE_METADATA_HOST", meta_host)
        .env("CLOUDSDK_CORE_PROJECT", "")
        .output()
        .unwrap();
    let _ = meta_h.join();
    assert_eq!(empty_proj.status.code(), Some(0));
    let cl_json: serde_json::Value = serde_json::from_slice(&empty_proj.stdout).unwrap();
    assert_ne!(
        cl_json.pointer("/core/project").and_then(|v| v.as_str()),
        Some("gce-proj")
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r29_s2_cli_declarative_lro_pem_and_help_universe() {
    let cfg = new_tmp_dir("s2");

    // 1. `topic endpoint-override` renders full upstream content (comments before class docstring)
    let topic = Command::new(bin())
        .args(["topic", "endpoint-override"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(topic.status.code(), Some(0));
    let t_out = String::from_utf8_lossy(&topic.stdout);
    assert!(t_out.contains("api_endpoint_overrides"), "stdout={t_out}");

    // 2. Non-default `--universe-domain` prepends INFORMATION banner to `--help`
    let uh = Command::new(bin())
        .args([
            "projects",
            "list",
            "--help",
            "--universe-domain=example.com",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    // Wait: `--universe-domain` AFTER `--help` is ignored because `--help` exits immediately!
    assert_eq!(uh.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&uh.stdout).contains("INFORMATION"));

    let uh_before = Command::new(bin())
        .args([
            "--universe-domain=example.com",
            "projects",
            "list",
            "--help",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(uh_before.status.code(), Some(0));
    let uhb_out = String::from_utf8_lossy(&uh_before.stdout);
    assert!(
        uhb_out.contains("INFORMATION") && uhb_out.contains("universe domain example.com"),
        "stdout={uhb_out}"
    );

    // 3. Trailing unknown args after `--help` are ignored (immediate exit snapshot)
    let help_trail = Command::new(bin())
        .args(["projects", "list", "--help", "--bogus-flag-after-help"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(help_trail.status.code(), Some(0));

    // 4. `alpha alpha` and `beta beta` rejected; unrecognized flag preserves `=VALUE` & suggests
    let aa = Command::new(bin())
        .args(["alpha", "alpha"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(aa.status.code(), Some(2));

    let typo = Command::new(bin())
        .args(["projects", "list", "--limi=3"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(typo.status.code(), Some(2));
    let typo_err = String::from_utf8_lossy(&typo.stderr);
    assert!(
        typo_err.contains("--limi=3") && typo_err.contains("did you mean '--limit'"),
        "stderr={typo_err}"
    );

    // 5. Non-dict `--labels` on `identity groups search` is accepted without dict validation error
    let (id_base, id_reqs, id_h) = spawn_mock_http(1, |_req, _| (200, r#"{"groups":[]}"#.into()));
    let id_out = Command::new(bin())
        .args([
            "identity",
            "groups",
            "search",
            "--organization=12345",
            "--labels=cloudidentity.googleapis.com/groups.discussion_forum",
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDIDENTITY", &id_base)
        .output()
        .unwrap();
    let _ = id_h.join();
    assert_eq!(
        id_out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&id_out.stderr)
    );
    assert_eq!(id_reqs.lock().unwrap().len(), 1);

    // 6. `ml vision` nested array `responses.error` detection
    let (vis_base, _, vis_h) = spawn_mock_http(1, |_req, _| {
        (
            200,
            r#"{"responses":[{"error":{"code":3,"message":"Bad image data."}}]}"#.into(),
        )
    });
    let vis_out = Command::new(bin())
        .args(["ml", "vision", "detect-labels", "gs://b/bad.jpg"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_VISION", &vis_base)
        .output()
        .unwrap();
    let _ = vis_h.join();
    assert_eq!(vis_out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&vis_out.stderr).contains("Bad image data."),
        "stderr={}",
        String::from_utf8_lossy(&vis_out.stderr)
    );

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r29_s3_format_filter_and_local_cmds() {
    let cfg = new_tmp_dir("s3");

    // 1. `gcloud-format` display width for CJK / combining / ANSI in boxed tables
    let items = vec![serde_json::json!({"a": "日本", "b": "e\u{0301}", "c": "\x1b[31mhi\x1b[0m"})];
    let opts = gcloud_format::DisplayOptions {
        format: Some("table[box](a,b,c)".into()),
        ..Default::default()
    };
    let rendered = gcloud_format::format_list(items, &opts);
    let lines: Vec<&str> = rendered.lines().collect();
    // Box borders have identical visible width on top and bottom
    assert_eq!(
        lines.first().unwrap().chars().count(),
        lines.last().unwrap().chars().count()
    );

    // 2. `yaml[version=1.1]` quotes `yes`/`no`/`on`/`off`
    let y11 = gcloud_format::format_single(
        &serde_json::json!({"k": "yes", "k2": "off"}),
        &gcloud_format::DisplayOptions {
            format: Some("yaml[version=1.1]".into()),
            ..Default::default()
        },
    );
    assert!(y11.contains("'yes'") && y11.contains("'off'"), "y11={y11}");

    // 3. Filter: lookaround regex via fancy-regex, PEP 515 underscores, bare/trailing `-`, `?` key rejected
    let flt_items = vec![
        serde_json::json!({"name": "foo1", "count": 1000}),
        serde_json::json!({"name": "bar2", "count": 2000}),
    ];
    let mut f1 = flt_items.clone();
    gcloud_format::filter::filter_items(&mut f1, "name~\"^(?!bar).*\"");
    assert_eq!(f1.len(), 1);
    assert_eq!(f1[0]["name"], "foo1");

    let mut f2 = flt_items.clone();
    gcloud_format::filter::filter_items(&mut f2, "count=1_000");
    assert_eq!(f2.len(), 1);
    assert_eq!(f2[0]["count"], 1000);

    let mut f3 = flt_items;
    gcloud_format::filter::filter_items(&mut f3, "-");
    assert_eq!(f3.len(), 2);

    assert!(gcloud_format::filter::validate_filter("?a=1").is_err());

    // 4. `Transform::Sub` zero-width stepping (`sub("", "-")` on `"ab"` -> `"-a-b-"`)
    let sub_out = gcloud_format::format_single(
        &serde_json::json!({"x": "ab"}),
        &gcloud_format::DisplayOptions {
            format: Some("value(x.sub('', '-'))".into()),
            ..Default::default()
        },
    );
    assert_eq!(sub_out.trim(), "-a-b-");

    // 5. `config list core/project/` -> `Section [core] has no property [project/].`
    let bad_prop = Command::new(bin())
        .args(["config", "list", "core/project/"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bad_prop.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bad_prop.stderr)
            .contains("Section [core] has no property [project/]."),
        "stderr={}",
        String::from_utf8_lossy(&bad_prop.stderr)
    );

    // 6. `info --format=json` with `LC_ALL=C` emits `basic.locale = null`
    let info_c = Command::new(bin())
        .args(["info", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .unwrap();
    assert_eq!(info_c.status.code(), Some(0));
    let info_val: serde_json::Value = serde_json::from_slice(&info_c.stdout).unwrap();
    assert!(
        info_val
            .pointer("/basic/locale")
            .is_some_and(|v| v.is_null()),
        "info={info_val}"
    );

    // 7. `auth configure-docker` writes no trailing newline and emits expected stderr
    let home = new_tmp_dir("s3_home");
    let cfg_dock = Command::new(bin())
        .args([
            "auth",
            "configure-docker",
            "us-central1-docker.pkg.dev",
            "--quiet",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert_eq!(cfg_dock.status.code(), Some(0));
    let dock_err = String::from_utf8_lossy(&cfg_dock.stderr);
    assert!(
        dock_err.contains("Adding credentials for: us-central1-docker.pkg.dev")
            && dock_err.contains("Docker configuration file updated."),
        "stderr={dock_err}"
    );
    let dock_bytes = std::fs::read(home.join(".docker/config.json")).unwrap();
    assert!(
        !dock_bytes.ends_with(b"\n"),
        "config.json must not end with newline"
    );

    let _ = std::fs::remove_dir_all(&cfg);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn r29_s4_native_commands_bq_and_gsutil_parity() {
    let cfg = new_tmp_dir("s4");
    let link_dir = new_tmp_dir("s4_links");
    let bq_link = link_dir.join("bq");
    let gsutil_link = link_dir.join("gsutil");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(bin(), &bq_link).unwrap();
        std::os::unix::fs::symlink(bin(), &gsutil_link).unwrap();
    }

    // 1. Native URI & query parity: `dataproc jobs list --state-filter`, `dataflow jobs list --uri`,
    // `iam service-accounts list --uri` (`uniqueId`), `billing projects list` (`pageSize=100`).
    let (api_base, api_reqs, api_h) = spawn_mock_http(4, |req, _| {
        if req.path.contains("/jobs") && req.path.contains("v1/projects/") {
            (200, r#"{"jobs":[]}"#.into())
        } else if req.path.contains("v1b3/projects/") {
            (
                200,
                r#"{"jobs":[{"id":"j-1","name":"n1","location":"us-central1"}]}"#.into(),
            )
        } else if req.path.contains("/serviceAccounts") {
            (
                200,
                r#"{"accounts":[{"email":"sa@p.iam.gserviceaccount.com","uniqueId":"10001","name":"projects/p/serviceAccounts/sa@p.iam.gserviceaccount.com"}]}"#
                    .into(),
            )
        } else {
            (200, r#"{"projectBillingInfo":[]}"#.into())
        }
    });
    let dp = Command::new(bin())
        .args([
            "dataproc",
            "jobs",
            "list",
            "--project=p",
            "--region=us-central1",
            "--state-filter=inactive",
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATAPROC", &api_base)
        .output()
        .unwrap();
    assert_eq!(dp.status.code(), Some(0));

    let df = Command::new(bin())
        .args([
            "dataflow",
            "jobs",
            "list",
            "--project=p",
            "--region=us-central1",
            "--uri",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATAFLOW", &api_base)
        .output()
        .unwrap();
    assert_eq!(df.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&df.stdout).contains(&format!(
            "{api_base}v1b3/projects/p/locations/us-central1/jobs/j-1"
        )),
        "stdout={}",
        String::from_utf8_lossy(&df.stdout)
    );

    let iam_uri = Command::new(bin())
        .args(["iam", "service-accounts", "list", "--project=p", "--uri"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAM", &api_base)
        .output()
        .unwrap();
    assert_eq!(iam_uri.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&iam_uri.stdout).contains("/serviceAccounts/10001"),
        "stdout={}",
        String::from_utf8_lossy(&iam_uri.stdout)
    );

    let bill = Command::new(bin())
        .args([
            "billing",
            "projects",
            "list",
            "--billing-account=012345-6789AB-CDEF01",
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDBILLING", &api_base)
        .output()
        .unwrap();
    let _ = api_h.join();
    assert_eq!(bill.status.code(), Some(0));
    let recs = api_reqs.lock().unwrap();
    assert!(
        recs[0].path.contains("jobStateMatcher=NON_ACTIVE"),
        "path={}",
        recs[0].path
    );
    assert!(
        recs[3].path.contains("pageSize=100"),
        "path={}",
        recs[3].path
    );

    // 2. `bq`: `wait <job> 0` timeout, `update --expiration` rejected on dataset + `--default_table_expiration`,
    // `cp` overwrite prompt decline & sync completion stdout, `rm --model`/`--routine`, `head --format=sparse` + CSV guard, key-only labels.
    let (bq_base, bq_reqs, bq_h) = spawn_mock_http(7, |req, _| {
        if req.method == "GET" && req.path.contains("/jobs/j_run") {
            (200, r#"{"jobReference":{"projectId":"p","jobId":"j_run"},"status":{"state":"RUNNING"}}"#.into())
        } else if req.method == "PATCH" && req.path.contains("/datasets/ds1") {
            (
                200,
                r#"{"datasetReference":{"projectId":"p","datasetId":"ds1"}}"#.into(),
            )
        } else if req.method == "GET" && req.path.contains("/tables/dst") {
            (
                200,
                r#"{"tableReference":{"projectId":"p","datasetId":"ds1","tableId":"dst"}}"#.into(),
            )
        } else if req.method == "POST" && req.path.contains("/jobs") {
            (
                200,
                r#"{"jobReference":{"projectId":"p","jobId":"cp1"},"status":{"state":"DONE"}}"#
                    .into(),
            )
        } else if req.method == "DELETE" {
            (200, r#"{}"#.into())
        } else if req.method == "GET" && req.path.contains("/tables/t_rep/data") {
            (200, r#"{"rows":[{"f":[{"v":[{"v":"a"}]}]}]}"#.into())
        } else {
            (
                200,
                r#"{"schema":{"fields":[{"name":"tags","type":"STRING","mode":"REPEATED"}]}}"#
                    .into(),
            )
        }
    });

    // bq wait j_run 0 -> times out immediately with exit 1
    let bq_wait = Command::new(&bq_link)
        .args(["--api", &bq_base, "--project_id=p", "wait", "j_run", "0"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_eq!(bq_wait.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bq_wait.stderr)
            .contains("Wait timed out. Operation not finished, in state RUNNING"),
        "stderr={}",
        String::from_utf8_lossy(&bq_wait.stderr)
    );

    // bq update rejects --expiration on dataset; accepts --default_table_expiration + key-only label
    let bq_upd_bad = Command::new(&bq_link)
        .args([
            "--api",
            &bq_base,
            "--project_id=p",
            "update",
            "--expiration=60",
            "ds1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bq_upd_bad.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bq_upd_bad.stderr)
            .contains("Cannot specify --expiration with a dataset.")
    );

    let bq_upd_ok = Command::new(&bq_link)
        .args([
            "--api",
            &bq_base,
            "--project_id=p",
            "update",
            "--default_table_expiration=60",
            "--set_label=keyonly",
            "ds1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_eq!(bq_upd_ok.status.code(), Some(0));

    // bq cp without -f prompts and declines on 'n' (does NOT POST)
    let mut cp_child = Command::new(&bq_link)
        .args([
            "--api",
            &bq_base,
            "--project_id=p",
            "cp",
            "ds1.src",
            "ds1.dst",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    cp_child.stdin.take().unwrap().write_all(b"n\n").unwrap();
    let cp_dec = cp_child.wait_with_output().unwrap();
    assert_eq!(cp_dec.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&cp_dec.stderr).contains("already exists. Replace the table?"));

    // bq cp -f succeeds and prints completion line
    let cp_ok = Command::new(&bq_link)
        .args([
            "--api",
            &bq_base,
            "--project_id=p",
            "cp",
            "-f",
            "ds1.src",
            "ds1.dst",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_eq!(cp_ok.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&cp_ok.stdout),
        "Table 'p:ds1.src' successfully copied to 'p:ds1.dst'\n"
    );

    // bq rm -f --model / --routine
    let rm_m = Command::new(&bq_link)
        .args([
            "--api",
            &bq_base,
            "--project_id=p",
            "rm",
            "-f",
            "--model",
            "ds1.m1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert_eq!(rm_m.status.code(), Some(0));

    // bq head --format=csv rejects REPEATED column
    let head_csv = Command::new(&bq_link)
        .args([
            "--api",
            &bq_base,
            "--project_id=p",
            "--format=csv",
            "head",
            "ds1.t_rep",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    let _ = bq_h.join();
    assert_eq!(head_csv.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&head_csv.stderr).contains("Cannot print repeated/record field"),
        "stderr={}",
        String::from_utf8_lossy(&head_csv.stderr)
    );
    let brecs = bq_reqs.lock().unwrap();
    let upd_body: serde_json::Value = serde_json::from_str(&brecs[1].body).unwrap();
    assert_eq!(upd_body["defaultTableExpirationMs"], "60000");
    assert_eq!(upd_body["labels"]["keyonly"], "");
    assert!(
        brecs
            .iter()
            .any(|r| r.method == "DELETE" && r.path.contains("/models/m1"))
    );

    // 3. `gsutil`: `-u` userProject query param, `rm -I` rejects args, `hash` object name + md5-first,
    // `lifecycle set {}` -> null + stderr, `compose` inherits contentType + stderr.
    let rm_i = Command::new(&gsutil_link)
        .args(["rm", "-I", "gs://b/o"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(rm_i.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&rm_i.stderr).contains("No arguments allowed with the -I flag.")
    );

    let lc_file = cfg.join("empty_lc.json");
    std::fs::write(&lc_file, "{}").unwrap();
    let (gcs_base, gcs_reqs, gcs_h) = spawn_mock_http(4, |req, _| {
        if req.method == "GET" && req.path.contains("/o/dir%2Ff.txt") {
            (
                200,
                r#"{"name":"dir/f.txt","crc32c":"AAAAAA==","md5Hash":"1B2M2Y8AsgTpgAmY7PhCfg==","contentType":"text/csv"}"#.into(),
            )
        } else {
            (200, r#"{"name":"out"}"#.into())
        }
    });

    let ghash = Command::new(&gsutil_link)
        .args(["-u", "bill-p", "hash", "gs://b1/dir/f.txt"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gcs_base)
        .output()
        .unwrap();
    assert_eq!(ghash.status.code(), Some(0));
    let gh_out = String::from_utf8_lossy(&ghash.stdout);
    assert!(
        gh_out.starts_with("Hashes [base64] for dir/f.txt:\n"),
        "out={gh_out}"
    );
    let md5_pos = gh_out.find("Hash (md5):").unwrap();
    let crc_pos = gh_out.find("Hash (crc32c):").unwrap();
    assert!(md5_pos < crc_pos, "md5 must precede crc32c: {gh_out}");

    let glc = Command::new(&gsutil_link)
        .args([
            "-u",
            "bill-p",
            "lifecycle",
            "set",
            lc_file.to_str().unwrap(),
            "gs://b1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gcs_base)
        .output()
        .unwrap();
    assert_eq!(glc.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&glc.stderr)
            .contains("Setting lifecycle configuration on gs://b1/...")
    );

    let gcomp = Command::new(&gsutil_link)
        .args([
            "-u",
            "bill-p",
            "compose",
            "gs://b1/dir/f.txt",
            "gs://b1/out",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &gcs_base)
        .output()
        .unwrap();
    let _ = gcs_h.join();
    assert_eq!(gcomp.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&gcomp.stderr)
            .contains("Composing gs://b1/out from 1 component object(s).")
    );

    let grecs = gcs_reqs.lock().unwrap();
    assert!(
        grecs.iter().all(|r| r.path.contains("userProject=bill-p")),
        "reqs={grecs:?}"
    );
    let lc_body: serde_json::Value = serde_json::from_str(&grecs[1].body).unwrap();
    assert_eq!(lc_body, serde_json::json!({"lifecycle": null}));
    let comp_body: serde_json::Value = serde_json::from_str(&grecs[3].body).unwrap();
    assert_eq!(comp_body["destination"]["contentType"], "text/csv");

    let _ = std::fs::remove_dir_all(&cfg);
    let _ = std::fs::remove_dir_all(&link_dir);
}
