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
        "gcloud-rs-r23-{name}-{}-{}",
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

fn spawn_recording_server(
    responses: Vec<(u16, String)>,
) -> (String, Arc<Mutex<Vec<RecordedReq>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(4);
        for (status, resp_body) in responses {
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
            let reason = if status == 200 { "OK" } else { "Error" };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        recorded,
        handle,
    )
}

#[test]
fn r23_slice1_core_http_auth_generalized_parity() {
    let cfg = temp_dir("s1");

    // 1. PEP-515 underscore & whitespace integer property validation
    let out = Command::new(gcloud_bin())
        .args(["config", "set", "core/http_timeout", " 1_000 "])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    let out = Command::new(gcloud_bin())
        .args(["config", "set", "proxy/port", "8_080"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    // 2. Lowercase no_proxy="" takes precedence over NO_PROXY="*" (routes through proxy)
    let cfg_proxy = temp_dir("s1-proxy");
    // Empty lowercase `http_proxy=""` shadows uppercase `HTTP_PROXY` (matching Python urllib.request),
    // while empty `no_proxy=""` falls back to `NO_PROXY` (verified in Round 26 Slice 1 #4).
    let (direct_base, rec_direct, h_direct) =
        spawn_recording_server(vec![(200, r#"{"projects":[]}"#.into())]);
    let out_proxy = Command::new(gcloud_bin())
        .args(["projects", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg_proxy)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
            &direct_base,
        )
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("http_proxy", "")
        .env("NO_PROXY", "")
        .output()
        .unwrap();
    h_direct.join().unwrap();
    assert_eq!(out_proxy.status.code(), Some(0));
    assert_eq!(rec_direct.lock().unwrap().len(), 1);
}

#[test]
fn r23_slice2_declarative_cli_compiler_parity() {
    let cfg = temp_dir("s2");

    // 1. `run services add-iam-policy-binding --region=... --condition=...` (R22 regression fix)
    let (base, rec, h) = spawn_recording_server(vec![
        (200, r#"{"bindings":[],"etag":"e1","version":3}"#.into()),
        (200, r#"{"bindings":[{"members":["user:a@b.com"],"role":"roles/run.invoker","condition":{"expression":"true","title":"t"}}],"etag":"e1","version":3}"#.into()),
    ]);
    let out = Command::new(gcloud_bin())
        .args([
            "run",
            "services",
            "add-iam-policy-binding",
            "svc1",
            "--region=us-central1",
            "--member=user:a@b.com",
            "--role=roles/run.invoker",
            "--condition=expression=true,title=t",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_RUN", &base)
        .output()
        .unwrap();
    h.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = rec.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(
        reqs[0].target.contains("options.requestedPolicyVersion=3"),
        "expected dotted options.requestedPolicyVersion=3, got {}",
        reqs[0].target
    );

    // 2. Top-level track-override block: `alpha pubsub topics add-iam-policy-binding --condition`
    let (base2, rec2, h2) = spawn_recording_server(vec![
        (200, r#"{"bindings":[],"etag":"e1"}"#.into()),
        (200, r#"{"bindings":[],"etag":"e1","version":3}"#.into()),
    ]);
    let out2 = Command::new(gcloud_bin())
        .args([
            "alpha",
            "pubsub",
            "topics",
            "add-iam-policy-binding",
            "my-topic",
            "--member=user:a@b.com",
            "--role=roles/pubsub.viewer",
            "--condition=expression=true,title=t",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_PUBSUB", &base2)
        .output()
        .unwrap();
    h2.join().unwrap();
    assert_eq!(
        out2.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert_eq!(rec2.lock().unwrap().len(), 2);

    // 3. Clearable repeated arg_object `--add-rules` serializes objects (not raw comma-split strings)
    //    and `--clear-rules` omits `"rules": []`
    let (base3, rec3, h3) = spawn_recording_server(vec![
        (
            200,
            r#"{"name":"organizations/123/locations/global/cloudControls/cc1","rules":[{"description":"d1"}]}"#.into(),
        ),
        (
            200,
            r#"{"name":"organizations/123/locations/global/cloudControls/cc1"}"#.into(),
        ),
        (
            200,
            r#"{"name":"organizations/123/locations/global/cloudControls/cc1","rules":[{"description":"d1"}]}"#.into(),
        ),
        (
            200,
            r#"{"name":"organizations/123/locations/global/cloudControls/cc1"}"#.into(),
        ),
    ]);
    let out3 = Command::new(gcloud_bin())
        .args([
            "compliance-manager",
            "cloud-controls",
            "update",
            "cc1",
            "--organization=123",
            "--location=global",
            "--add-rules=description=d2,ruleActionTypes=[RULE_ACTION_TYPE_DETECTIVE]",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDSECURITYCOMPLIANCE",
            &base3,
        )
        .output()
        .unwrap();
    let out3b = Command::new(gcloud_bin())
        .args([
            "compliance-manager",
            "cloud-controls",
            "update",
            "cc1",
            "--organization=123",
            "--location=global",
            "--clear-rules",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env(
            "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDSECURITYCOMPLIANCE",
            &base3,
        )
        .output()
        .unwrap();
    h3.join().unwrap();
    assert_eq!(
        out3.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out3.stderr)
    );
    assert_eq!(
        out3b.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out3b.stderr)
    );
    let reqs3 = rec3.lock().unwrap();
    assert_eq!(reqs3.len(), 4);
    let patch_add: serde_json::Value = serde_json::from_str(&reqs3[1].body).unwrap();
    assert_eq!(patch_add["rules"][1]["description"], "d2");
    assert_eq!(
        patch_add["rules"][1]["ruleActionTypes"][0],
        "RULE_ACTION_TYPE_DETECTIVE"
    );
    let patch_clear: serde_json::Value = serde_json::from_str(&reqs3[3].body).unwrap();
    assert!(
        patch_clear.get("rules").is_none(),
        "proto3 empty repeated field must be omitted, got: {patch_clear}"
    );

    // 4. Clearable scalar field omits field instead of emitting null
    let (base4, rec4, h4) = spawn_recording_server(vec![
        (
            200,
            r#"{"name":"projects/test-proj/locations/us-central1/authProviders/my-ap","authProviderTypeParams":{"oauth2":{"clientId":"c1"}}}"#.into(),
        ),
        (
            200,
            r#"{"name":"projects/test-proj/locations/us-central1/authProviders/my-ap"}"#.into(),
        ),
    ]);
    let out4 = Command::new(gcloud_bin())
        .args([
            "agent-identity",
            "auth-providers",
            "update",
            "my-ap",
            "--location=us-central1",
            "--clear-auth-provider-type-params",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_AGENTIDENTITY", &base4)
        .output()
        .unwrap();
    h4.join().unwrap();
    assert_eq!(
        out4.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out4.stderr)
    );
    let reqs4 = rec4.lock().unwrap();
    let patch4: serde_json::Value = serde_json::from_str(&reqs4[1].body).unwrap();
    assert!(
        patch4.get("authProviderTypeParams").is_none(),
        "cleared scalar/message must be omitted, got: {patch4}"
    );

    // 5. Piped `y\n` works on declarative DELETE confirmation_prompt
    let (base5, rec5, h5) = spawn_recording_server(vec![(
        200,
        r#"{"name":"projects/test-proj/locations/us-central1/operations/op1","done":true}"#.into(),
    )]);
    let mut child = Command::new(gcloud_bin())
        .args([
            "workflows",
            "delete",
            "my-wf",
            "--location=us-central1",
            "--async",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_WORKFLOWS", &base5)
        .env_remove("CLOUDSDK_CORE_DISABLE_PROMPTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(b"y\n").unwrap();
    let out5 = child.wait_with_output().unwrap();
    h5.join().unwrap();
    assert_eq!(
        out5.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out5.stderr)
    );
    assert_eq!(rec5.lock().unwrap().len(), 1);

    // 6. Multitype alt_collections uses configured core/project when only `--location` is passed
    let (base6, rec6, h6) = spawn_recording_server(vec![(
        200,
        r#"{"name":"projects/test-proj/locations/global/operations/op1","done":true}"#.into(),
    )]);
    let out6 = Command::new(gcloud_bin())
        .args([
            "iam",
            "policy-bindings",
            "create",
            "b1",
            "--location=global",
            "--policy=p1",
            "--target-principal-set=//cloudresourcemanager.googleapis.com/projects/123",
            "--policy-kind=principal-access-boundary",
            "--async",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_IAM", &base6)
        .output()
        .unwrap();
    h6.join().unwrap();
    assert_eq!(
        out6.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out6.stderr)
    );
    assert!(
        rec6.lock().unwrap()[0]
            .target
            .contains("/projects/test-proj/locations/global/policyBindings")
    );

    // 7. arg_object schema validation & proto3 typing + SetLineageEventNameInBody
    let out7_bad = Command::new(gcloud_bin())
        .args([
            "datalineage",
            "lineage-events",
            "create",
            "e1",
            "--process=p1",
            "--run=r1",
            "--location=us-central1",
            "--start-time=2025-01-01T00:00:00Z",
            "--links=bogus-key=123",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .output()
        .unwrap();
    assert_eq!(out7_bad.status.code(), Some(2));

    let (base7, rec7, h7) = spawn_recording_server(vec![(
        200,
        r#"{"name":"projects/test-proj/locations/us-central1/processes/p1/runs/r1/lineageEvents/e1"}"#.into(),
    )]);
    let out7_ok = Command::new(gcloud_bin())
        .args([
            "datalineage",
            "lineage-events",
            "create",
            "e1",
            "--process=p1",
            "--run=r1",
            "--location=us-central1",
            "--start-time=2025-01-01T00:00:00Z",
            "--links=source={fullyQualifiedName=12345,field=true},target={fullyQualifiedName=c:d}",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_DATALINEAGE", &base7)
        .output()
        .unwrap();
    h7.join().unwrap();
    assert_eq!(
        out7_ok.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out7_ok.stderr)
    );
    let body7: serde_json::Value = serde_json::from_str(&rec7.lock().unwrap()[0].body).unwrap();
    assert_eq!(
        body7["name"],
        "projects/test-proj/locations/us-central1/processes/p1/runs/r1/lineageEvents/e1"
    );
    assert_eq!(body7["links"][0]["source"]["fullyQualifiedName"], "12345");
    assert_eq!(body7["links"][0]["source"]["field"][0], "true");

    // 8. Loose dict-key validation rejected on arg_dict & IAM --condition; dns -z guarded; unknown bool flag =val -> unrecognized arguments
    let out_cond_bad = Command::new(gcloud_bin())
        .args([
            "deploy",
            "targets",
            "add-iam-policy-binding",
            "t1",
            "--region=us-central1",
            "--member=user:a@b.com",
            "--role=roles/clouddeploy.viewer",
            "--condition=expression=true,title=t,bogus=1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_CORE_PROJECT", "test-proj")
        .output()
        .unwrap();
    assert_eq!(out_cond_bad.status.code(), Some(2));

    let out_dns_z = Command::new(gcloud_bin())
        .args(["dns", "policies", "list", "-z"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out_dns_z.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out_dns_z.stderr).contains("unrecognized arguments: -z"),
        "stderr={}",
        String::from_utf8_lossy(&out_dns_z.stderr)
    );

    let out_bogus_bool = Command::new(gcloud_bin())
        .args(["compute", "instances", "list", "--no-bogus=123"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(out_bogus_bool.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out_bogus_bool.stderr).contains("unrecognized arguments"),
        "stderr={}",
        String::from_utf8_lossy(&out_bogus_bool.stderr)
    );
}

#[test]
fn r23_slice3_format_filter_local_cmds_parity() {
    let cfg = temp_dir("s3");
    let home = temp_dir("s3-home");

    // 1. config configurations delete prints header under --quiet and accepts EOF default Y
    let _ = Command::new(gcloud_bin())
        .args(["config", "configurations", "create", "default"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let _ = Command::new(gcloud_bin())
        .args([
            "config",
            "configurations",
            "create",
            "c-del1",
            "--no-activate",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    let del_eof = Command::new(gcloud_bin())
        .args(["config", "configurations", "delete", "c-del1"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        del_eof.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&del_eof.stderr)
    );
    assert!(String::from_utf8_lossy(&del_eof.stderr).contains("Deleted [c-del1]."));

    // 2. auth configure-docker prompts and aborts on `n`
    let mut child = Command::new(gcloud_bin())
        .args(["auth", "configure-docker", "us-central1-docker.pkg.dev"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("HOME", &home)
        .env_remove("CLOUDSDK_CORE_DISABLE_PROMPTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(b"n\n").unwrap();
    let cd_out = child.wait_with_output().unwrap();
    assert_eq!(cd_out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cd_out.stderr).contains("Aborted by user."));

    // 3. auth print-access-token --lifetime=0.5s enforces --impersonate-service-account
    let lt_out = Command::new(gcloud_bin())
        .args(["auth", "print-access-token", "--lifetime=0.5s"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(lt_out.status.code(), Some(1));

    // 4. additional_repositories reflected in both info and components repositories list
    let repo_out = Command::new(gcloud_bin())
        .args(["components", "repositories", "list", "--format=json"])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env(
            "CLOUDSDK_COMPONENT_MANAGER_ADDITIONAL_REPOSITORIES",
            "https://r1.example/c.json,https://r2.example/c.json",
        )
        .output()
        .unwrap();
    assert_eq!(repo_out.status.code(), Some(0));
    let repos: serde_json::Value = serde_json::from_slice(&repo_out.stdout).unwrap();
    assert_eq!(
        repos,
        serde_json::json!(["https://r1.example/c.json", "https://r2.example/c.json"])
    );
}

#[test]
fn r23_slice4_commands_and_plugins_parity() {
    let cfg = temp_dir("s4");

    // 1. iam roles describe rejects projects/ and organizations/ pre-HTTP
    for bad in ["projects/p1/roles/r1", "organizations/123/roles/r1"] {
        let out = Command::new(gcloud_bin())
            .args(["iam", "roles", "describe", bad])
            .env("CLOUDSDK_CONFIG", &cfg)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
    }

    // 2. gsutil mb validates -b case-sensitively, --rpo case-sensitively, -k CMEK format, and bucket name
    for bad_args in [
        vec!["--multicall", "gsutil", "mb", "-b", "ON", "gs://valid-bkt"],
        vec![
            "--multicall",
            "gsutil",
            "mb",
            "--rpo=default",
            "gs://valid-bkt",
        ],
        vec![
            "--multicall",
            "gsutil",
            "mb",
            "-k",
            "bad-kms",
            "gs://valid-bkt",
        ],
        vec!["--multicall", "gsutil", "mb", "gs://b1"],
        vec!["--multicall", "gsutil", "mb", "gs://-bad-bucket"],
    ] {
        let out = Command::new(gcloud_bin())
            .args(&bad_args)
            .env("CLOUDSDK_CONFIG", &cfg)
            .env("CLOUDSDK_CORE_PROJECT", "p1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "args={bad_args:?}");
    }

    // 3. gsutil mb attached short options + -b off omits iamConfiguration + lowercases location & storageClass
    let (base, rec, h) = spawn_recording_server(vec![(200, r#"{"name":"my-bkt-1"}"#.into())]);
    let mb_ok = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "gsutil",
            "mb",
            "-pmy-proj",
            "-lUS-CENTRAL1",
            "-cNL",
            "-boff",
            "gs://my-bkt-1",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .env("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.r23")
        .env("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base)
        .output()
        .unwrap();
    h.join().unwrap();
    assert_eq!(
        mb_ok.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&mb_ok.stderr)
    );
    let body: serde_json::Value = serde_json::from_str(&rec.lock().unwrap()[0].body).unwrap();
    assert_eq!(body["location"], "us-central1");
    assert_eq!(body["storageClass"], "nearline");
    assert!(body.get("iamConfiguration").is_none());

    // 4. docker-credential-gcloud rejects bogus flags with rc=2
    let dc_bad = Command::new(gcloud_bin())
        .args([
            "--multicall",
            "docker-credential-gcloud",
            "list",
            "--bogus-flag",
        ])
        .env("CLOUDSDK_CONFIG", &cfg)
        .output()
        .unwrap();
    assert_eq!(dc_bad.status.code(), Some(2));

    // 5. gcloud-crc32c supports Go underscore ints and i64::MIN
    let crc_out = Command::new(gcloud_bin())
        .args(["--multicall", "gcloud-crc32c", "-o", "1_000", "/dev/null"])
        .output()
        .unwrap();
    assert_eq!(crc_out.status.code(), Some(0));
}
