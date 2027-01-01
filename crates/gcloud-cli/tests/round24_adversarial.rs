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

fn temp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "gcloud-rs-r24-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct RecordedReq {
    method: String,
    target: String,
    headers: String,
    body: String,
}

type MockResp = (u16, String, Vec<(String, String)>);

fn spawn_recording_server(
    responses: Vec<MockResp>,
) -> (String, Arc<Mutex<Vec<RecordedReq>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(4);
        for (status, resp_body, extra_hdrs) in responses {
            let mut stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return,
                }
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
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
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':')
                                    && k.eq_ignore_ascii_case("content-length")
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
            let hdr_str = String::from_utf8_lossy(&buf[..he]).to_string();
            let body_str = String::from_utf8_lossy(&buf[he..]).to_string();
            let mut first = hdr_str.lines().next().unwrap_or("").split_whitespace();
            let method = first.next().unwrap_or("").to_string();
            let target = first.next().unwrap_or("").to_string();
            rec_clone.lock().unwrap().push(RecordedReq {
                method,
                target,
                headers: hdr_str,
                body: body_str,
            });
            let reason = match status {
                200 => "OK",
                302 => "Found",
                404 => "Not Found",
                _ => "Error",
            };
            let mut resp_hdrs = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp_body.len()
            );
            for (k, v) in extra_hdrs {
                resp_hdrs.push_str(&format!("{k}: {v}\r\n"));
            }
            resp_hdrs.push_str("\r\n");
            let _ = stream.write_all(resp_hdrs.as_bytes());
            let _ = stream.write_all(resp_body.as_bytes());
            let _ = stream.flush();
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        recorded,
        handle,
    )
}

fn run_gcloud(
    cfg: &PathBuf,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> std::process::Output {
    let mut cmd = Command::new(gcloud_bin());
    cmd.args(args)
        .env("CLOUDSDK_CONFIG", cfg)
        .env("NO_GCE_CHECK", "true")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE")
        .env_remove("CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE")
        .env_remove("GOOGLE_APPLICATION_CREDENTIALS")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("NO_PROXY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if let Some(input) = stdin_bytes {
        cmd.stdin(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(mut sin) = child.stdin.take() {
            let _ = sin.write_all(input);
        }
        child.wait_with_output().unwrap()
    } else {
        cmd.stdin(Stdio::null());
        cmd.output().unwrap()
    }
}

#[test]
fn r24_slice1_auth_and_core_hardening() {
    let cfg = temp_dir("s1-auth");
    let tok_file = cfg.join("tok.txt");
    std::fs::write(&tok_file, "file-tok\n").unwrap();

    // S1 #2: Whitespace-only CLOUDSDK_AUTH_ACCESS_TOKEN fails closed (never falls through to access_token_file)
    let out = run_gcloud(
        &cfg,
        &["auth", "print-access-token"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "   "),
            (
                "CLOUDSDK_AUTH_ACCESS_TOKEN_FILE",
                tok_file.to_str().unwrap(),
            ),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1));

    // S1 #3: ADC external_account_authorized_user forces refresh instead of returning pre-fetched token
    let eaau_path = cfg.join("eaau.json");
    std::fs::write(
        &eaau_path,
        r#"{"type":"external_account_authorized_user","token":"prefetched-tok","expiry":"2099-01-01T00:00:00Z","audience":"//iam.googleapis.com/locations/global/workforcePools/p/providers/pr"}"#,
    )
    .unwrap();
    let out = run_gcloud(
        &cfg,
        &["auth", "application-default", "print-access-token"],
        &[(
            "GOOGLE_APPLICATION_CREDENTIALS",
            eaau_path.to_str().unwrap(),
        )],
        None,
    );
    assert_eq!(out.status.code(), Some(1));

    // S1 #4: external_account executable validates interactive_timeout_millis [30_000, 1_800_000]
    let exec_cred = cfg.join("exec.json");
    std::fs::write(
        &exec_cred,
        r#"{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","token_url":"http://127.0.0.1:1/sts","credential_source":{"executable":{"command":"true","interactive_timeout_millis":1000}}}"#,
    )
    .unwrap();
    let out = run_gcloud(
        &cfg,
        &["auth", "application-default", "print-access-token"],
        &[
            ("GOOGLE_EXTERNAL_ACCOUNT_ALLOW_EXECUTABLES", "1"),
            (
                "GOOGLE_APPLICATION_CREDENTIALS",
                exec_cred.to_str().unwrap(),
            ),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("30 seconds and 30 minutes"),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    // S1 #5 & #6: external_account follows 302 redirect on credential_source.url, preserves text newline,
    // and appends openid + userinfo.email scopes on ADC --scopes
    let (base, recorded, handle) = spawn_recording_server(vec![
        (
            302,
            String::new(),
            vec![("Location".into(), "/real-tok".into())],
        ),
        (200, "subj-tok\n".to_string(), vec![]),
        (
            200,
            r#"{"access_token":"sts-tok-24","expires_in":3600}"#.to_string(),
            vec![],
        ),
    ]);
    let wif = cfg.join("wif.json");
    std::fs::write(
        &wif,
        format!(
            r#"{{"type":"external_account","audience":"//iam.googleapis.com/projects/1/locations/global/workloadIdentityPools/p/providers/pr","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","token_url":"{base}sts","credential_source":{{"url":"{base}redir-tok"}}}}"#
        ),
    )
    .unwrap();
    let out = run_gcloud(
        &cfg,
        &[
            "auth",
            "application-default",
            "print-access-token",
            "--scopes=https://www.googleapis.com/auth/devstorage.read_only",
        ],
        &[("GOOGLE_APPLICATION_CREDENTIALS", wif.to_str().unwrap())],
        None,
    );
    let _ = handle.join();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "sts-tok-24\n");
    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].target, "/redir-tok");
    assert_eq!(reqs[1].target, "/real-tok");
    assert!(
        reqs[2].body.contains("subject_token=subj-tok%0A"),
        "body={}",
        reqs[2].body
    );
    assert!(
        reqs[2].body.contains("openid") && reqs[2].body.contains("userinfo.email"),
        "body={}",
        reqs[2].body
    );

    // S1 #7-#12: config validators (huge ints, Unicode digits, PEP-515 durations, untrimmed universe,
    // storage_grpc tail, CRLF values, whitespace-only proxy/address)
    for args in [
        vec!["config", "set", "core/max_log_days", "99999999999999999999"],
        vec![
            "config",
            "set",
            "grpc/max_metadata_size",
            "99999999999999999999",
        ],
        vec!["config", "set", "core/max_log_days", "١٢"],
        vec!["config", "set", "access_context_manager/policy", "١٢"],
        vec![
            "config",
            "set",
            "storage/parallel_composite_upload_component_size",
            "١٠MiB",
        ],
        vec!["config", "set", "builds/timeout", "1_0"],
        vec!["config", "set", "proxy/password", "line1\r\nline2"],
    ] {
        let o = run_gcloud(&cfg, &args, &[], None);
        assert_eq!(
            o.status.code(),
            Some(0),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    for bad in [
        vec!["config", "set", "core/universe_domain", " example.com "],
        vec![
            "config",
            "set",
            "api_endpoint_overrides/storage_grpc",
            "dns:///example.com?/",
        ],
        vec![
            "config",
            "set",
            "api_endpoint_overrides/storage_grpc",
            "dns:///example.com//",
        ],
    ] {
        let o = run_gcloud(&cfg, &bad, &[], None);
        assert_eq!(o.status.code(), Some(1), "bad={bad:?} should fail");
    }
    let o_proxy = run_gcloud(
        &cfg,
        &["projects", "list"],
        &[
            ("CLOUDSDK_PROXY_ADDRESS", "   "),
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "tok"),
            ("CLOUDSDK_CORE_DRY_RUN", "1"),
        ],
        None,
    );
    assert_eq!(o_proxy.status.code(), Some(1));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r24_slice2_declarative_and_compiler_fixes() {
    let cfg = temp_dir("s2-decl");
    let tok = cfg.join("tok.txt");
    std::fs::write(&tok, "test-tok\n").unwrap();

    // S2 #1 + #3: RBE arg_object accepts YAML json_name aliases & rejects invalid int64
    let (base, recorded, handle) =
        spawn_recording_server(vec![(200, r#"{"name":"operations/op1"}"#.into(), vec![])]);
    let o = run_gcloud(
        &cfg,
        &[
            "alpha",
            "remote-build-execution",
            "worker-pools",
            "create",
            "wp1",
            "--project=p1",
            "--instance=i1",
            "--worker-count=1",
            "--async",
            "--backup-vm-instance-spec=machine-type=e2-standard-2,disk-size=100",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_REMOTEBUILDEXECUTION",
                &base,
            ),
        ],
        None,
    );
    let _ = handle.join();
    assert_eq!(
        o.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o.stderr)
    );
    let body: serde_json::Value = serde_json::from_str(&recorded.lock().unwrap()[0].body).unwrap();
    assert_eq!(
        body["workerPool"]["workerConfig"]["backupVmInstanceSpecs"][0]["diskSizeGb"],
        "100"
    );
    assert_eq!(
        body["workerPool"]["workerConfig"]["backupVmInstanceSpecs"][0]["machineType"],
        "e2-standard-2"
    );

    // S2 #3: invalid int64 rejected pre-HTTP
    let bad_int = run_gcloud(
        &cfg,
        &[
            "alpha",
            "remote-build-execution",
            "worker-pools",
            "create",
            "wp1",
            "--project=p1",
            "--instance=i1",
            "--worker-count=1",
            "--async",
            "--backup-vm-instance-spec=machine-type=e2-standard-2,disk-size=notanint",
        ],
        &[],
        None,
    );
    assert_eq!(bad_int.status.code(), Some(2));

    // S2 #1 required key + #2 file input & custom delimiter + #3 non-object message rejection
    let bad_req = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "lineage-events",
            "create",
            "ev1",
            "--project=p1",
            "--run=r1",
            "--process=pr1",
            "--location=us-central1",
            "--start-time=2026-06-19T10:00:00Z",
            "--links=source={fullyQualifiedName=foo}",
        ],
        &[],
        None,
    );
    assert_eq!(bad_req.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad_req.stderr).contains("target"));

    let bad_nonobj = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "lineage-events",
            "create",
            "ev1",
            "--project=p1",
            "--run=r1",
            "--process=pr1",
            "--location=us-central1",
            "--start-time=2026-06-19T10:00:00Z",
            "--links=source=notanobject,target={fullyQualifiedName=bar}",
        ],
        &[],
        None,
    );
    assert_eq!(bad_nonobj.status.code(), Some(2));

    let links_json = cfg.join("links.json");
    std::fs::write(
        &links_json,
        r#"[{"source":{"fullyQualifiedName":"s1"},"target":{"fullyQualifiedName":"t1"}}]"#,
    )
    .unwrap();
    let (dl_base, dl_rec, dl_h) = spawn_recording_server(vec![
        (200, r#"{"name":"ev1"}"#.into(), vec![]),
        (200, r#"{"name":"ev2"}"#.into(), vec![]),
        (
            200,
            r#"{"name":"projects/p1/locations/us-central1/processes/processes"}"#.into(),
            vec![],
        ),
        (
            200,
            r#"{"lineageEvents":[{"name":"e1"},{"name":"e2"}],"nextPageToken":"tok2"}"#.into(),
            vec![],
        ),
        (200, r#"{"lineageEvents":[{"name":"e3"}]}"#.into(), vec![]),
    ]);
    let o_file = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "lineage-events",
            "create",
            "ev1",
            "--project=p1",
            "--run=r1",
            "--process=pr1",
            "--location=us-central1",
            "--start-time=2026-06-19T10:00:00Z",
            &format!("--links={}", links_json.display()),
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATALINEAGE", &dl_base),
        ],
        None,
    );
    assert_eq!(
        o_file.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_file.stderr)
    );
    let o_delim = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "lineage-events",
            "create",
            "ev2",
            "--project=p1",
            "--run=r1",
            "--process=pr1",
            "--location=us-central1",
            "--start-time=2026-06-19T10:00:00Z",
            "--links=^:^source={fullyQualifiedName=s1}:target={fullyQualifiedName=t1}",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATALINEAGE", &dl_base),
        ],
        None,
    );
    assert_eq!(
        o_delim.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_delim.stderr)
    );
    // S2 #13: body_name_mode=full appends /processes even when leaf == collection segment
    let o_proc = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "processes",
            "create",
            "processes",
            "--project=p1",
            "--location=us-central1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATALINEAGE", &dl_base),
        ],
        None,
    );
    assert_eq!(
        o_proc.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_proc.stderr)
    );
    // S2 #16: pageSize clamped to remaining --limit across pages
    let o_page = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "lineage-events",
            "list",
            "--project=p1",
            "--run=r1",
            "--process=pr1",
            "--location=us-central1",
            "--page-size=2",
            "--limit=3",
            "--format=json",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATALINEAGE", &dl_base),
        ],
        None,
    );
    let _ = dl_h.join();
    assert_eq!(
        o_page.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_page.stderr)
    );
    let dl_reqs = dl_rec.lock().unwrap();
    let proc_body: serde_json::Value = serde_json::from_str(&dl_reqs[2].body).unwrap();
    assert_eq!(
        proc_body["name"],
        "projects/p1/locations/us-central1/processes/processes"
    );
    assert!(
        dl_reqs[3].target.contains("pageSize=2"),
        "t={}",
        dl_reqs[3].target
    );
    assert!(
        dl_reqs[4].target.contains("pageSize=1"),
        "t={}",
        dl_reqs[4].target
    );

    // S2 #4: recaptcha arg_object map merges into JSON Object with float scoreThreshold
    let (rc_base, rc_rec, rc_h) = spawn_recording_server(vec![(
        200,
        r#"{"name":"projects/p1/keys/k1"}"#.into(),
        vec![],
    )]);
    let o_rc = run_gcloud(
        &cfg,
        &[
            "recaptcha",
            "keys",
            "create",
            "--project=p1",
            "--display-name=k1",
            "--web",
            "--allow-all-domains",
            "--integration-type=score",
            "--default-score-threshold=0.5",
            "--action-score-thresholds=login={\"scoreThreshold\": \"0.3\"}",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_RECAPTCHAENTERPRISE",
                &rc_base,
            ),
        ],
        None,
    );
    let _ = rc_h.join();
    assert_eq!(
        o_rc.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_rc.stderr)
    );
    let rc_body: serde_json::Value = serde_json::from_str(&rc_rec.lock().unwrap()[0].body).unwrap();
    assert_eq!(
        rc_body["webSettings"]["challengeSettings"]["actionSettings"]["login"]["scoreThreshold"],
        0.3
    );

    // S2 #5: alpha track v1alpha1 arg_object rejects unknown key & invalid enum
    let bad_redis_key = run_gcloud(
        &cfg,
        &[
            "alpha",
            "redis",
            "clusters",
            "create",
            "c1",
            "--project=p1",
            "--region=us-central1",
            "--async",
            "--zonal-failure-emulation-spec=zones=[us-central1-a],bogusKey=123",
        ],
        &[],
        None,
    );
    assert_eq!(bad_redis_key.status.code(), Some(2));
    let bad_redis_enum = run_gcloud(
        &cfg,
        &[
            "alpha",
            "redis",
            "clusters",
            "create",
            "c1",
            "--project=p1",
            "--region=us-central1",
            "--async",
            "--zonal-failure-emulation-spec=zones=[us-central1-a],errorSource=BOGUS_ENUM",
        ],
        &[],
        None,
    );
    assert_eq!(bad_redis_enum.status.code(), Some(2));

    // S2 #7, #8, #9, #14: redis instances create/update (JSON dict rejected, whitespace preserved,
    // int32 memorySizeGb integer, repeated --update-labels / --remove-labels, PEP-515 --size=1_0)
    let bad_json_labels = run_gcloud(
        &cfg,
        &[
            "redis",
            "instances",
            "create",
            "i1",
            "--project=p1",
            "--region=us-central1",
            "--async",
            "--labels={\"a\":\"1\"}",
        ],
        &[],
        None,
    );
    assert_eq!(bad_json_labels.status.code(), Some(2));

    let (rd_base, rd_rec, rd_h) = spawn_recording_server(vec![
        (200, r#"{"name":"operations/op1"}"#.into(), vec![]),
        (200, r#"{"name":"projects/p1/locations/us-central1/instances/i1","labels":{"x":"0","a":"old","b":"old2"}}"#.into(), vec![]),
        (200, r#"{"name":"operations/op2"}"#.into(), vec![]),
    ]);
    let o_rd_c = run_gcloud(
        &cfg,
        &[
            "redis",
            "instances",
            "create",
            "i1",
            "--project=p1",
            "--region=us-central1",
            "--async",
            "--size=1_0",
            "--redis-config=a= hello ",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_REDIS", &rd_base),
        ],
        None,
    );
    assert_eq!(
        o_rd_c.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_rd_c.stderr)
    );
    let o_rd_u = run_gcloud(
        &cfg,
        &[
            "redis",
            "instances",
            "update",
            "i1",
            "--project=p1",
            "--region=us-central1",
            "--update-labels=k1=v1",
            "--update-labels=k2=v2",
            "--remove-labels=a",
            "--remove-labels=b",
            "--async",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_REDIS", &rd_base),
        ],
        None,
    );
    let _ = rd_h.join();
    assert_eq!(
        o_rd_u.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_rd_u.stderr)
    );
    let rd_reqs = rd_rec.lock().unwrap();
    let rd_c_body: serde_json::Value = serde_json::from_str(&rd_reqs[0].body).unwrap();
    assert_eq!(rd_c_body["memorySizeGb"], 10);
    assert_eq!(rd_c_body["redisConfigs"]["a"], " hello ");
    let rd_u_body: serde_json::Value = serde_json::from_str(&rd_reqs[2].body).unwrap();
    assert_eq!(rd_u_body["labels"]["k1"], "v1");
    assert_eq!(rd_u_body["labels"]["k2"], "v2");
    assert_eq!(rd_u_body["labels"]["x"], "0");
    assert!(rd_u_body["labels"].get("a").is_none());
    assert!(rd_u_body["labels"].get("b").is_none());

    // S2 #12: organizations & resource-manager folders get-iam-policy hit exact collection & version
    let (crm_base, crm_rec, crm_h) = spawn_recording_server(vec![
        (200, r#"{"etag":"Bw=="}"#.into(), vec![]),
        (200, r#"{"etag":"Bw=="}"#.into(), vec![]),
    ]);
    let o_org = run_gcloud(
        &cfg,
        &["organizations", "get-iam-policy", "123456"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
                &crm_base,
            ),
        ],
        None,
    );
    assert_eq!(
        o_org.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_org.stderr)
    );
    let o_fld = run_gcloud(
        &cfg,
        &["resource-manager", "folders", "get-iam-policy", "123456"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
                &crm_base,
            ),
        ],
        None,
    );
    let _ = crm_h.join();
    assert_eq!(
        o_fld.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_fld.stderr)
    );
    let crm_reqs = crm_rec.lock().unwrap();
    assert_eq!(
        crm_reqs[0].target,
        "/v1/organizations/123456:getIamPolicy?alt=json"
    );
    assert_eq!(
        crm_reqs[1].target,
        "/v2/folders/123456:getIamPolicy?alt=json"
    );

    // S2 #10 + #11: pubsub topics remove-iam-policy-binding --condition=None omits empty bindings
    let (ps_base, ps_rec, ps_h) = spawn_recording_server(vec![
        (
            200,
            r#"{"bindings":[{"members":["user:a@b.com"],"role":"roles/viewer"}],"etag":"Bw=="}"#
                .into(),
            vec![],
        ),
        (200, r#"{"etag":"Bw=="}"#.into(), vec![]),
    ]);
    let o_ps = run_gcloud(
        &cfg,
        &[
            "alpha",
            "pubsub",
            "topics",
            "remove-iam-policy-binding",
            "t1",
            "--project=p1",
            "--member=user:a@b.com",
            "--role=roles/viewer",
            "--condition=None",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &ps_base),
        ],
        None,
    );
    let _ = ps_h.join();
    assert_eq!(
        o_ps.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o_ps.stderr)
    );
    let ps_set: serde_json::Value = serde_json::from_str(&ps_rec.lock().unwrap()[1].body).unwrap();
    assert!(
        ps_set["policy"].get("bindings").is_none(),
        "ps_set={ps_set}"
    );

    // S2 #15: --async=123 on non-async command & cross-track flag on native command
    let o_async = run_gcloud(
        &cfg,
        &[
            "datalineage",
            "lineage-events",
            "create",
            "ev1",
            "--async=123",
        ],
        &[],
        None,
    );
    assert_eq!(o_async.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o_async.stderr).contains("unrecognized arguments"));

    let o_track = run_gcloud(
        &cfg,
        &[
            "pubsub",
            "subscriptions",
            "create",
            "s1",
            "--topic=t1",
            "--bigtable-table",
        ],
        &[],
        None,
    );
    assert_eq!(o_track.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o_track.stderr).contains("unrecognized arguments"));

    let _ = std::fs::remove_dir_all(&cfg);
}

#[test]
fn r24_slice4_prompts_enums_secrets_and_plugins() {
    let cfg = temp_dir("s4-cmds");
    let tok = cfg.join("tok.txt");
    std::fs::write(&tok, "test-tok\n").unwrap();

    // S4 #1: Native destructive deletes prompt and abort on `n` with 0 HTTP calls
    let (base, recorded, handle) = spawn_recording_server(vec![]);
    let o_proj = run_gcloud(
        &cfg,
        &["projects", "delete", "my-proj"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
                &base,
            ),
        ],
        Some(b"n\n"),
    );
    assert_eq!(o_proj.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o_proj.stderr).contains("Your project will be deleted"));

    let o_vm = run_gcloud(
        &cfg,
        &[
            "compute",
            "instances",
            "delete",
            "vm1",
            "--zone=us-central1-a",
            "--project=my-proj",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base),
        ],
        Some(b"n\n"),
    );
    assert_eq!(o_vm.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o_vm.stderr).contains("Deletion aborted by user"));

    let o_sa = run_gcloud(
        &cfg,
        &[
            "iam",
            "service-accounts",
            "delete",
            "sa@p.iam.gserviceaccount.com",
            "--project=my-proj",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAM", &base),
        ],
        Some(b"n\n"),
    );
    assert_eq!(o_sa.status.code(), Some(1));

    let o_sp = run_gcloud(
        &cfg,
        &["spanner", "instances", "delete", "sp1", "--project=my-proj"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_SPANNER", &base),
        ],
        Some(b"n\n"),
    );
    assert_eq!(o_sp.status.code(), Some(1));

    let o_net = run_gcloud(
        &cfg,
        &["compute", "networks", "delete", "net1", "--project=my-proj"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_COMPUTE", &base),
        ],
        Some(b"n\n"),
    );
    assert_eq!(o_net.status.code(), Some(1));
    let _ = handle.join();
    assert_eq!(recorded.lock().unwrap().len(), 0);

    // S4 #2, #4, #5: strict case-sensitive enums, pubsub schema/encoding co-req, negative soft-delete-duration
    for bad in [
        vec![
            "dataflow",
            "jobs",
            "list",
            "--status=ACTIVE",
            "--region=us-central1",
            "--project=p1",
        ],
        vec![
            "iam",
            "service-accounts",
            "keys",
            "list",
            "--iam-account=a@p.iam.gserviceaccount.com",
            "--managed-by=USER",
            "--project=p1",
        ],
        vec![
            "iam",
            "service-accounts",
            "keys",
            "create",
            "/tmp/k.json",
            "--iam-account=a@p.iam.gserviceaccount.com",
            "--key-file-type=JSON",
            "--project=p1",
        ],
        vec![
            "compute",
            "instances",
            "delete",
            "vm1",
            "--zone=us-central1-a",
            "--delete-disks=ALL",
            "--quiet",
            "--project=p1",
        ],
        vec![
            "spanner",
            "instances",
            "create",
            "i1",
            "--config=c1",
            "--description=d",
            "--edition=standard",
            "--async",
            "--project=p1",
        ],
        vec![
            "spanner",
            "databases",
            "create",
            "db1",
            "--instance=i1",
            "--database-dialect=postgresql",
            "--async",
            "--project=p1",
        ],
        vec![
            "pubsub",
            "subscriptions",
            "create",
            "s1",
            "--topic=t1",
            "--expiration-period=NEVER",
            "--project=p1",
        ],
        vec![
            "pubsub",
            "topics",
            "create",
            "t1",
            "--schema=s1",
            "--message-encoding=bogus",
            "--project=p1",
        ],
        vec![
            "pubsub",
            "topics",
            "create",
            "t1",
            "--schema=s1",
            "--project=p1",
        ],
        vec![
            "pubsub",
            "topics",
            "create",
            "t1",
            "--message-encoding=json",
            "--project=p1",
        ],
        vec![
            "storage",
            "buckets",
            "create",
            "gs://my-new-b",
            "--soft-delete-duration=-5s",
            "--project=p1",
        ],
    ] {
        let o = run_gcloud(&cfg, &bad, &[], None);
        assert_eq!(
            o.status.code(),
            Some(2),
            "expected rc=2 for {bad:?}, stderr={}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    // S4 #3: secrets describe & versions access --location=global keeps locations/global/
    let (sm_base, sm_rec, sm_h) = spawn_recording_server(vec![
        (
            200,
            r#"{"name":"projects/p1/locations/global/secrets/s1"}"#.into(),
            vec![],
        ),
        (200, r#"{"payload":{"data":"aGk="}}"#.into(), vec![]),
    ]);
    let o_sm1 = run_gcloud(
        &cfg,
        &[
            "secrets",
            "describe",
            "s1",
            "--location=global",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_SECRETMANAGER", &sm_base),
        ],
        None,
    );
    assert_eq!(o_sm1.status.code(), Some(0));
    let o_sm2 = run_gcloud(
        &cfg,
        &[
            "secrets",
            "versions",
            "access",
            "1",
            "--secret=s1",
            "--location=global",
            "--project=p1",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN_FILE", tok.to_str().unwrap()),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_SECRETMANAGER", &sm_base),
        ],
        None,
    );
    let _ = sm_h.join();
    assert_eq!(o_sm2.status.code(), Some(0));
    let sm_reqs = sm_rec.lock().unwrap();
    assert_eq!(
        sm_reqs[0].target,
        "/v1/projects/p1/locations/global/secrets/s1?alt=json"
    );
    assert_eq!(
        sm_reqs[1].target,
        "/v1/projects/p1/locations/global/secrets/s1/versions/1:access?alt=json"
    );

    // S4 #8, #9, #10, #11: plugins (bq, gsutil, docker-credential-gcloud, git-credential-gcloud, gcloud-crc32c)
    assert_eq!(
        gcloud_plugins::bq::run_bq(&["--format=JSON".into(), "version".into()]),
        1
    );
    assert_eq!(
        gcloud_plugins::bq::run_bq(&["--project=myproj".into(), "version".into()]),
        1
    );
    assert_eq!(
        gcloud_plugins::bq::run_bq(&["--headless=yes".into(), "version".into()]),
        1
    );
    assert_eq!(gcloud_plugins::bq::run_bq(&["-h".into()]), 1);
    assert_eq!(gcloud_plugins::gsutil::run_gsutil(&["-h".into()]), 1);
    assert_eq!(
        gcloud_plugins::gsutil::run_gsutil(&["-o".into(), "badopt".into(), "version".into()]),
        1
    );
    assert_eq!(
        gcloud_plugins::docker_cred::run_docker_credential(
            &[
                "--quiet".into(),
                "list".into(),
                "--billing-project=foo".into()
            ],
            false
        ),
        0
    );
    assert_eq!(
        gcloud_plugins::crc32c::run_cli(&["-o".into(), " 1".into(), "-d".into(), "hello".into()]),
        2
    );

    let _ = std::fs::remove_dir_all(&cfg);
}
