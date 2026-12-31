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
        "gcloud_rs_r20_{prefix}_{}_{}",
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
                    let req_str = String::from_utf8_lossy(&buf);
                    let first_line = req_str.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("").to_string();
                    let body = header_end
                        .map(|he| String::from_utf8_lossy(&buf[he..]).to_string())
                        .unwrap_or_default();
                    cap_c
                        .lock()
                        .unwrap()
                        .push(CapturedReq { method, path, body });
                    let (status, resp_body) = &responses[idx];
                    idx += 1;
                    let status_text = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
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
    (
        format!("http://127.0.0.1:{}/", addr.port()),
        captured,
        handle,
    )
}

fn run_gcloud(cfg: &PathBuf, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(gcloud_bin());
    cmd.args(args)
        .env("CLOUDSDK_CONFIG", cfg)
        .env("CLOUDSDK_CORE_DISABLE_PROMPTS", "1")
        .env_remove("CLOUDSDK_CORE_PROJECT")
        .env_remove("CLOUDSDK_CORE_ACCOUNT")
        .env_remove("CLOUDSDK_AUTH_ACCESS_TOKEN")
        .stdin(Stdio::null());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

#[test]
fn r20_ini_indented_section_and_options_not_continuation() {
    let cfg = temp_dir("ini_indent");
    let cfg_dir = cfg.join("configurations");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(cfg.join("active_config"), "default").unwrap();
    std::fs::write(
        cfg_dir.join("config_default"),
        "  [core]\n  project = my-indented-proj\n  account = user@example.com\n",
    )
    .unwrap();
    let out = run_gcloud(&cfg, &["config", "get-value", "core/project"], &[]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "my-indented-proj"
    );
}

#[test]
fn r20_iso_duration_date_month_and_time_days() {
    // Upstream `iso_duration.py`: 1 Gregorian month (30.43685 days -> 2629744s) + 2 minutes (120s)
    assert_eq!(
        gcloud_core::parse_duration_seconds("P1M2M", "s").unwrap(),
        2_629_864.0
    );
    assert_eq!(
        gcloud_core::parse_duration_seconds("PT1D", "s").unwrap(),
        86_400.0
    );
}

#[test]
fn r20_inframanager_no_underscore_env_ignored() {
    let cfg = temp_dir("infra_env");
    let out = run_gcloud(
        &cfg,
        &["config", "list", "--format=json"],
        &[("CLOUDSDK_INFRAMANAGER_LOCATION", "us-central1")],
    );
    assert_eq!(out.status.code(), Some(0));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(val.get("infra-manager").is_none());
    assert!(val.get("inframanager").is_none());
}

#[test]
fn r20_flags_file_rejects_null_list_and_map_entries() {
    let cfg = temp_dir("flags_file_null");
    let ff_list = cfg.join("null_list.yaml");
    std::fs::write(&ff_list, "--sort-by:\n  - name\n  - null\n").unwrap();
    let out = run_gcloud(
        &cfg,
        &[
            "config",
            "configurations",
            "list",
            &format!("--flags-file={}", ff_list.display()),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(2));

    let ff_map = cfg.join("null_map.yaml");
    std::fs::write(&ff_map, "--labels:\n  a: null\n").unwrap();
    let out2 = run_gcloud(
        &cfg,
        &[
            "projects",
            "list",
            &format!("--flags-file={}", ff_map.display()),
        ],
        &[],
    );
    assert_eq!(out2.status.code(), Some(2));
}

#[test]
fn r20_format_camel_snake_dict_slice_str_idx_and_transforms() {
    let res = serde_json::json!([{
        "projectId": "alpha-beta",
        "snake_field": "ok",
        "nestedMap": {"a": {"x": 1}, "b": {"x": 2}},
        "arr": [1, "x"],
        "obj": {"k": "v"},
        "flagBool": true,
        "num": 42,
        "dur": "P1Y2M3D",
        "naiveTs": "2026-01-15T12:00:00",
        "zone": "https://www.googleapis.com/compute/v1/projects/p/zones/us-central1-a",
        "createdAt": "2026-06-01T00:00:00Z"
    }]);
    let arr = res.as_array().unwrap().clone();

    // camelCase <-> snake_case lookup + dict[].x + str[0]/str[-1]
    let opts = gcloud_format::DisplayOptions {
        format: Some(
            "value(project_id,snakeField,nestedMap[].x,projectId[0],projectId[-1])".into(),
        ),
        default_format: "yaml".into(),
        ..Default::default()
    };
    let s = gcloud_format::format_list(arr.clone(), &opts);
    assert_eq!(s, "alpha-beta\tok\t1;2\ta\ta\n");

    // Escaped backreference in sub() and escaped quotes in yesno()
    let opts2 = gcloud_format::DisplayOptions {
        format: Some(
            r#"value(projectId.sub("([a-z]+)-([a-z]+)", "\\2_\\1"), flagBool.yesno(yes="it\"s", no="n\\a"))"#
                .into(),
        ),
        default_format: "yaml".into(),
        ..Default::default()
    };
    assert_eq!(
        gcloud_format::format_list(arr.clone(), &opts2),
        "beta_alpha\tit\"s\n"
    );

    // Empty labels suppress headings on table, table[box], and csv
    for (fmt, expected) in [
        ("table(num:label='')", "42\n"),
        ("table[box](num:label='')", "┌────┐\n│ 42 │\n└────┘\n"),
        ("csv(num:label='')", "42\n"),
    ] {
        let o = gcloud_format::DisplayOptions {
            format: Some(fmt.into()),
            default_format: "yaml".into(),
            ..Default::default()
        };
        assert_eq!(gcloud_format::format_list(arr.clone(), &o), expected);
    }

    // Object/Array repr in table & list; unquoted top-level string in object
    let o_tbl = gcloud_format::DisplayOptions {
        format: Some("table(arr, obj)".into()),
        default_format: "yaml".into(),
        ..Default::default()
    };
    assert_eq!(
        gcloud_format::format_list(arr.clone(), &o_tbl),
        "ARR       OBJ\n[1, 'x']  {'k': 'v'}\n"
    );
    let o_str = gcloud_format::DisplayOptions {
        format: Some("object".into()),
        default_format: "yaml".into(),
        ..Default::default()
    };
    assert_eq!(
        gcloud_format::format_list(vec![serde_json::json!("hello")], &o_str),
        "hello"
    );

    // Transforms: duration P1Y2M3D, sort dict, float bool, split/regex non-string, date tz_default
    let o_tr = gcloud_format::DisplayOptions {
        format: Some(
            "value(dur.duration(), flagBool.float(), flagBool.split(), flagBool.regex('T'), naiveTs.date(format='%Y-%m-%dT%H:%M:%S%Oz', tz_default='America/New_York', tz='UTC'))"
                .into(),
        ),
        default_format: "yaml".into(),
        ..Default::default()
    };
    assert_eq!(
        gcloud_format::format_list(arr.clone(), &o_tr),
        "P1Y2M3D\t1.0\t\t\t2026-01-15T17:00:00+00:00\n"
    );

    // Filter: zone URI basename matching (including !=) and date-only / relative duration
    assert!(gcloud_format::filter::matches_filter(
        &arr[0],
        "zone=us-central1-a"
    ));
    assert!(!gcloud_format::filter::matches_filter(
        &arr[0],
        "zone!=us-central1-a"
    ));
    assert!(gcloud_format::filter::matches_filter(
        &arr[0],
        "createdAt>2026-01-01"
    ));
    assert!(gcloud_format::filter::matches_filter(
        &arr[0],
        "createdAt<+P1000D"
    ));
}

#[test]
fn r20_auth_activate_sa_rejects_password_flags_on_json() {
    let cfg = temp_dir("sa_pw");
    let key = cfg.join("sa.json");
    std::fs::write(&key, r#"{"type":"service_account"}"#).unwrap();
    let out = run_gcloud(
        &cfg,
        &[
            "auth",
            "activate-service-account",
            &format!("--key-file={}", key.display()),
            "--prompt-for-password",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn r20_info_json_locale_path_and_env_proxy_schema() {
    let cfg = temp_dir("info_json");
    let out = run_gcloud(
        &cfg,
        &["info", "--format=json"],
        &[("HTTPS_PROXY", "http://alice:secret@proxy.example.com:8080")],
    );
    assert_eq!(out.status.code(), Some(0));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(val.pointer("/basic/locale").unwrap().is_array());
    assert!(val.pointer("/installation/path").unwrap().is_array());
    assert!(val.pointer("/installation/python_path").unwrap().is_array());
    assert_eq!(
        val.pointer("/env_proxy/address").unwrap(),
        "proxy.example.com"
    );
    assert_eq!(val.pointer("/env_proxy/port").unwrap(), 8080);
    assert_eq!(val.pointer("/env_proxy/username").unwrap(), "alice");
    assert_eq!(val.pointer("/env_proxy/type").unwrap(), "http");
}

#[test]
fn r20_emulators_env_unset_json_retains_env_yaml_values() {
    let cfg = temp_dir("emu_unset");
    let data_dir = cfg.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(
        data_dir.join("env.yaml"),
        "DATASTORE_EMULATOR_HOST: localhost:8081\n",
    )
    .unwrap();
    let out = run_gcloud(
        &cfg,
        &[
            "beta",
            "emulators",
            "datastore",
            "env-unset",
            &format!("--data-dir={}", data_dir.display()),
            "--format=json",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(0));
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["DATASTORE_EMULATOR_HOST"], "localhost:8081");
}

#[test]
fn r20_orgs_describe_by_domain_uses_search() {
    let cfg = temp_dir("org_domain");
    let (base, captured, handle) = spawn_mock_http(vec![(
        200,
        r#"{"organizations":[{"name":"organizations/12345","displayName":"example.com"}]}"#.into(),
    )]);
    let out = run_gcloud(
        &cfg,
        &["organizations", "describe", "example.com", "--format=json"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test"),
            (
                "CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDRESOURCEMANAGER",
                &base,
            ),
        ],
    );
    let _ = handle.join();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["name"], "organizations/12345");
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "POST");
    assert!(reqs[0].path.contains("/v1/organizations:search"));
    assert!(reqs[0].body.contains("domain:example.com"));
}

#[test]
fn r20_secrets_versions_access_verifies_crc32c() {
    let cfg = temp_dir("sec_crc");
    // "hello" in base64 is "aGVsbG8=", real CRC32C is 2615862666; send a bad CRC32C!
    let (base, _, handle) = spawn_mock_http(vec![(
        200,
        r#"{"name":"projects/p/secrets/s/versions/1","payload":{"data":"aGVsbG8=","dataCrc32c":"12345"}}"#.into(),
    )]);
    let out = run_gcloud(
        &cfg,
        &[
            "secrets",
            "versions",
            "access",
            "1",
            "--secret=s",
            "--project=p",
        ],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_SECRETMANAGER", &base),
        ],
    );
    let _ = handle.join();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("CRC32C"));
}

#[test]
fn r20_scheduler_jobs_list_labels_and_auto_location() {
    let cfg = temp_dir("sched_loc");
    let (base, _, handle) = spawn_mock_http(vec![
        (200, r#"{"locations":[{"locationId":"us-central1"}]}"#.into()),
        (
            200,
            r#"{"jobs":[{"name":"projects/p/locations/us-central1/jobs/j1","schedule":"* * * * *","timeZone":"UTC","pubsubTarget":{"topicName":"projects/p/topics/t"},"state":"ENABLED"},{"name":"projects/p/locations/us-central1/jobs/j2","schedule":"0 0 * * *","timeZone":"UTC","appEngineHttpTarget":{"relativeUri":"/"},"state":"ENABLED"}]}"#.into(),
        ),
    ]);
    let out = run_gcloud(
        &cfg,
        &["scheduler", "jobs", "list", "--project=p"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_CLOUDSCHEDULER", &base),
        ],
    );
    let _ = handle.join();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Pub/Sub"), "stdout={stdout}");
    assert!(stdout.contains("App Engine"), "stdout={stdout}");
}

#[test]
fn r20_bq_query_nested_record_repeated_and_dry_run_csv() {
    let cfg = temp_dir("bq_nested");
    let (base, _, handle) = spawn_mock_http(vec![
        (200, r#"{"jobReference":{"jobId":"job1","location":"US"}}"#.into()),
        (
            200,
            r#"{"jobComplete":true,"schema":{"fields":[{"name":"rec","type":"RECORD","mode":"NULLABLE","fields":[{"name":"k","type":"STRING"}]},{"name":"tags","type":"STRING","mode":"REPEATED"}]},"rows":[{"f":[{"v":{"f":[{"v":"val1"}]}},{"v":[{"v":"a"},{"v":"b"}]}]}]}"#.into(),
        ),
    ]);
    let out = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "bq",
            "--project_id=p",
            &format!("--api={base}"),
            "--format=json",
            "query",
            "--use_legacy_sql=false",
            "SELECT 1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")],
    );
    let _ = handle.join();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["rec"]["k"], "val1");
    assert_eq!(rows[0]["tags"], serde_json::json!(["a", "b"]));

    // Dry run with --format=csv and statistics.query.totalBytesProcessed
    let (base2, _, handle2) = spawn_mock_http(vec![(
        200,
        r#"{"statistics":{"query":{"totalBytesProcessed":"4096"}}}"#.into(),
    )]);
    let out2 = run_gcloud(
        &cfg,
        &[
            "--multicall",
            "bq",
            "--project_id=p",
            &format!("--api={base2}"),
            "--format=csv",
            "query",
            "--dry_run",
            "--use_legacy_sql=false",
            "SELECT 1",
        ],
        &[("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test")],
    );
    let _ = handle2.join();
    assert_eq!(out2.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out2.stdout), "4096\n");
}

#[test]
fn r20_gsutil_hash_gcs_and_du_subdir_subtotals() {
    let cfg = temp_dir("gsutil_hash_du");
    let (base, _, handle) = spawn_mock_http(vec![
        (
            200,
            r#"{"name":"f.txt","crc32c":"AAAAAA==","md5Hash":"1B2M2Y8AsgTpgAmY7PhCfg=="}"#.into(),
        ),
        (
            200,
            r#"{"items":[{"name":"sub/a.txt","size":"10"},{"name":"sub/b.txt","size":"20"}]}"#
                .into(),
        ),
    ]);
    let out = run_gcloud(
        &cfg,
        &["--multicall", "gsutil", "hash", "gs://my-bkt/f.txt"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base),
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("Hash (crc32c):\t\tAAAAAA=="), "stdout={s}");
    assert!(
        s.contains("Hash (md5):\t\t1B2M2Y8AsgTpgAmY7PhCfg=="),
        "stdout={s}"
    );

    let out2 = run_gcloud(
        &cfg,
        &["--multicall", "gsutil", "du", "gs://my-bkt/"],
        &[
            ("CLOUDSDK_AUTH_ACCESS_TOKEN", "ya29.test"),
            ("CLOUDSDK_API_ENDPOINT_OVERRIDES_STORAGE", &base),
        ],
    );
    let _ = handle.join();
    assert_eq!(
        out2.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let s2 = String::from_utf8_lossy(&out2.stdout);
    assert!(
        s2.contains("30           gs://my-bkt/sub/\n"),
        "stdout={s2}"
    );
}
