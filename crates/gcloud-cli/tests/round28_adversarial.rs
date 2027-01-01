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
        "gcloud-rs-r28-{tag}-{}-{}",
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
    headers: Vec<(String, String)>,
    body: String,
}

fn spawn_mock_http<F>(
    max_requests: usize,
    handler: F,
) -> (String, Arc<Mutex<Vec<RecordedReq>>>, thread::JoinHandle<()>)
where
    F: Fn(&RecordedReq, usize) -> (u16, String) + Send + 'static,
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
                    for l in lines {
                        if let Some((k, v)) = l.split_once(':') {
                            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
                        }
                    }
                    let body = if he <= buf.len() {
                        String::from_utf8_lossy(&buf[he..(he + content_len).min(buf.len())])
                            .into_owned()
                    } else {
                        String::new()
                    };
                    let req = RecordedReq {
                        method,
                        path,
                        headers,
                        body,
                    };
                    let (status, resp_body) = handler(&req, count);
                    rec_clone.lock().unwrap().push(req);
                    count += 1;
                    let resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nMetadata-Flavor: Google\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (format!("http://{addr}/"), recorded, handle)
}

#[test]
fn r28_s1_api_key_impersonation_and_cred_metric_wire_parity() {
    let cfg = new_tmp_dir("s1-apikey");
    let (base, reqs, handle) = spawn_mock_http(2, |req, _idx| {
        if req.path.contains(":generateAccessToken") {
            (
                200,
                r#"{"accessToken":"ya29.imp","expireTime":"2099-01-01T00:00:00Z"}"#.to_string(),
            )
        } else {
            (200, r#"{"projects":[]}"#.to_string())
        }
    });
    let out = Command::new(bin())
        .args([
            "projects",
            "list",
            "--page-size=5",
            "--impersonate-service-account=sa@proj.iam.gserviceaccount.com",
            "--log-http",
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.source")
        .env("CLOUDSDK_CORE_API_KEY", "MY_API_KEY")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &base,
        )
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAMCREDENTIALS", &base)
        .output()
        .unwrap();
    let _ = handle.join();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let recorded = reqs.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    // 1. iamcredentials call must NOT leak `key=MY_API_KEY` or `?alt=json` or `X-Google-Project-Override`
    assert!(
        !recorded[0].path.contains("key="),
        "api_key leaked to iamcredentials: {}",
        recorded[0].path
    );
    assert!(
        !recorded[0].path.contains("alt=json"),
        "unexpected alt=json on iamcredentials: {}",
        recorded[0].path
    );
    // 2. CRM call must have `key=MY_API_KEY` immediately after `alt=json`, header `X-Google-Project-Override: apikey`,
    //    AND `x-goog-api-client: cred-type/imp` even over static `CLOUDSDK_AUTH_ACCESS_TOKEN`
    assert!(
        recorded[1].path.contains("alt=json&key=MY_API_KEY&"),
        "api_key param order mismatch: {}",
        recorded[1].path
    );
    assert!(
        recorded[1]
            .headers
            .iter()
            .any(|(k, v)| k == "x-google-project-override" && v == "apikey"),
        "missing X-Google-Project-Override: apikey header: {:?}",
        recorded[1].headers
    );
    assert!(
        recorded[1]
            .headers
            .iter()
            .any(|(k, v)| k == "x-goog-api-client" && v.contains("cred-type/imp")),
        "missing cred-type/imp header: {:?}",
        recorded[1].headers
    );
    // 3. --log-http token URI response uses exact upstream redaction text & non-token JSON is not pretty-printed
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Body redacted: Contains oauth token. Set log_http_redact_token property to false to print the body of this response."),
        "token response redaction mismatch: {stderr}"
    );
    assert!(
        stderr.contains(r#"{"projects":[]}"#),
        "non-token single-line JSON should not be pretty-printed: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r28_s1_gce_universe_mismatch_and_revoke_guard() {
    let cfg = new_tmp_dir("s1-gce");
    let (base, _reqs, handle) = spawn_mock_http(20, |req, _idx| {
        if req.path.contains("/universe/universe-domain") {
            (200, "googleapis.com".to_string())
        } else if req.path.ends_with("/service-accounts/") {
            (
                200,
                "default/\n12345-compute@developer.gserviceaccount.com/\n".to_string(),
            )
        } else if req.path.ends_with("/email") {
            (
                200,
                "12345-compute@developer.gserviceaccount.com".to_string(),
            )
        } else if req.path.contains("/token") {
            (
                200,
                r#"{"access_token":"gce_tok_123","expires_in":3600,"token_type":"Bearer"}"#
                    .to_string(),
            )
        } else {
            (404, "not found".to_string())
        }
    });
    let host_port = base
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    // 1. Mismatched --universe-domain must fail closed and NEVER print gce_tok_123
    let out = Command::new(bin())
        .args([
            "auth",
            "print-access-token",
            "--universe-domain=other.univ",
            "--quiet",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_CHECK_GCE_METADATA", "true")
        .env("GCE_METADATA_HOST", &host_port)
        .env("GCE_METADATA_ROOT", &host_port)
        .env("GCE_METADATA_IP", &host_port)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("gce_tok_123"));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(r#"Your credentials are from "googleapis.com", but your [core/universe_domain] property is set to "other.univ""#),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 2. `gcloud auth revoke <gce-account>` must report exact GCE error even without credentials.db
    let rev = Command::new(bin())
        .args([
            "auth",
            "revoke",
            "12345-compute@developer.gserviceaccount.com",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_CHECK_GCE_METADATA", "true")
        .env("GCE_METADATA_HOST", &host_port)
        .env("GCE_METADATA_ROOT", &host_port)
        .env("GCE_METADATA_IP", &host_port)
        .output()
        .unwrap();
    let _ = handle.join();
    assert_eq!(rev.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&rev.stderr).contains("Cannot revoke GCE-provided credentials."),
        "stderr={}",
        String::from_utf8_lossy(&rev.stderr)
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r28_s2_declarative_async_wait_pem_yaml_object_and_synthesized_ops_wait() {
    let cfg = new_tmp_dir("s2-decl");
    // 1. YAML `async.method: wait` sends POST .../operations/op-1/wait
    {
        let (base, reqs, handle) = spawn_mock_http(2, |req, idx| {
            if idx == 0 {
                (
                    200,
                    format!(
                        r#"{{"name":"op-1","status":"RUNNING","selfLink":"{}compute/v1/projects/p/zones/us-central1-a/operations/op-1"}}"#,
                        req.headers
                            .iter()
                            .find(|(k, _)| k == "host")
                            .map(|(_, h)| format!("http://{h}/"))
                            .unwrap_or_default()
                    ),
                )
            } else {
                (200, r#"{"name":"op-1","status":"DONE"}"#.to_string())
            }
        });
        let out = Command::new(bin())
            .args([
                "compute",
                "future-reservations",
                "delete",
                "res1",
                "--zone=us-central1-a",
                "--project=p",
                "--quiet",
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base)
            .output()
            .unwrap();
        let _ = handle.join();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let recorded = reqs.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[1].method, "POST");
        assert!(
            recorded[1].path.contains("/operations/op-1/wait"),
            "expected POST .../wait, got: {} {}",
            recorded[1].method,
            recorded[1].path
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Delete request issued for: [res1]"),
            "stderr={stderr}"
        );
        assert!(stderr.contains("Deleted"), "stderr={stderr}");
    }

    // 2. Synthesized Python `api-gateway operations wait` polls until done: true
    {
        let (base, reqs, handle) = spawn_mock_http(2, |_req, idx| {
            if idx == 0 {
                (
                    200,
                    r#"{"name":"projects/p/locations/us-central1/operations/op1","done":false}"#
                        .to_string(),
                )
            } else {
                (
                    200,
                    r#"{"name":"projects/p/locations/us-central1/operations/op1","done":true}"#
                        .to_string(),
                )
            }
        });
        let out = Command::new(bin())
            .args([
                "api-gateway",
                "operations",
                "wait",
                "op1",
                "--location=us-central1",
                "--project=p",
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_APIGATEWAY", &base)
            .output()
            .unwrap();
        let _ = handle.join();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let recorded = reqs.lock().unwrap();
        assert_eq!(
            recorded.len(),
            2,
            "operations wait must poll until done:true"
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("done: true"));
    }

    // 3. `*PemCertificatesFilesList` reads PEM content & wraps in `{"pemCertificate": ...}`
    {
        let pem_path = cfg.join("cert.pem");
        std::fs::write(
            &pem_path,
            "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        let (base, reqs, handle) = spawn_mock_http(1, |_req, _| {
            (
                200,
                r#"{"name":"projects/p/locations/global/operations/op1","done":true}"#.to_string(),
            )
        });
        let out = Command::new(bin())
            .args([
                "certificate-manager",
                "trust-configs",
                "create",
                "tc1",
                "--location=global",
                "--project=p",
                &format!("--allowlisted-certificates={}", pem_path.display()),
                "--async",
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_CERTIFICATEMANAGER", &base)
            .output()
            .unwrap();
        let _ = handle.join();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let recorded = reqs.lock().unwrap();
        let body: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
        assert_eq!(
            body.pointer("/allowlistedCertificates/0/pemCertificate")
                .and_then(|v| v.as_str()),
            Some("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----")
        );
    }

    // 4. `arg_object` accepts YAML flow-mapping syntax (`{login: {scoreThreshold: 0.3}}`)
    {
        let (base, reqs, handle) = spawn_mock_http(1, |_req, _| {
            (200, r#"{"name":"projects/p/keys/k1"}"#.to_string())
        });
        let out = Command::new(bin())
            .args([
                "recaptcha",
                "keys",
                "create",
                "--project=p",
                "--display-name=k1",
                "--web",
                "--allow-all-domains",
                "--integration-type=score",
                "--default-score-threshold=0.5",
                "--action-score-thresholds={login: {scoreThreshold: 0.3}}",
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_RECAPTCHAENTERPRISE", &base)
            .output()
            .unwrap();
        let _ = handle.join();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let recorded = reqs.lock().unwrap();
        let body: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
        assert_eq!(
            body.pointer("/webSettings/challengeSettings/actionSettings/login/scoreThreshold")
                .and_then(|v| v.as_f64()),
            Some(0.3)
        );
    }

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r28_s4_functions_composer_app_tracks_and_iam_etag_prompt_and_storage_rm_stdin() {
    let cfg = new_tmp_dir("s4-cmds");
    // 1. `functions describe` defaults to v2 (and beta -> v2beta), NOT v1
    {
        let (base, reqs, handle) = spawn_mock_http(2, |_req, _| {
            (
                200,
                r#"{"name":"projects/p/locations/us-central1/functions/fn","environment":"GEN_2"}"#
                    .to_string(),
            )
        });
        for args in [
            vec![
                "functions",
                "describe",
                "fn",
                "--region=us-central1",
                "--project=p",
            ],
            vec![
                "beta",
                "functions",
                "describe",
                "fn",
                "--region=us-central1",
                "--project=p",
            ],
        ] {
            let out = Command::new(bin())
                .args(&args)
                .env("CLOUDSDK_CONFIG", &cfg)
                .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
                .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDFUNCTIONS", &base)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "stderr={}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let _ = handle.join();
        let recorded = reqs.lock().unwrap();
        assert!(
            recorded[0].path.starts_with("/v2/"),
            "GA path={}",
            recorded[0].path
        );
        assert!(
            recorded[1].path.starts_with("/v2beta/"),
            "BETA path={}",
            recorded[1].path
        );
    }

    // 2. `alpha composer` uses v1alpha2; `beta app describe` uses v1beta
    {
        let (base, reqs, handle) = spawn_mock_http(2, |_req, _| (200, r#"{}"#.to_string()));
        let o1 = Command::new(bin())
            .args([
                "alpha",
                "composer",
                "environments",
                "list",
                "--locations=us-central1",
                "--project=p",
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPOSER", &base)
            .output()
            .unwrap();
        assert!(o1.status.success());
        let o2 = Command::new(bin())
            .args(["beta", "app", "describe", "--project=p"])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_APPENGINE", &base)
            .output()
            .unwrap();
        assert!(o2.status.success());
        let _ = handle.join();
        let recorded = reqs.lock().unwrap();
        assert!(
            recorded[0].path.starts_with("/v1alpha2/"),
            "path={}",
            recorded[0].path
        );
        assert!(
            recorded[1].path.starts_with("/v1beta/"),
            "path={}",
            recorded[1].path
        );
    }

    // 3. `projects set-iam-policy` without etag prompts and aborts on `n` with 0 HTTP calls
    {
        let pol_path = cfg.join("pol_no_etag.json");
        std::fs::write(&pol_path, r#"{"bindings":[]}"#).unwrap();
        let mut child = Command::new(bin())
            .args([
                "projects",
                "set-iam-policy",
                "p",
                pol_path.to_str().unwrap(),
            ])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"n\n").unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Replace existing policy"),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 4. `storage rm -I` reads object URLs from stdin and deletes them
    {
        let (base, reqs, handle) = spawn_mock_http(1, |_req, _| (204, String::new()));
        let mut child = Command::new(bin())
            .args(["storage", "rm", "-I"])
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
            .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"gs://myb/a\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let _ = handle.join();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let recorded = reqs.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].method, "DELETE");
        assert!(recorded[0].path.contains("/b/myb/o/a"));
    }

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r28_s4_gsutil_mv_safety_rsync_checksum_and_bq_cp_flags() {
    let cfg = new_tmp_dir("s4-plugins");
    let gsutil_link = cfg.join("gsutil");
    let bq_link = cfg.join("bq");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(bin(), &gsutil_link).unwrap();
        std::os::unix::fs::symlink(bin(), &bq_link).unwrap();
    }

    // 1. `gsutil mv -n` MUST NOT delete source when dst already exists!
    let src = cfg.join("src.txt");
    let dst = cfg.join("dst.txt");
    std::fs::write(&src, "SRC_DATA").unwrap();
    std::fs::write(&dst, "EXISTING_DST").unwrap();
    let mv_n = Command::new(&gsutil_link)
        .args(["mv", "-n", src.to_str().unwrap(), dst.to_str().unwrap()])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(mv_n.status.success());
    assert!(src.exists(), "CRITICAL: gsutil mv -n deleted source file!");
    assert_eq!(std::fs::read_to_string(&dst).unwrap(), "EXISTING_DST");

    // 2. `gsutil mv -s STANDARD src dst` must fail and NOT delete decoy `./STANDARD`
    let decoy = cfg.join("STANDARD");
    std::fs::write(&decoy, "KEEP").unwrap();
    let mv_s = Command::new(&gsutil_link)
        .current_dir(&cfg)
        .args([
            "mv",
            "-s",
            "STANDARD",
            src.to_str().unwrap(),
            dst.to_str().unwrap(),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(mv_s.status.code(), Some(1));
    assert!(
        decoy.exists(),
        "CRITICAL: gsutil mv -s deleted decoy file STANDARD!"
    );

    // 3. `gsutil rsync -c` detects modified same-size files via CRC32C checksum
    let rsrc = cfg.join("rsrc");
    let rdst = cfg.join("rdst");
    std::fs::create_dir_all(&rsrc).unwrap();
    std::fs::create_dir_all(&rdst).unwrap();
    std::fs::write(rsrc.join("f.txt"), "NEW_DATA").unwrap();
    std::fs::write(rdst.join("f.txt"), "OLD_DATA").unwrap();
    let rs = Command::new(&gsutil_link)
        .args([
            "rsync",
            "-c",
            "--",
            rsrc.to_str().unwrap(),
            rdst.to_str().unwrap(),
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(
        rs.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&rs.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(rdst.join("f.txt")).unwrap(),
        "NEW_DATA"
    );

    // 4. `gsutil -- version` and `gsutil -?`
    let g_dd = Command::new(&gsutil_link)
        .args(["--", "version"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(g_dd.status.success());
    assert!(String::from_utf8_lossy(&g_dd.stdout).contains("gsutil version:"));
    let g_q = Command::new(&gsutil_link)
        .args(["-?"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(g_q.status.success());
    assert!(String::from_utf8_lossy(&g_q.stdout).contains("Usage: gsutil"));

    // 5. `bq cp` writeDisposition precedence & comma-separated source tables
    let (base, reqs, handle) = spawn_mock_http(2, |_req, _| {
        (
            200,
            r#"{"jobReference":{"projectId":"p","jobId":"j1"},"status":{"state":"DONE"}}"#
                .to_string(),
        )
    });
    let bq_cp_def = Command::new(&bq_link)
        .args([
            "--api",
            &base,
            "--project_id=p",
            "cp",
            "-f",
            "ds.t1,ds.t2",
            "ds.dst",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert!(
        bq_cp_def.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&bq_cp_def.stderr)
    );
    let bq_cp_fa = Command::new(&bq_link)
        .args([
            "--api",
            &base,
            "--project_id=p",
            "cp",
            "-f",
            "-a",
            "ds.t1",
            "ds.dst",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")
        .output()
        .unwrap();
    assert!(
        bq_cp_fa.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&bq_cp_fa.stderr)
    );
    let _ = handle.join();
    let recorded = reqs.lock().unwrap();
    let b0: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
    assert_eq!(
        b0.pointer("/configuration/copy/writeDisposition")
            .and_then(|v| v.as_str()),
        Some("WRITE_TRUNCATE")
    );
    assert_eq!(
        b0.pointer("/configuration/copy/sourceTables")
            .and_then(|v| v.as_array())
            .map(|a| a.len()),
        Some(2)
    );
    let b1: serde_json::Value = serde_json::from_str(&recorded[1].body).unwrap();
    assert_eq!(
        b1.pointer("/configuration/copy/writeDisposition")
            .and_then(|v| v.as_str()),
        Some("WRITE_APPEND")
    );

    // 6. `bq` validation errors pre-HTTP: missing global flag value, invalid billing tier, invalid wait secs
    let bq_miss = Command::new(&bq_link)
        .args(["--project_id"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bq_miss.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bq_miss.stderr).contains("Missing value for flag --project_id")
    );
    let bq_mbt = Command::new(&bq_link)
        .args(["query", "--maximum_billing_tier=abc", "SELECT 1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bq_mbt.status.code(), Some(1));
    let bq_wait = Command::new(&bq_link)
        .args(["wait", "j1", "notanumber"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(bq_wait.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bq_wait.stderr).contains("Invalid wait time: notanumber"));

    // 7. Non-GA `--help` NOTES exact disclaimer & alternate tracks (no self-ref, no preview)
    let alpha_help = Command::new(bin())
        .args(["alpha", "config", "list", "--help"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(alpha_help.status.success());
    let ah = String::from_utf8_lossy(&alpha_help.stdout);
    let notes_pos = ah.rfind("\nNOTES\n").expect("missing NOTES section");
    let notes = &ah[notes_pos..];
    assert!(notes.contains("This command is currently in alpha and might change without notice."));
    assert!(notes.contains("$ gcloud config list"));
    assert!(notes.contains("$ gcloud beta config list"));
    assert!(!notes.contains("$ gcloud alpha config list"));
    assert!(!notes.contains("$ gcloud preview config list"));

    // 8. `config virtualenv describe` exact missing error with config_dir path
    let ve = Command::new(bin())
        .args(["config", "virtualenv", "describe"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(ve.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&ve.stderr),
        format!(
            "ERROR: Virtual env does not exist at {}/virtenv.\n",
            cfg.display()
        )
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
