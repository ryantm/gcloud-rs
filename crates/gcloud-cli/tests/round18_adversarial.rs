use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn gcloud_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_gcloud-rs"))
}

fn temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gcloud_rs_r18_{prefix}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type CapturedReq = (String, String, Vec<(String, String)>, String);
type MockResp = (u16, Vec<(String, String)>, String);

fn spawn_capture_server(
    responses: Vec<MockResp>,
) -> (
    String,
    Arc<Mutex<Vec<CapturedReq>>>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let captured: Arc<Mutex<Vec<CapturedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);

    let handle = std::thread::spawn(move || {
        for (status, hdrs, body) in responses {
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return,
                }
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_len: usize = 0;
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if header_end.is_none()
                            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            header_end = Some(pos + 4);
                            let hstr = String::from_utf8_lossy(&raw[..pos]);
                            for line in hstr.lines() {
                                if let Some((k, v)) = line.split_once(':')
                                    && k.eq_ignore_ascii_case("content-length")
                                {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if let Some(he) = header_end
                            && raw.len() >= he + content_len
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let he = header_end.unwrap_or(raw.len());
            let head = String::from_utf8_lossy(&raw[..he]).to_string();
            let req_body = String::from_utf8_lossy(&raw[he..]).to_string();
            let mut lines = head.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let mut req_hdrs = Vec::new();
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    req_hdrs.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
                }
            }
            cap_clone
                .lock()
                .unwrap()
                .push((method, path, req_hdrs, req_body));

            let reason = match status {
                200 => "OK",
                204 => "No Content",
                400 => "Bad Request",
                403 => "Forbidden",
                404 => "Not Found",
                _ => "Error",
            };
            let mut resp = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in hdrs {
                resp.push_str(&format!("{k}: {v}\r\n"));
            }
            resp.push_str("\r\n");
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
        }
    });

    (
        format!("http://127.0.0.1:{}", addr.port()),
        captured,
        handle,
    )
}

#[test]
fn round18_adc_revoke_ignores_google_application_credentials_env() {
    let cfg = temp_dir("adc_revoke_env");
    let custom_sa = cfg.join("precious-service-account.json");
    std::fs::write(
        &custom_sa,
        r#"{"type":"service_account","client_email":"sa@p.iam.gserviceaccount.com"}"#,
    )
    .unwrap();

    let out = Command::new(gcloud_bin())
        .args(["auth", "application-default", "revoke", "--quiet"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("GOOGLE_APPLICATION_CREDENTIALS", &custom_sa)
        .output()
        .unwrap();

    assert!(
        custom_sa.exists(),
        "GOOGLE_APPLICATION_CREDENTIALS file must NEVER be deleted by `auth application-default revoke`"
    );
    assert_eq!(out.status.code(), Some(0));
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_config_leading_slash_trailing_slash_and_unknown_section() {
    let cfg = temp_dir("cfg_slash");
    let set_ok = Command::new(gcloud_bin())
        .args(["config", "set", "/project", "my-proj-18"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(set_ok.status.code(), Some(0));

    let get_ok = Command::new(gcloud_bin())
        .args(["config", "get-value", "/project"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(get_ok.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&get_ok.stdout).trim(), "my-proj-18");

    let trailing = Command::new(gcloud_bin())
        .args(["config", "set", "core/", "x"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(trailing.status.code(), Some(1));

    let unknown_sec = Command::new(gcloud_bin())
        .args(["config", "set", "nonexistent_sec/foo", "bar"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(unknown_sec.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&unknown_sec.stderr)
            .contains("Section \"nonexistent_sec\" does not exist."),
        "stderr was: {}",
        String::from_utf8_lossy(&unknown_sec.stderr)
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_git_credential_no_ignore_unknown_on_store_and_blank_lines() {
    let cfg = temp_dir("git_cred");
    let mut child = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "git-credential-gcloud",
            "--no-ignore-unknown",
            "store",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"\nprotocol=https\nhost=github.com\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_ne!(
        out.status.code(),
        Some(0),
        "unknown host with --no-ignore-unknown must fail even on store"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_docker_credential_help_and_no_account_stdout() {
    let cfg = temp_dir("docker_cred");
    let help = Command::new(gcloud_bin())
        .args(["--multicall", "docker-credential-gcloud", "--help"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));

    let mut child = Command::new(gcloud_bin())
        .args(["--multicall", "docker-credential-gcloud", "get"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"https://example.invalid\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_ne!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("You do not currently have an active account selected"),
        "expected no-active-account error on stdout, got stdout={stdout:?}, stderr={:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_scheduler_jobs_list_requires_location() {
    let cfg = temp_dir("sched_loc");
    let (base, _cap, handle) =
        spawn_capture_server(vec![(200, vec![], r#"{"locations":[]}"#.to_string())]);
    let base_slash = format!("{base}/");
    let out = Command::new(gcloud_bin())
        .args(["scheduler", "jobs", "list", "--project=test-proj"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDSCHEDULER",
            &base_slash,
        )
        .output()
        .unwrap();
    let _ = handle.join();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Please use the location flag to manually specify a location."),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_bq_show_job_empty_ls_schema_and_query_jobs_insert() {
    let cfg = temp_dir("bq_r18");
    // 1. bq show -j renders 9-column Job table with trailing blank line
    let (base1, _cap1, h1) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{
            "kind":"bigquery#job",
            "id":"p1:US.job_1",
            "user_email":"u@example.com",
            "jobReference":{"projectId":"p1","jobId":"job_1","location":"US"},
            "configuration":{"query":{"query":"SELECT 1"},"labels":{"env":"dev"}},
            "status":{"state":"DONE"},
            "statistics":{"startTime":"1700000000000","endTime":"1700000002500","query":{"totalBytesProcessed":"1024","totalBytesBilled":"10485760","billingTier":1}}
        }"#
        .to_string(),
    )]);
    let show_j = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "bq",
            "--api",
            &base1,
            "show",
            "-j",
            "p1:US.job_1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .output()
        .unwrap();
    h1.join().unwrap();
    assert_eq!(show_j.status.code(), Some(0));
    let show_stdout = String::from_utf8_lossy(&show_j.stdout);
    assert!(
        show_stdout.starts_with("Job p1:US.job_1\n\n"),
        "got:\n{show_stdout}"
    );
    assert!(
        show_stdout.contains("Job Type")
            && show_stdout.contains("SUCCESS")
            && show_stdout.contains("10485760")
    );
    assert!(
        show_stdout.ends_with("\n\n"),
        "bq show must end with trailing blank line, got:\n{show_stdout:?}"
    );

    // 2. bq ls --format=json on empty dataset list prints empty stdout
    let (base2, _cap2, h2) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"kind":"bigquery#datasetList"}"#.to_string(),
    )]);
    let empty_ls = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "bq",
            "--api",
            &base2,
            "ls",
            "--format=json",
            "p1:",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .output()
        .unwrap();
    h2.join().unwrap();
    assert_eq!(empty_ls.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&empty_ls.stdout), "");

    // 3. bq show --schema on table without schema exits 1 with message
    let (base3, _cap3, h3) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"kind":"bigquery#table","id":"p1:ds.t1"}"#.to_string(),
    )]);
    let no_schema = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "bq",
            "--api",
            &base3,
            "show",
            "--schema",
            "p1:ds.t1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .output()
        .unwrap();
    h3.join().unwrap();
    assert_eq!(no_schema.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&no_schema.stderr)
            .contains("Unable to retrieve schema from specified table.")
    );

    // 4. bq query uses POST .../jobs (jobs.insert) then GET .../queries/{jobId}
    let (base4, cap4, h4) = spawn_capture_server(vec![
        (
            200,
            vec![],
            r#"{"kind":"bigquery#job","jobReference":{"projectId":"p1","jobId":"j42","location":"US"},"status":{"state":"DONE"}}"#.to_string(),
        ),
        (
            200,
            vec![],
            r#"{"kind":"bigquery#getQueryResultsResponse","jobComplete":true,"schema":{"fields":[{"name":"x","type":"INTEGER"}]},"rows":[{"f":[{"v":"7"}]}]}"#.to_string(),
        ),
    ]);
    let q_out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "bq",
            "--api",
            &base4,
            "--project_id=p1",
            "query",
            "--use_legacy_sql=false",
            "--format=json",
            "SELECT 7 AS x",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .output()
        .unwrap();
    h4.join().unwrap();
    assert_eq!(q_out.status.code(), Some(0));
    let reqs = cap4.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].0, "POST");
    assert!(reqs[0].1.contains("/projects/p1/jobs"), "got {}", reqs[0].1);
    assert_eq!(reqs[1].0, "GET");
    assert!(
        reqs[1].1.contains("/projects/p1/queries/j42"),
        "got {}",
        reqs[1].1
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_gsutil_cat_header_stderr_stat_continue_du_alignment_rb_and_rm() {
    let cfg = temp_dir("gsutil_r18");
    // 1. gsutil cat -h writes headers to stderr (with blank line between 2nd+) and body to stdout
    let (base1, _cap1, h1) = spawn_capture_server(vec![
        (200, vec![], "alpha\n".to_string()),
        (200, vec![], "beta\n".to_string()),
    ]);
    let cat_out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "gsutil",
            "cat",
            "-h",
            "gs://b1/a.txt",
            "gs://b1/b.txt",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env("STORAGE_EMULATOR_HOST", &base1)
        .output()
        .unwrap();
    h1.join().unwrap();
    assert_eq!(cat_out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&cat_out.stdout), "alpha\nbeta\n");
    assert_eq!(
        String::from_utf8_lossy(&cat_out.stderr),
        "==> gs://b1/a.txt <==\n\n==> gs://b1/b.txt <==\n"
    );

    // 2. gsutil stat on 404 + existing continues, prints No URLs matched to stderr, prints existing metadata with custom metadata, exits 1
    let (base2, _cap2, h2) = spawn_capture_server(vec![
        (404, vec![], r#"{"error":{"code":404,"message":"Not Found"}}"#.to_string()),
        (
            200,
            vec![],
            r#"{"name":"ok.txt","size":"12","contentType":"text/plain","cacheControl":"no-cache","metadata":{"k1":"v1"},"generation":"99","metageneration":"2","etag":"abc"}"#.to_string(),
        ),
    ]);
    let stat_out = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "gsutil",
            "stat",
            "gs://b1/missing.txt",
            "gs://b1/ok.txt#99",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env("STORAGE_EMULATOR_HOST", &base2)
        .output()
        .unwrap();
    h2.join().unwrap();
    assert_eq!(stat_out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&stat_out.stderr),
        "No URLs matched: gs://b1/missing.txt\n"
    );
    let stat_stdout = String::from_utf8_lossy(&stat_out.stdout);
    assert!(
        stat_stdout.starts_with("gs://b1/ok.txt#99:\n"),
        "got:\n{stat_stdout}"
    );
    assert!(
        stat_stdout.contains("Cache-Control:"),
        "got:\n{stat_stdout}"
    );
    assert!(stat_stdout.contains("Metadata:"), "got:\n{stat_stdout}");
    assert!(stat_stdout.contains("k1:"), "got:\n{stat_stdout}");

    // 3. gsutil du -s gs://b1/ strips trailing slash and uses :<11 + 2 spaces
    let (base3, _cap3, h3) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"items":[{"name":"a","size":"42"}]}"#.to_string(),
    )]);
    let du_out = Command::new(gcloud_bin())
        .args(["--multicall", "gsutil", "du", "-s", "gs://b1/"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env("STORAGE_EMULATOR_HOST", &base3)
        .output()
        .unwrap();
    h3.join().unwrap();
    assert_eq!(du_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&du_out.stdout),
        "42           gs://b1\n"
    );

    // 4. gsutil rb gs://b1 appends trailing / in stderr message
    let (base4, _cap4, h4) = spawn_capture_server(vec![(204, vec![], String::new())]);
    let rb_out = Command::new(gcloud_bin())
        .args(["--multicall", "gsutil", "rb", "gs://b1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env("STORAGE_EMULATOR_HOST", &base4)
        .output()
        .unwrap();
    h4.join().unwrap();
    assert_eq!(rb_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&rb_out.stderr),
        "Removing gs://b1/...\n"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_projects_create_and_services_enable_output_parity() {
    let cfg = temp_dir("proj_svc_r18");
    // services enable with already-done LRO and --format=json emits [] and empty stderr
    let (base1, _cap1, h1) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"name":"operations/op1","done":true}"#.to_string(),
    )]);
    let svc_out = Command::new(gcloud_bin())
        .args([
            "services",
            "enable",
            "pubsub.googleapis.com",
            "--project=p1",
            "--format=json",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_SERVICEUSAGE",
            format!("{base1}/"),
        )
        .output()
        .unwrap();
    h1.join().unwrap();
    assert_eq!(svc_out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&svc_out.stdout), "[]\n");
    assert_eq!(String::from_utf8_lossy(&svc_out.stderr), "");

    // projects create --no-enable-cloud-apis suppresses raw LRO stdout and emits progress on stderr
    let (base2, _cap2, h2) = spawn_capture_server(vec![(
        200,
        vec![],
        r#"{"name":"operations/cp.123","done":true}"#.to_string(),
    )]);
    let proj_out = Command::new(gcloud_bin())
        .args([
            "projects",
            "create",
            "my-new-proj-18",
            "--no-enable-cloud-apis",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            format!("{base2}/"),
        )
        .output()
        .unwrap();
    h2.join().unwrap();
    assert_eq!(proj_out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&proj_out.stdout), "");
    let perr = String::from_utf8_lossy(&proj_out.stderr);
    assert!(
        perr.contains(&format!(
            "Create in progress for [{base2}/v1/projects/my-new-proj-18]."
        )),
        "got: {perr}"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn round18_info_anonymize_scrubs_sdk_root() {
    let cfg = temp_dir("info_anon");
    let out = Command::new(gcloud_bin())
        .args(["info", "--anonymize"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("${SDK_ROOT}") || !stdout.contains("google-cloud-sdk"),
        "expected SDK root to be anonymized, got:\n{stdout}"
    );
    let comp = Command::new(gcloud_bin())
        .args([
            "components",
            "list",
            "--only-local-state",
            "--format=value(name)",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(comp.status.code(), Some(0));
    let names: Vec<String> = String::from_utf8_lossy(&comp.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert!(!names.is_empty());
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(
        names, sorted,
        "components list must be sorted by display name"
    );
    let _ = std::fs::remove_dir_all(&cfg);
}
