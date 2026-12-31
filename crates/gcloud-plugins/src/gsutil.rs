use crate::crc32c::{crc32c, crc32c_base64};
use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest, build_query_string, format_api_error};
use indexmap::IndexMap;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::io::Write;

const STORAGE_BASE: &str = "https://storage.googleapis.com/";

fn encode_gs_bucket(bucket: &str) -> gcloud_core::Result<String> {
    gcloud_http::validate_path_segment(bucket, "Cloud Storage bucket")?;
    Ok(gcloud_http::encode_path_segment(bucket))
}

fn encode_gs_object(obj: &str) -> gcloud_core::Result<String> {
    if obj.is_empty()
        || obj.bytes().any(|b| b < 0x20 || b == 0x7f)
        || gcloud_http::is_dot_segment(obj)
    {
        return Err(gcloud_core::GcloudError::Message(format!(
            "Invalid Cloud Storage object name: '{obj}'"
        )));
    }
    let decoded = percent_encoding::percent_decode_str(obj).decode_utf8_lossy();
    if gcloud_http::is_dot_segment(&decoded) {
        return Err(gcloud_core::GcloudError::Message(format!(
            "Invalid Cloud Storage object name: '{obj}'"
        )));
    }
    Ok(utf8_percent_encode(obj, GCS_ENCODE_SET).to_string())
}

const GCS_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn is_valid_http_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            matches!(
                b,
                b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^'
                    | b'_' | b'`' | b'|' | b'~' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z'
            )
        })
}

fn is_valid_http_header_value(val: &str) -> bool {
    val.bytes().all(|b| b == b'\t' || (b >= 0x20 && b != 0x7f))
}

fn is_valid_byte_range(r: &str) -> bool {
    let Some((start, end)) = r.split_once('-') else {
        return false;
    };
    if end.contains('-') {
        return false;
    }
    match (start.is_empty(), end.is_empty()) {
        (true, true) => false,
        (true, false) => end.bytes().all(|b| b.is_ascii_digit()),
        (false, true) => start.bytes().all(|b| b.is_ascii_digit()),
        (false, false) => {
            if let (Ok(s), Ok(e)) = (start.parse::<u64>(), end.parse::<u64>()) {
                s <= e
            } else {
                false
            }
        }
    }
}

/// Minimal RFC 1321 MD5 implementation (zero external crate dependencies).
fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, w) in m.iter_mut().enumerate() {
            *w = u32::from_le_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// Native Rust `gsutil` CLI plugin.
pub fn run_gsutil(args: &[String]) -> i32 {
    // Parse leading global gsutil flags (`-q`, `-m`, `-D`, `-o key=val`, `-h Header:Val`, `-u proj`, `-i sa`)
    let mut sub_args: Vec<String> = Vec::new();
    let mut gflags = GlobalFlags::default();
    let mut global_headers: IndexMap<String, String> = IndexMap::new();
    let mut quiet = false;
    let mut i = 0;
    let mut seen_sub = false;
    while i < args.len() {
        let a = &args[i];
        if !seen_sub && a.starts_with('-') && a != "--help" {
            if a == "-i" && i + 1 < args.len() {
                gflags.impersonate_service_account = Some(args[i + 1].clone());
                i += 2;
                continue;
            }
            if a == "-u" && i + 1 < args.len() {
                gflags.billing_project = Some(args[i + 1].clone());
                i += 2;
                continue;
            }
            if a == "-h" && i + 1 < args.len() {
                let raw_hdr = &args[i + 1];
                let Some((raw_k, raw_v)) = raw_hdr.split_once(':') else {
                    eprintln!(
                        "CommandException: Invalid -h header '{raw_hdr}': expected 'Name:Value'."
                    );
                    return 1;
                };
                let k = raw_k.trim();
                let v = raw_v.trim();
                if !is_valid_http_header_name(k) || !is_valid_http_header_value(v) {
                    eprintln!(
                        "CommandException: Invalid HTTP header name or value in -h '{raw_hdr}'."
                    );
                    return 1;
                }
                if k.eq_ignore_ascii_case("transfer-encoding")
                    || k.eq_ignore_ascii_case("content-length")
                    || k.eq_ignore_ascii_case("host")
                {
                    eprintln!("CommandException: Disallowed HTTP framing header '{k}' in -h.");
                    return 1;
                }
                global_headers.insert(k.to_string(), v.to_string());
                i += 2;
                continue;
            }
            if a == "-o" && i + 1 < args.len() {
                i += 2;
                continue;
            }
            if a == "-h" {
                // Bare `gsutil -h` with no value -> help
                sub_args.push("help".to_string());
                seen_sub = true;
                i += 1;
                continue;
            }
            if a == "-v" || a == "--version" {
                sub_args.push("version".to_string());
                seen_sub = true;
                i += 1;
                continue;
            }
            if a.len() >= 2
                && a.starts_with('-')
                && !a.starts_with("--")
                && a[1..].chars().all(|c| matches!(c, 'q' | 'm' | 'd' | 'D'))
            {
                if a[1..].contains('q') {
                    quiet = true;
                }
                i += 1;
                continue;
            }
            eprintln!("CommandException: Unrecognized global flag '{a}'.");
            return 1;
        }
        seen_sub = true;
        sub_args.push(a.clone());
        i += 1;
    }
    let sub = sub_args.first().map(|s| s.as_str()).unwrap_or("help");
    let ctx = RuntimeContext::new(gflags, format!("gsutil.{sub}"));
    match execute_gsutil(&ctx, &sub_args, &global_headers, quiet) {
        Ok(bytes) => {
            let _ = std::io::stdout().write_all(&bytes);
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn join_gcs_url(base: &str, path: &str) -> String {
    let base_slash = if base.ends_with('/') {
        base.to_string()
    } else {
        format!("{base}/")
    };
    let rel = path.trim_start_matches('/');
    if let Some(scheme_end) = base_slash.find("://") {
        let after_scheme = &base_slash[scheme_end + 3..];
        if let Some(slash_idx) = after_scheme.find('/') {
            let base_path = after_scheme[slash_idx + 1..].trim_start_matches('/');
            if !base_path.is_empty() {
                if let Some(stripped) = rel.strip_prefix(base_path) {
                    return format!("{base_slash}{stripped}");
                }
                // Handle versioned storage override (`http://host/storage/v1/`) with upload path
                // (`upload/storage/v1/b/...`) -> `http://host/upload/storage/v1/b/...`
                if let Some(after_upload) = rel.strip_prefix("upload/")
                    && after_upload.starts_with(base_path)
                {
                    let origin = &base_slash[..scheme_end + 3 + slash_idx + 1];
                    return format!("{origin}{rel}");
                }
            }
        }
    }
    format!("{base_slash}{rel}")
}

fn split_obj_gen(obj: &str) -> (&str, Option<&str>) {
    if let Some((path, g)) = obj.rsplit_once('#')
        && !g.is_empty()
        && g.chars().all(|c| c.is_ascii_digit())
    {
        return (path, Some(g));
    }
    (obj, None)
}

fn strip_gs_preserve_slash(raw: &str) -> (&str, Option<&str>) {
    let t = raw.strip_prefix("gs://").unwrap_or(raw);
    if let Some((b, o)) = t.split_once('/') {
        if o.is_empty() {
            (b, None)
        } else {
            (b, Some(o))
        }
    } else {
        (t, None)
    }
}

fn parse_gs_url<'a>(sub: &str, raw: &'a str) -> gcloud_core::Result<(&'a str, Option<&'a str>)> {
    if !raw.starts_with("gs://") {
        return Err(gcloud_core::GcloudError::Message(format!(
            "CommandException: \"{sub}\" command does not support \"file://\" URLs. Did you mean to use a gs:// URL?"
        )));
    }
    Ok(strip_gs_preserve_slash(raw))
}

fn collect_positionals_skipping_flags<'a>(
    args: &'a [String],
    value_flags: &[&str],
) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            for rest in &args[i + 1..] {
                out.push(rest.as_str());
            }
            break;
        }
        if value_flags.contains(&a) {
            i += 2;
            continue;
        }
        if a.starts_with('-') && a != "-" {
            i += 1;
            continue;
        }
        out.push(a);
        i += 1;
    }
    out
}

fn resolve_storage_base(ctx: &RuntimeContext) -> String {
    if let Ok(emu) = std::env::var("STORAGE_EMULATOR_HOST")
        && !emu.is_empty()
    {
        let u = if emu.starts_with("http://") || emu.starts_with("https://") {
            emu
        } else {
            format!("http://{emu}")
        };
        return if u.ends_with('/') { u } else { format!("{u}/") };
    }
    ctx.resolve_api_base_url("storage", STORAGE_BASE)
}

fn gs_glob_match(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (m, n) = (p.len(), t.len());
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=m {
        let is_double_star =
            p[i - 1] == '*' && ((i >= 2 && p[i - 2] == '*') || (i < m && p[i] == '*'));
        for j in 1..=n {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || (dp[i][j - 1] && (is_double_star || t[j - 1] != '/'));
            } else if p[i - 1] == '?' {
                dp[i][j] = t[j - 1] != '/' && dp[i - 1][j - 1];
            } else {
                dp[i][j] = p[i - 1] == t[j - 1] && dp[i - 1][j - 1];
            }
        }
    }
    dp[m][n]
}

fn execute_gsutil(
    ctx: &RuntimeContext,
    args: &[String],
    global_headers: &IndexMap<String, String>,
    quiet: bool,
) -> gcloud_core::Result<Vec<u8>> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "version" => Ok(b"gsutil version: 5.38\n".to_vec()),
        "help" | "--help" | "-h" => Ok(
            b"gsutil (gcloud-rs native Rust)\n\nCommands: ls, cat, cp, rm, mb, rb, stat, du, hash, version\n"
                .to_vec(),
        ),
        "hash" => {
            let mut use_hex = false;
            let mut only_crc = false;
            let mut only_md5 = false;
            for a in args.iter().skip(1).take_while(|a| a.as_str() != "--") {
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for hash command."
                    )));
                }
                if a.starts_with('-') && a.len() > 1 {
                    for ch in a[1..].chars() {
                        match ch {
                            'h' => use_hex = true,
                            'c' => only_crc = true,
                            'm' => only_md5 = true,
                            other => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Unrecognized option '-{other}' for hash command."
                                )));
                            }
                        }
                    }
                }
            }
            let targets = collect_positionals_skipping_flags(args, &[]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: The hash command requires at least 1 argument.".into(),
                ));
            }
            // In upstream `gsutil hash`: `-c` calculates only CRC32C, `-m` calculates only MD5;
            // if neither (or both) are specified, output both.
            let show_crc = only_crc || !only_md5;
            let show_md5 = only_md5 || !only_crc;
            let fmt_label = if use_hex { "hex" } else { "base64" };
            let mut out = String::new();
            for path in targets {
                let data = std::fs::read(path)?;
                out.push_str(&format!("Hashes [{fmt_label}] for {path}:\n"));
                if show_crc {
                    let c = crc32c(&data);
                    let c_str = if use_hex {
                        format!("{c:08X}")
                    } else {
                        crc32c_base64(c)
                    };
                    out.push_str(&format!("\tHash (crc32c):\t\t{c_str}\n"));
                }
                if show_md5 {
                    let digest = md5_digest(&data);
                    let m_str = if use_hex {
                        digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
                    } else {
                        use base64::Engine;
                        base64::engine::general_purpose::STANDARD.encode(digest)
                    };
                    out.push_str(&format!("\tHash (md5):\t\t{m_str}\n"));
                }
            }
            Ok(out.into_bytes())
        }
        "ls" => {
            let mut proj_override: Option<&str> = None;
            let mut ls_buckets_only = false;
            let mut ls_long = false;
            let mut ls_full = false;
            let mut ls_etag = false;
            let mut ls_human = false;
            let mut ls_dirs_only = false;
            let mut ls_recursive = false;
            let mut ls_all_versions = false;
            let mut idx = 1;
            while idx < args.len() {
                if args[idx] == "--" {
                    break;
                }
                if args[idx] == "-p" {
                    if idx + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(
                            "CommandException: Option '-p' requires an argument.".into(),
                        ));
                    }
                    proj_override = Some(args[idx + 1].as_str());
                    idx += 2;
                    continue;
                }
                if args[idx].starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{}' for ls command.",
                        args[idx]
                    )));
                }
                if args[idx].starts_with('-') && args[idx].len() > 1 {
                    for ch in args[idx][1..].chars() {
                        match ch {
                            'a' => ls_all_versions = true,
                            'b' => ls_buckets_only = true,
                            'd' => ls_dirs_only = true,
                            'e' => ls_etag = true,
                            'h' => ls_human = true,
                            'l' => ls_long = true,
                            'L' => ls_full = true,
                            'r' | 'R' => ls_recursive = true,
                            _ => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect option(s) specified: '-{ch}' for ls command."
                                )));
                            }
                        }
                    }
                }
                idx += 1;
            }
            let ls_proj = if ls_full { "full" } else { "noAcl" };
            let targets = collect_positionals_skipping_flags(args, &["-p"]);
            let mut parsed_ls_targets = Vec::with_capacity(targets.len());
            for t in &targets {
                let (b, pref) = parse_gs_url("ls", t)?;
                let enc_b = encode_gs_bucket(b)?;
                if ls_buckets_only && pref.is_some() {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: ls -b request includes non-bucket URL: {t}"
                    )));
                }
                parsed_ls_targets.push((*t, b, enc_b, pref));
            }
            let proj_for_empty = if targets.is_empty() {
                Some(match proj_override {
                    Some(p) => p.to_string(),
                    None => ctx.require_project()?,
                })
            } else {
                None
            };
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            let fmt_ls_obj = |b: &str, o: &serde_json::Value, out: &mut String| -> (u64, u64) {
                let n = o.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let gen_s = o.get("generation").and_then(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| v.as_i64().map(|x| x.to_string()))
                });
                let uri = if ls_all_versions && let Some(ref g) = gen_s {
                    format!("gs://{b}/{n}#{g}")
                } else {
                    format!("gs://{b}/{n}")
                };
                let sz: u64 = o
                    .get("size")
                    .and_then(|v| {
                        v.as_str()
                            .and_then(|s| s.parse::<u64>().ok())
                            .or_else(|| v.as_u64())
                    })
                    .unwrap_or(0);
                if ls_full {
                    out.push_str(&format_gsutil_stat_object(&uri, o));
                } else if ls_long {
                    let sz_s = if ls_human {
                        format_gsutil_human_bytes(sz)
                    } else {
                        sz.to_string()
                    };
                    let ts = o
                        .get("updated")
                        .or_else(|| o.get("timeCreated"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if ls_etag {
                        let et = o.get("etag").and_then(|v| v.as_str()).unwrap_or("");
                        out.push_str(&format!("{sz_s:>10}  {ts}  {uri}  etag={et}\n"));
                    } else {
                        out.push_str(&format!("{sz_s:>10}  {ts}  {uri}\n"));
                    }
                } else if ls_etag {
                    let et = o.get("etag").and_then(|v| v.as_str()).unwrap_or("");
                    out.push_str(&format!("{uri}  etag={et}\n"));
                } else {
                    out.push_str(&format!("{uri}\n"));
                }
                (1, sz)
            };
            if targets.is_empty() {
                let proj = proj_for_empty.unwrap();
                let mut page_token: Option<String> = None;
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![
                        ("alt", "json"),
                        ("project", proj.as_str()),
                        ("projection", ls_proj),
                    ];
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for b in items {
                            if let Some(n) = b.get("name").and_then(|v| v.as_str()) {
                                if ls_full {
                                    out.push_str(&format!("gs://{n}/ :\n"));
                                    if let Some(sc) = b.get("storageClass").and_then(|v| v.as_str()) {
                                        out.push_str(&format!("\tStorage class:\t\t\t{sc}\n"));
                                    }
                                    if let Some(loc) = b.get("location").and_then(|v| v.as_str()) {
                                        out.push_str(&format!("\tLocation constraint:\t\t{loc}\n"));
                                    }
                                } else {
                                    out.push_str(&format!("gs://{n}/\n"));
                                }
                            }
                        }
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
                        _ => break,
                    }
                }
            } else if ls_buckets_only {
                for (_t, b, enc_b, _pref) in parsed_ls_targets {
                    let qs = build_query_string(&[("alt", "json"), ("projection", ls_proj)]);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                    );
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.ls", &resp));
                    }
                    let val = resp.json()?;
                    let name = val
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(b);
                    if ls_full {
                        out.push_str(&format!("gs://{name}/ :\n"));
                        if let Some(sc) = val.get("storageClass").and_then(|v| v.as_str()) {
                            out.push_str(&format!("\tStorage class:\t\t\t{sc}\n"));
                        }
                        if let Some(loc) = val.get("location").and_then(|v| v.as_str()) {
                            out.push_str(&format!("\tLocation constraint:\t\t{loc}\n"));
                        }
                    } else {
                        out.push_str(&format!("gs://{name}/\n"));
                    }
                }
            } else {
                let mut unmatched_any = false;
                let mut total_objs: u64 = 0;
                let mut total_bytes: u64 = 0;
                for (_t, b, enc_b, pref) in parsed_ls_targets {
                    let is_wild = pref.is_some_and(|p| p.contains('*') || p.contains('?'));
                    let has_multi_wild = pref.is_some_and(|p| {
                        p.contains("**")
                            || p.find(['*', '?']).is_some_and(|pos| p[pos..].contains('/'))
                    });
                    let api_prefix = pref.map(|p| {
                        let b1 = p.split('*').next().unwrap_or(p);
                        b1.split('?').next().unwrap_or(b1)
                    });
                    let mut matched_for_target = false;
                    let mut exact_dir_prefix: Option<String> = None;
                    let mut page_token: Option<String> = None;
                    let mut seen_tokens: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    for _page in 0..10_000usize {
                        let mut q = vec![("alt", "json"), ("projection", ls_proj)];
                        if !ls_recursive && !has_multi_wild {
                            q.push(("delimiter", "/"));
                        }
                        if ls_all_versions {
                            q.push(("versions", "true"));
                        }
                        if let Some(p) = api_prefix.filter(|s| !s.is_empty()) {
                            q.push(("prefix", p));
                        }
                        if let Some(ref pt) = page_token {
                            q.push(("pageToken", pt.as_str()));
                        }
                        let qs = build_query_string(&q);
                        let url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                        );
                        let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.ls", &resp));
                        }
                        let val = resp.json()?;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                            for o in items {
                                if let Some(n) = o.get("name").and_then(|v| v.as_str()) {
                                    if is_wild && let Some(pat) = pref {
                                        let m = if ls_recursive {
                                            let rec_pat =
                                                format!("{}/**", pat.trim_end_matches('/'));
                                            gs_glob_match(pat, n) || gs_glob_match(&rec_pat, n)
                                        } else {
                                            gs_glob_match(pat, n)
                                        };
                                        if !m {
                                            continue;
                                        }
                                    } else if !is_wild
                                        && let Some(target_pref) =
                                            pref.filter(|p| !p.is_empty() && !p.ends_with('/'))
                                    {
                                        let dir_pref = format!("{target_pref}/");
                                        if n != target_pref && !n.starts_with(&dir_pref) {
                                            continue;
                                        }
                                    }
                                    matched_for_target = true;
                                    let (cnt, bytes) = fmt_ls_obj(b, o, &mut out);
                                    total_objs += cnt;
                                    total_bytes += bytes;
                                }
                            }
                        }
                        if !ls_recursive
                            && let Some(prefixes) = val.get("prefixes").and_then(|v| v.as_array())
                        {
                            for p in prefixes {
                                if let Some(ps) = p.as_str() {
                                    if is_wild && let Some(pat) = pref {
                                        if !gs_glob_match(pat, ps.trim_end_matches('/'))
                                            && !gs_glob_match(pat, ps)
                                        {
                                            continue;
                                        }
                                    } else if !is_wild
                                        && let Some(target_pref) =
                                            pref.filter(|pr| !pr.is_empty() && !pr.ends_with('/'))
                                    {
                                        let expected_dir = format!("{target_pref}/");
                                        if ps == expected_dir {
                                            if ls_dirs_only {
                                                matched_for_target = true;
                                                out.push_str(&format!("gs://{b}/{ps}\n"));
                                            } else {
                                                exact_dir_prefix = Some(expected_dir);
                                            }
                                            continue;
                                        }
                                        continue;
                                    }
                                    matched_for_target = true;
                                    out.push_str(&format!("gs://{b}/{ps}\n"));
                                }
                            }
                        }
                        match val.get("nextPageToken").and_then(|v| v.as_str()) {
                            Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                                page_token = Some(pt.to_string());
                            }
                            _ => break,
                        }
                    }
                    // When non-recursive `gsutil ls gs://b/dir` (without `-d`) matched a directory prefix `dir/`,
                    // descend one level into `dir/` to match upstream gsutil behavior.
                    if let Some(dir_p) = exact_dir_prefix {
                        let mut dpt: Option<String> = None;
                        let mut dseen: std::collections::HashSet<String> =
                            std::collections::HashSet::new();
                        for _page in 0..10_000usize {
                            let mut q = vec![
                                ("alt", "json"),
                                ("projection", ls_proj),
                                ("delimiter", "/"),
                                ("prefix", dir_p.as_str()),
                            ];
                            if ls_all_versions {
                                q.push(("versions", "true"));
                            }
                            if let Some(ref pt) = dpt {
                                q.push(("pageToken", pt.as_str()));
                            }
                            let qs = build_query_string(&q);
                            let url = format!(
                                "{}?{qs}",
                                join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                            );
                            let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                            if !resp.is_success() {
                                return Err(format_api_error("gsutil.ls", &resp));
                            }
                            let val = resp.json()?;
                            if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                                for o in items {
                                    if o.get("name").and_then(|v| v.as_str()).is_some() {
                                        matched_for_target = true;
                                        let (cnt, bytes) = fmt_ls_obj(b, o, &mut out);
                                        total_objs += cnt;
                                        total_bytes += bytes;
                                    }
                                }
                            }
                            if let Some(prefixes) = val.get("prefixes").and_then(|v| v.as_array()) {
                                for p in prefixes {
                                    if let Some(ps) = p.as_str() {
                                        matched_for_target = true;
                                        out.push_str(&format!("gs://{b}/{ps}\n"));
                                    }
                                }
                            }
                            match val.get("nextPageToken").and_then(|v| v.as_str()) {
                                Some(pt) if !pt.is_empty() && dseen.insert(pt.to_string()) => {
                                    dpt = Some(pt.to_string());
                                }
                                _ => break,
                            }
                        }
                    }
                    if !matched_for_target && pref.is_some() {
                        unmatched_any = true;
                    }
                }
                if (ls_long || ls_full) && total_objs > 0 {
                    out.push_str(&format!(
                        "TOTAL: {total_objs} objects, {total_bytes} bytes ({})\n",
                        format_gsutil_human_bytes(total_bytes)
                    ));
                }
                if unmatched_any {
                    if !out.is_empty() {
                        let _ = std::io::stdout().write_all(out.as_bytes());
                    }
                    return Err(gcloud_core::GcloudError::Message(
                        "CommandException: One or more URLs matched no objects.".into(),
                    ));
                }
            }
            Ok(out.into_bytes())
        }
        "cat" => {
            let mut range_val: Option<String> = None;
            let mut show_header = false;
            let mut idx = 1;
            while idx < args.len() {
                if args[idx] == "--" {
                    break;
                }
                let a = args[idx].as_str();
                if a == "-r" {
                    if idx + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(
                            "CommandException: Option '-r' requires an argument.".into(),
                        ));
                    }
                    range_val = Some(args[idx + 1].clone());
                    idx += 2;
                    continue;
                }
                if let Some(attached) = a.strip_prefix("-r") {
                    range_val = Some(attached.to_string());
                    idx += 1;
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for cat command."
                    )));
                }
                if a.starts_with('-') && a.len() > 1 {
                    for ch in a[1..].chars() {
                        match ch {
                            'h' => show_header = true,
                            other => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect option(s) specified: '-{other}' for cat command."
                                )));
                            }
                        }
                    }
                }
                idx += 1;
            }
            let targets = collect_positionals_skipping_flags(args, &["-r"]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: Wrong number of arguments for \"cat\".".into(),
                ));
            }
            let mut extra_hdrs = global_headers.clone();
            if let Some(ref r) = range_val {
                if !is_valid_byte_range(r) {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid -r range value '{r}'."
                    )));
                }
                extra_hdrs.insert("Range".into(), format!("bytes={r}"));
            }
            let mut parsed_targets = Vec::with_capacity(targets.len());
            for t in &targets {
                let (b, obj) = parse_gs_url("cat", t)?;
                let enc_b = encode_gs_bucket(b)?;
                let o_raw = obj.filter(|o| !o.is_empty() && !o.ends_with('/')).ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "CommandException: \"cat\" command must specify objects, not buckets ({t})."
                    ))
                })?;
                let (o, obj_gen) = split_obj_gen(o_raw);
                let enc = encode_gs_object(o)?;
                parsed_targets.push((*t, enc_b, enc, obj_gen));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let hdrs_opt = if extra_hdrs.is_empty() {
                None
            } else {
                Some(&extra_hdrs)
            };
            let mut out: Vec<u8> = Vec::new();
            for (t, enc_b, enc, obj_gen) in parsed_targets {
                let mut q = vec![("alt", "media")];
                if let Some(g) = obj_gen {
                    q.push(("generation", g));
                }
                let qs = build_query_string(&q);
                let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}")));
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, hdrs_opt)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.cat", &resp));
                }
                if show_header {
                    out.extend_from_slice(format!("==> {t} <==\n").as_bytes());
                }
                // Preserve exact raw bytes — never transcode binary payloads through from_utf8_lossy!
                out.extend_from_slice(&resp.body);
            }
            Ok(out)
        }
        "cp" => {
            // Upstream CP_SUB_ARGS = 'a:AcDeIL:MNnpPrRs:tUvz:Zj:J'
            let cp_val_flags = ["-a", "-L", "-s", "-z", "-j"];
            let mut ci = 1;
            while ci < args.len() {
                let a = args[ci].as_str();
                if a == "--" {
                    break;
                }
                if cp_val_flags.contains(&a) {
                    if ci + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Option '{a}' requires an argument."
                        )));
                    }
                    ci += 2;
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for cp command."
                    )));
                }
                if a.starts_with('-') && a.len() > 1 {
                    let chars: Vec<char> = a[1..].chars().collect();
                    for (k, ch) in chars.iter().enumerate() {
                        if matches!(ch, 'a' | 'L' | 's' | 'z' | 'j') {
                            if k + 1 < chars.len() {
                                // Attached option value (e.g. `-sNEARLINE`)
                                break;
                            }
                            if ci + 1 >= args.len() {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Option '-{ch}' requires an argument."
                                )));
                            }
                            ci += 1;
                            break;
                        }
                        if !matches!(
                            ch,
                            'A' | 'c' | 'D' | 'e' | 'I' | 'M' | 'N' | 'n' | 'p' | 'P' | 'r'
                                | 'R' | 't' | 'U' | 'v' | 'Z' | 'J'
                        ) {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '-{ch}' for cp command."
                            )));
                        }
                    }
                }
                ci += 1;
            }
            let pos = collect_positionals_skipping_flags(args, &cp_val_flags);
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil cp <src>... <dst>".into(),
                ));
            }
            let dst = *pos.last().unwrap();
            let sources = &pos[..pos.len() - 1];
            if sources.len() > 1
                && !dst.starts_with("gs://")
                && dst != "-"
                && !std::path::Path::new(dst).is_dir()
            {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: Destination URL must name a directory when copying multiple sources ({dst})."
                )));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut stdout_bytes: Vec<u8> = Vec::new();
            for &src in sources {
                if src.starts_with("gs://") && !dst.starts_with("gs://") {
                    let (b, obj) = strip_gs_preserve_slash(src);
                    let enc_b = encode_gs_bucket(b)?;
                    let o_raw = obj.ok_or_else(|| {
                        gcloud_core::GcloudError::Message("Source URL must include object name".into())
                    })?;
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = encode_gs_object(o)?;
                    let mut q = vec![("alt", "media")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}")));
                    let hdrs_opt = if global_headers.is_empty() {
                        None
                    } else {
                        Some(global_headers)
                    };
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, hdrs_opt)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cp", &resp));
                    }
                    if dst == "-" {
                        stdout_bytes.extend_from_slice(&resp.body);
                    } else {
                        let dst_path = std::path::Path::new(dst);
                        let target_path = if dst_path.is_dir() || dst.ends_with('/') {
                            let fname = o.rsplit('/').next().unwrap_or("object");
                            dst_path.join(fname)
                        } else {
                            dst_path.to_path_buf()
                        };
                        std::fs::write(target_path, &resp.body)?;
                    }
                } else if !src.starts_with("gs://") && dst.starts_with("gs://") {
                    let data = if src == "-" {
                        use std::io::Read;
                        let mut buf = Vec::new();
                        std::io::stdin().read_to_end(&mut buf)?;
                        buf
                    } else {
                        std::fs::read(src)?
                    };
                    let (b, obj_opt) = strip_gs_preserve_slash(dst);
                    let enc_b = encode_gs_bucket(b)?;
                    let obj_name = match obj_opt {
                        Some(o) if !o.ends_with('/') && sources.len() == 1 => o.to_string(),
                        Some(o) => {
                            let fname = if src == "-" {
                                "stdin"
                            } else {
                                std::path::Path::new(src)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("object")
                            };
                            if o.ends_with('/') {
                                format!("{o}{fname}")
                            } else {
                                format!("{o}/{fname}")
                            }
                        }
                        None => {
                            if src == "-" {
                                return Err(gcloud_core::GcloudError::Message(
                                    "Destination object name required when copying from stdin (-)".into(),
                                ));
                            }
                            std::path::Path::new(src)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("object")
                                .to_string()
                        }
                    };
                    let ct = global_headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.clone())
                        .unwrap_or_else(|| "application/octet-stream".into());
                    let mut meta_obj = serde_json::Map::new();
                    let mut custom_meta = serde_json::Map::new();
                    let mut has_obj_metadata = false;
                    let mut passthrough_headers: Vec<(String, String)> = Vec::new();
                    for (k, v) in global_headers {
                        if k.eq_ignore_ascii_case("transfer-encoding")
                            || k.eq_ignore_ascii_case("content-length")
                            || k.eq_ignore_ascii_case("host")
                        {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Disallowed HTTP framing header '{k}' in -h."
                            )));
                        }
                        if k.eq_ignore_ascii_case("content-type") {
                            continue;
                        }
                        let kl = k.to_ascii_lowercase();
                        if kl == "cache-control" {
                            meta_obj.insert("cacheControl".into(), json!(v));
                            has_obj_metadata = true;
                        } else if kl == "content-disposition" {
                            meta_obj.insert("contentDisposition".into(), json!(v));
                            has_obj_metadata = true;
                        } else if kl == "content-encoding" {
                            meta_obj.insert("contentEncoding".into(), json!(v));
                            has_obj_metadata = true;
                        } else if kl == "content-language" {
                            meta_obj.insert("contentLanguage".into(), json!(v));
                            has_obj_metadata = true;
                        } else if let Some(mk) = kl.strip_prefix("x-goog-meta-") {
                            let orig_mk = &k[k.len() - mk.len()..];
                            custom_meta.insert(orig_mk.to_string(), json!(v));
                            has_obj_metadata = true;
                        } else {
                            passthrough_headers.push((k.clone(), v.clone()));
                        }
                    }
                    let mut headers: IndexMap<String, String> = IndexMap::new();
                    headers.insert("user-agent".into(), ctx.build_user_agent());
                    let (url, req_body) = if has_obj_metadata {
                        meta_obj.insert("name".into(), json!(obj_name));
                        meta_obj.insert("contentType".into(), json!(ct));
                        if !custom_meta.is_empty() {
                            meta_obj.insert("metadata".into(), serde_json::Value::Object(custom_meta));
                        }
                        let meta_bytes = serde_json::to_vec(&serde_json::Value::Object(meta_obj))
                            .unwrap_or_default();
                        let mut boundary = format!(
                            "gcloudrs_multipart_{}_{}",
                            std::process::id(),
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_nanos())
                                .unwrap_or(0)
                        );
                        while meta_bytes
                            .windows(boundary.len())
                            .any(|w| w == boundary.as_bytes())
                            || data
                                .windows(boundary.len())
                                .any(|w| w == boundary.as_bytes())
                        {
                            boundary.push('x');
                        }
                        let mut mp = Vec::with_capacity(meta_bytes.len() + data.len() + 256);
                        mp.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n").as_bytes());
                        mp.extend_from_slice(&meta_bytes);
                        mp.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Type: {ct}\r\n\r\n").as_bytes());
                        mp.extend_from_slice(&data);
                        mp.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
                        headers.insert(
                            "content-type".into(),
                            format!("multipart/related; boundary={boundary}"),
                        );
                        let qs = build_query_string(&[("uploadType", "multipart")]);
                        (
                            format!(
                                "{}?{qs}",
                                join_gcs_url(&base, &format!("upload/storage/v1/b/{enc_b}/o"))
                            ),
                            mp,
                        )
                    } else {
                        headers.insert("content-type".into(), ct);
                        let qs = build_query_string(&[
                            ("name", obj_name.as_str()),
                            ("uploadType", "media"),
                        ]);
                        (
                            format!(
                                "{}?{qs}",
                                join_gcs_url(&base, &format!("upload/storage/v1/b/{enc_b}/o"))
                            ),
                            data,
                        )
                    };
                    headers.insert("content-length".into(), req_body.len().to_string());
                    for (k, v) in passthrough_headers {
                        headers.retain(|ek, _| !ek.eq_ignore_ascii_case(&k));
                        headers.insert(k, v);
                    }
                    if let Some(qp) = ctx.flags.billing_project.as_deref() {
                        headers.retain(|ek, _| !ek.eq_ignore_ascii_case("x-goog-user-project"));
                        headers.insert("X-Goog-User-Project".into(), qp.to_string());
                    }
                    if !tok.is_empty() {
                        headers.retain(|ek, _| !ek.eq_ignore_ascii_case("authorization"));
                        headers.insert("authorization".into(), format!("Bearer {tok}"));
                    }
                    let resp = http.execute(&HttpRequest {
                        method: "POST".into(),
                        url,
                        headers,
                        body: req_body,
                    })?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cp", &resp));
                    }
                } else {
                    return Err(gcloud_core::GcloudError::Message(
                        "gsutil cp currently supports local <-> gs:// transfers".into(),
                    ));
                }
            }
            Ok(stdout_bytes)
        }
        "du" => {
            // Upstream du supported_sub_args = '0ace:hsX:'
            let mut exclude_res: Vec<regex::Regex> = Vec::new();
            let mut du_zero = false;
            let mut du_all_versions = false;
            let mut du_grand_total = false;
            let mut du_human = false;
            let mut du_summary = false;
            let mut di = 1;
            while di < args.len() {
                let a = args[di].as_str();
                if a == "--" {
                    break;
                }
                if a == "-e" || a == "-X" {
                    if di + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Option '{a}' requires an argument."
                        )));
                    }
                    if a == "-e" {
                        let re = regex::Regex::new(&args[di + 1]).map_err(|e| {
                            gcloud_core::GcloudError::Message(format!(
                                "CommandException: Invalid -e exclude regex '{}': {e}",
                                args[di + 1]
                            ))
                        })?;
                        exclude_res.push(re);
                    } else {
                        let raw_x = if args[di + 1] == "-" {
                            use std::io::Read;
                            let mut buf = String::new();
                            std::io::stdin().read_to_string(&mut buf)?;
                            buf
                        } else {
                            std::fs::read_to_string(&args[di + 1])?
                        };
                        for line in raw_x.lines() {
                            let pat = line.trim();
                            if pat.is_empty() {
                                continue;
                            }
                            let re = regex::Regex::new(pat).map_err(|e| {
                                gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Invalid -X exclude regex '{pat}': {e}"
                                ))
                            })?;
                            exclude_res.push(re);
                        }
                    }
                    di += 2;
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for du command."
                    )));
                }
                if a.starts_with('-') && a.len() > 1 {
                    for ch in a[1..].chars() {
                        match ch {
                            '0' => du_zero = true,
                            'a' => du_all_versions = true,
                            'c' => du_grand_total = true,
                            'h' => du_human = true,
                            's' => du_summary = true,
                            _ => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect option(s) specified: '-{ch}' for du command."
                                )));
                            }
                        }
                    }
                }
                di += 1;
            }
            let raw_targets = collect_positionals_skipping_flags(args, &["-e", "-X"]);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut parsed_du_targets: Vec<(String, String, Option<String>, String)> = Vec::new();
            if raw_targets.is_empty() || raw_targets == ["gs://"] {
                let proj = ctx.require_project()?;
                let qs = build_query_string(&[
                    ("alt", "json"),
                    ("project", proj.as_str()),
                    ("projection", "noAcl"),
                ]);
                let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.du", &resp));
                }
                let val = resp.json()?;
                if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                    for b in items {
                        if let Some(bn) = b.get("name").and_then(|v| v.as_str()) {
                            let enc_b = encode_gs_bucket(bn)?;
                            parsed_du_targets.push((
                                bn.to_string(),
                                enc_b,
                                None,
                                format!("gs://{bn}"),
                            ));
                        }
                    }
                }
            } else {
                for t in &raw_targets {
                    let (b, pref) = parse_gs_url("du", t)?;
                    let enc_b = encode_gs_bucket(b)?;
                    parsed_du_targets.push((
                        b.to_string(),
                        enc_b,
                        pref.map(str::to_string),
                        (*t).to_string(),
                    ));
                }
            }
            let term = if du_zero { '\0' } else { '\n' };
            let fmt_sz = |n: u64| -> String {
                if du_human {
                    format_gsutil_human_bytes(n)
                } else {
                    n.to_string()
                }
            };
            let mut out = String::new();
            let mut grand_total: u64 = 0;
            for (b, enc_b, pref_owned, raw_t) in parsed_du_targets {
                let pref = pref_owned.as_deref();
                let is_wild = pref.is_some_and(|p| p.contains('*') || p.contains('?'));
                let api_prefix = pref.map(|p| {
                    let b1 = p.split('*').next().unwrap_or(p);
                    b1.split('?').next().unwrap_or(b1)
                });
                let mut target_sum: u64 = 0;
                let mut page_token: Option<String> = None;
                let mut seen_tokens: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                    if du_all_versions {
                        q.push(("versions", "true"));
                    }
                    if let Some(p) = api_prefix.filter(|s| !s.is_empty()) {
                        q.push(("prefix", p));
                    }
                    if let Some(ref pt) = page_token {
                        q.push(("pageToken", pt.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                    );
                    let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.du", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for o in items {
                            let sz_u64: u64 = o
                                .get("size")
                                .and_then(|v| {
                                    v.as_str()
                                        .and_then(|s| s.parse::<u64>().ok())
                                        .or_else(|| v.as_u64())
                                })
                                .unwrap_or(0);
                            if let Some(n) = o.get("name").and_then(|v| v.as_str()) {
                                if is_wild && let Some(pat) = pref {
                                    let rec_pat = format!("{}/**", pat.trim_end_matches('/'));
                                    if !gs_glob_match(pat, n) && !gs_glob_match(&rec_pat, n) {
                                        continue;
                                    }
                                } else if !is_wild
                                    && let Some(target_pref) =
                                        pref.filter(|pr| !pr.is_empty() && !pr.ends_with('/'))
                                {
                                    let dir_pref = format!("{target_pref}/");
                                    if n != target_pref && !n.starts_with(&dir_pref) {
                                        continue;
                                    }
                                }
                                let gen_s = o.get("generation").and_then(|v| {
                                    v.as_str()
                                        .map(|s| s.to_string())
                                        .or_else(|| v.as_i64().map(|x| x.to_string()))
                                });
                                let full_uri = if du_all_versions && let Some(ref g) = gen_s {
                                    format!("gs://{b}/{n}#{g}")
                                } else {
                                    format!("gs://{b}/{n}")
                                };
                                if exclude_res.iter().any(|re| re.is_match(&full_uri)) {
                                    continue;
                                }
                                target_sum += sz_u64;
                                grand_total += sz_u64;
                                if !du_summary {
                                    let sz_s = fmt_sz(sz_u64);
                                    out.push_str(&format!("{sz_s:<12} {full_uri}{term}"));
                                }
                            }
                        }
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                            page_token = Some(pt.to_string());
                        }
                        _ => break,
                    }
                }
                if du_summary {
                    let sz_s = fmt_sz(target_sum);
                    out.push_str(&format!("{sz_s:<12} {raw_t}{term}"));
                }
            }
            if du_grand_total {
                let sz_s = fmt_sz(grand_total);
                out.push_str(&format!("{sz_s:<12} total{term}"));
            }
            Ok(out.into_bytes())
        }
        "mb" => {
            let mut proj_override: Option<&str> = None;
            let mut loc_override: Option<&str> = None;
            let mut class_override: Option<&str> = None;
            let mut ubla_override: Option<bool> = None;
            let mut pap_override: Option<&str> = None;
            let mut rpo_override: Option<&str> = None;
            let mut retention_override: Option<&str> = None;
            let mut kms_key_override: Option<&str> = None;
            let mut placement_override: Option<&str> = None;
            let mut autoclass_enabled = false;
            let mut idx = 1;
            while idx < args.len() {
                if args[idx] == "--" {
                    break;
                }
                match args[idx].as_str() {
                    opt @ ("-p" | "-l" | "-c" | "-s" | "-k" | "-b" | "--pap" | "--rpo"
                    | "--retention" | "--placement") => {
                        if idx + 1 >= args.len() {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Option '{opt}' requires an argument."
                            )));
                        }
                        let val = args[idx + 1].as_str();
                        match opt {
                            "-p" => proj_override = Some(val),
                            "-l" => loc_override = Some(val),
                            "-c" | "-s" => class_override = Some(val),
                            "-b" => {
                                ubla_override = match val.to_ascii_lowercase().as_str() {
                                    "on" | "true" | "1" => Some(true),
                                    "off" | "false" | "0" => Some(false),
                                    _ => {
                                        return Err(gcloud_core::GcloudError::Message(format!(
                                            "CommandException: Invalid value '{val}' for -b (expected 'on' or 'off')."
                                        )));
                                    }
                                };
                            }
                            "--pap" => pap_override = Some(val),
                            "--rpo" => rpo_override = Some(val),
                            "--retention" => retention_override = Some(val),
                            "-k" => kms_key_override = Some(val),
                            "--placement" => placement_override = Some(val),
                            _ => {}
                        }
                        idx += 2;
                    }
                    "--autoclass" => {
                        autoclass_enabled = true;
                        idx += 1;
                    }
                    s if s.starts_with("--pap=") => {
                        pap_override = s.strip_prefix("--pap=");
                        idx += 1;
                    }
                    s if s.starts_with("--rpo=") => {
                        rpo_override = s.strip_prefix("--rpo=");
                        idx += 1;
                    }
                    s if s.starts_with("--retention=") => {
                        retention_override = s.strip_prefix("--retention=");
                        idx += 1;
                    }
                    s if s.starts_with("--placement=") => {
                        placement_override = s.strip_prefix("--placement=");
                        idx += 1;
                    }
                    s if s.starts_with('-') && s != "-" => {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Incorrect option(s) specified: '{s}' for mb command."
                        )));
                    }
                    _ => idx += 1,
                }
            }
            let targets = collect_positionals_skipping_flags(
                args,
                &[
                    "-p",
                    "-l",
                    "-c",
                    "-s",
                    "-k",
                    "-b",
                    "--retention",
                    "--pap",
                    "--rpo",
                    "--placement",
                ],
            );
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: The mb command requires at least one bucket URL.".into(),
                ));
            }
            let validated_retention_secs = if let Some(ret) = retention_override {
                Some(parse_gsutil_retention_secs(ret).ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid --retention duration '{ret}'."
                    ))
                })?)
            } else {
                None
            };
            let mut validated_buckets = Vec::with_capacity(targets.len());
            for t in targets {
                let (b, obj) = parse_gs_url("mb", t)?;
                if obj.is_some() {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: \"mb\" command requires a bucket URL (gs://bucket), got {t}."
                    )));
                }
                let _ = encode_gs_bucket(b)?;
                validated_buckets.push(b);
            }
            let proj = match proj_override {
                Some(p) => p.to_string(),
                None => ctx.require_project()?,
            };
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            for b in validated_buckets {
                let qs = build_query_string(&[("alt", "json"), ("project", proj.as_str())]);
                let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                let mut body = serde_json::Map::new();
                body.insert("name".into(), json!(b));
                if let Some(l) = loc_override {
                    body.insert("location".into(), json!(l));
                }
                if let Some(c) = class_override {
                    body.insert("storageClass".into(), json!(c));
                }
                if let Some(rpo) = rpo_override {
                    body.insert("rpo".into(), json!(rpo));
                }
                if let Some(kms) = kms_key_override {
                    body.insert("encryption".into(), json!({"defaultKmsKeyName": kms}));
                }
                if autoclass_enabled {
                    body.insert("autoclass".into(), json!({"enabled": true}));
                }
                if let Some(pl) = placement_override {
                    let locs: Vec<String> = pl
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !locs.is_empty() {
                        body.insert(
                            "customPlacementConfig".into(),
                            json!({"dataLocations": locs}),
                        );
                    }
                }
                if let Some(secs) = validated_retention_secs {
                    body.insert(
                        "retentionPolicy".into(),
                        json!({"retentionPeriod": secs.to_string()}),
                    );
                }
                let mut iam_cfg = serde_json::Map::new();
                if let Some(ubla) = ubla_override {
                    iam_cfg.insert(
                        "uniformBucketLevelAccess".into(),
                        json!({"enabled": ubla}),
                    );
                }
                if let Some(pap) = pap_override {
                    iam_cfg.insert("publicAccessPrevention".into(), json!(pap));
                }
                if !iam_cfg.is_empty() {
                    body.insert("iamConfiguration".into(), serde_json::Value::Object(iam_cfg));
                }
                let resp = http.api_request(
                    ctx,
                    "POST",
                    &url,
                    Some(&tok),
                    Some(&serde_json::Value::Object(body)),
                    None,
                )?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.mb", &resp));
                }
                if !quiet {
                    eprintln!("Creating gs://{b}/...");
                }
            }
            Ok(Vec::new())
        }
        "rb" | "rm" => {
            let pre_dash_args: Vec<&String> = args
                .iter()
                .skip(1)
                .take_while(|a| a.as_str() != "--")
                .collect();
            let mut recursive = false;
            let mut all_versions = false;
            let mut force = false;
            for a in &pre_dash_args {
                if !a.starts_with('-') || a.as_str() == "-" {
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for \"gsutil {sub}\"."
                    )));
                }
                for ch in a[1..].chars() {
                    match (sub, ch) {
                        ("rm", 'r' | 'R') => recursive = true,
                        ("rm", 'a') => all_versions = true,
                        ("rm" | "rb", 'f') => force = true,
                        _ => {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '-{ch}' for \"gsutil {sub}\"."
                            )));
                        }
                    }
                }
            }
            let targets = collect_positionals_skipping_flags(args, &[]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: Wrong number of arguments for \"{}\".",
                    sub
                )));
            }
            for t in &targets {
                let (b, obj) = parse_gs_url(sub, t)?;
                let _ = encode_gs_bucket(b)?;
                if sub == "rm" && obj.is_none() && !recursive {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Bucket URLs ({t}) require `gsutil rb` or `gsutil rm -r` to delete."
                    )));
                }
                if sub == "rm" && obj.is_some_and(|o| o.ends_with('/')) && !recursive {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Cannot delete directory prefix ({t}) without -r."
                    )));
                }
                if sub == "rb" && obj.is_some() {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: \"rb\" command requires a bucket URL (gs://bucket), got {t}."
                    )));
                }
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            let mut first_err: Option<gcloud_core::GcloudError> = None;
            for t in targets {
                let (b, obj) = strip_gs_preserve_slash(t);
                let enc_b = encode_gs_bucket(b)?;
                if sub == "rm" && obj.is_none() && !recursive {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Bucket URLs ({t}) require `gsutil rb` or `gsutil rm -r` to delete."
                    )));
                }
                if sub == "rm" && obj.is_some_and(|o| o.ends_with('/')) && !recursive {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Cannot delete directory prefix ({t}) without -r."
                    )));
                }
                if sub == "rb" {
                    if obj.is_some() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: \"rb\" command requires a bucket URL (gs://bucket), got {t}."
                        )));
                    }
                    let url = format!(
                        "{}?alt=json",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                    );
                    let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        let err = format_api_error("gsutil.rb", &resp);
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    } else {
                        out.push_str(&format!("Removing {t}...\n"));
                    }
                    continue;
                }
                let is_wildcard = obj.is_some_and(|o| o.contains('*') || o.contains('?'));
                let has_multi_seg_wild = obj
                    .is_some_and(|o| o.find(['*', '?']).is_some_and(|pos| o[pos..].contains('/')));
                if recursive || all_versions || is_wildcard {
                    let (obj_no_gen, explicit_gen) = match obj {
                        Some(o) => {
                            let (n, g) = split_obj_gen(o);
                            (Some(n), g)
                        }
                        None => (None, None),
                    };
                    let prefix_clean = obj_no_gen.map(|o| {
                        let before_star = o.split('*').next().unwrap_or(o);
                        before_star.split('?').next().unwrap_or(before_star)
                    });
                    let mut page_token: Option<String> = None;
                    let mut seen_tokens: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    let mut deleted = 0usize;
                    let mut list_failed = false;
                    for _page in 0..10_000usize {
                        let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                        if all_versions || explicit_gen.is_some() {
                            q.push(("versions", "true"));
                        }
                        if !recursive && !obj.is_some_and(|o| o.contains("**")) && !has_multi_seg_wild
                        {
                            q.push(("delimiter", "/"));
                        }
                        if let Some(p) = prefix_clean.filter(|s| !s.is_empty()) {
                            q.push(("prefix", p));
                        }
                        if let Some(ref pt) = page_token {
                            q.push(("pageToken", pt.as_str()));
                        }
                        let qs = build_query_string(&q);
                        let list_url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                        );
                        let lresp =
                            http.api_request(ctx, "GET", &list_url, Some(&tok), None, None)?;
                        if !lresp.is_success() {
                            let err = format_api_error("gsutil.rm", &lresp);
                            if !force {
                                return Err(err);
                            }
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                            list_failed = true;
                            break;
                        }
                        let val = lresp.json()?;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                            for item in items {
                                let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                                    continue;
                                };
                                let item_gen = item.get("generation").and_then(|v| {
                                    v.as_str()
                                        .map(|s| s.to_string())
                                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                                });
                                if let Some(eg) = explicit_gen
                                    && item_gen.as_deref() != Some(eg)
                                {
                                    continue;
                                }
                                if is_wildcard
                                    && let Some(pat) = obj_no_gen
                                {
                                    let rec_pat = format!("{}/**", pat.trim_end_matches('/'));
                                    let m = if recursive {
                                        gs_glob_match(pat, name) || gs_glob_match(&rec_pat, name)
                                    } else {
                                        gs_glob_match(pat, name)
                                    };
                                    if !m {
                                        continue;
                                    }
                                } else if let Some(target) = obj_no_gen.filter(|o| !o.ends_with('/'))
                                {
                                    let dir_prefix = format!("{target}/");
                                    if recursive {
                                        if name != target && !name.starts_with(&dir_prefix) {
                                            continue;
                                        }
                                    } else if name != target {
                                        continue;
                                    }
                                }
                                let enc = encode_gs_object(name)?;
                                let mut dq = vec![("alt", "json")];
                                if (all_versions || explicit_gen.is_some())
                                    && let Some(ref g) = item_gen
                                {
                                    dq.push(("generation", g.as_str()));
                                }
                                let dqs = build_query_string(&dq);
                                let durl = format!(
                                    "{}?{dqs}",
                                    join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                                );
                                let dresp =
                                    http.api_request(ctx, "DELETE", &durl, Some(&tok), None, None)?;
                                if !dresp.is_success() {
                                    let err = format_api_error("gsutil.rm", &dresp);
                                    if !force {
                                        return Err(err);
                                    }
                                    if first_err.is_none() {
                                        first_err = Some(err);
                                    }
                                } else {
                                    deleted += 1;
                                    out.push_str(&format!("Removing gs://{b}/{name}...\n"));
                                }
                            }
                        }
                        match val.get("nextPageToken").and_then(|v| v.as_str()) {
                            Some(pt) if !pt.is_empty() && seen_tokens.insert(pt.to_string()) => {
                                page_token = Some(pt.to_string());
                            }
                            _ => break,
                        }
                    }
                    if obj.is_none() && recursive && !list_failed {
                        let burl = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let bresp =
                            http.api_request(ctx, "DELETE", &burl, Some(&tok), None, None)?;
                        if !bresp.is_success() {
                            let err = format_api_error("gsutil.rm", &bresp);
                            if !force {
                                return Err(err);
                            }
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                        } else {
                            deleted += 1;
                            out.push_str(&format!("Removing gs://{b}/...\n"));
                        }
                    }
                    if deleted == 0 && !list_failed {
                        let err = gcloud_core::GcloudError::Message(format!(
                            "CommandException: 1 files/objects could not be removed ({t})."
                        ));
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                    continue;
                }
                if let Some(o_raw) = obj {
                    if o_raw.ends_with('/') {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Cannot delete directory prefix ({t}) without -r."
                        )));
                    }
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc = encode_gs_object(o)?;
                    let mut q = vec![("alt", "json")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                    );
                    let resp = http.api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        let err = format_api_error("gsutil.rm", &resp);
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    } else {
                        out.push_str(&format!("Removing {t}...\n"));
                    }
                }
            }
            if let Some(err) = first_err {
                if !quiet && !out.is_empty() {
                    eprint!("{out}");
                }
                return Err(err);
            }
            if !quiet && !out.is_empty() {
                eprint!("{out}");
            }
            Ok(Vec::new())
        }
        "stat" => {
            let mut stat_quiet = quiet;
            for a in args.iter().skip(1).take_while(|a| a.as_str() != "--") {
                if a == "-q" {
                    stat_quiet = true;
                    continue;
                }
                if a.starts_with('-') && a.len() > 1 {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for stat command."
                    )));
                }
            }
            let targets = collect_positionals_skipping_flags(args, &[]);
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: Wrong number of arguments for \"stat\".".into(),
                ));
            }
            enum StatTarget<'a> {
                Direct(&'a str, String, &'a str, String, Option<&'a str>),
                Wildcard(&'a str, String, &'a str),
            }
            let mut parsed_targets = Vec::with_capacity(targets.len());
            for t in &targets {
                let (b, obj) = parse_gs_url("stat", t)?;
                let enc_b = encode_gs_bucket(b)?;
                let o_raw = obj.filter(|o| !o.is_empty() && !o.ends_with('/')).ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "CommandException: \"stat\" command must specify objects, not buckets ({t})."
                    ))
                })?;
                let (o, obj_gen) = split_obj_gen(o_raw);
                if o.contains('*') || o.contains('?') {
                    parsed_targets.push(StatTarget::Wildcard(b, enc_b, o));
                } else {
                    let enc = encode_gs_object(o)?;
                    parsed_targets.push(StatTarget::Direct(b, enc_b, o, enc, obj_gen));
                }
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx);
            let mut out = String::new();
            for st in parsed_targets {
                match st {
                    StatTarget::Direct(b, enc_b, o, enc, obj_gen) => {
                        let mut q = vec![("alt", "json")];
                        if let Some(g) = obj_gen {
                            q.push(("generation", g));
                        }
                        let qs = build_query_string(&q);
                        let url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                        );
                        let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.stat", &resp));
                        }
                        let v = resp.json()?;
                        if !stat_quiet {
                            out.push_str(&format_gsutil_stat_object(&format!("gs://{b}/{o}"), &v));
                        }
                    }
                    StatTarget::Wildcard(b, enc_b, pat) => {
                        let pre = {
                            let b1 = pat.split('*').next().unwrap_or(pat);
                            b1.split('?').next().unwrap_or(b1)
                        };
                        let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                        if !pre.is_empty() {
                            q.push(("prefix", pre));
                        }
                        let qs = build_query_string(&q);
                        let url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                        );
                        let resp = http.api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.stat", &resp));
                        }
                        let val = resp.json()?;
                        let mut matched = 0usize;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                            for o in items {
                                if let Some(n) = o.get("name").and_then(|v| v.as_str())
                                    && gs_glob_match(pat, n)
                                {
                                    matched += 1;
                                    if !stat_quiet {
                                        out.push_str(&format_gsutil_stat_object(
                                            &format!("gs://{b}/{n}"),
                                            o,
                                        ));
                                    }
                                }
                            }
                        }
                        if matched == 0 {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "No URLs matched: gs://{b}/{pat}"
                            )));
                        }
                    }
                }
            }
            Ok(out.into_bytes())
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unsupported gsutil subcommand: {other}"
        ))),
    }
}

fn format_gsutil_human_bytes(bytes: u64) -> String {
    const UNITS: &[(&str, f64)] = &[
        ("TiB", 1099511627776.0),
        ("GiB", 1073741824.0),
        ("MiB", 1048576.0),
        ("KiB", 1024.0),
    ];
    for (unit, div) in UNITS {
        if (bytes as f64) >= *div {
            return format!("{:.2} {unit}", (bytes as f64) / *div);
        }
    }
    format!("{bytes} B")
}

fn format_gsutil_stat_object(uri: &str, v: &serde_json::Value) -> String {
    let mut out = format!("{uri}:\n");
    if let Some(t) = v.get("timeCreated").and_then(|x| x.as_str()) {
        out.push_str(&format!("    Creation time:          {t}\n"));
    }
    if let Some(t) = v.get("updated").and_then(|x| x.as_str()) {
        out.push_str(&format!("    Update time:            {t}\n"));
    }
    if let Some(sc) = v.get("storageClass").and_then(|x| x.as_str()) {
        out.push_str(&format!("    Storage class:          {sc}\n"));
    }
    let sz = v
        .get("size")
        .and_then(|x| {
            x.as_str()
                .map(|s| s.to_string())
                .or_else(|| x.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_else(|| "0".to_string());
    out.push_str(&format!("    Content-Length:         {sz}\n"));
    if let Some(ct) = v.get("contentType").and_then(|x| x.as_str()) {
        out.push_str(&format!("    Content-Type:           {ct}\n"));
    }
    if let Some(c) = v.get("crc32c").and_then(|x| x.as_str()) {
        out.push_str(&format!("    Hash (crc32c):          {c}\n"));
    }
    if let Some(m) = v.get("md5Hash").and_then(|x| x.as_str()) {
        out.push_str(&format!("    Hash (md5):             {m}\n"));
    }
    if let Some(e) = v.get("etag").and_then(|x| x.as_str()) {
        out.push_str(&format!("    ETag:                   {e}\n"));
    }
    if let Some(g) = v.get("generation").and_then(|x| {
        x.as_str()
            .map(|s| s.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    }) {
        out.push_str(&format!("    Generation:             {g}\n"));
    }
    if let Some(mg) = v.get("metageneration").and_then(|x| {
        x.as_str()
            .map(|s| s.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    }) {
        out.push_str(&format!("    Metageneration:         {mg}\n"));
    }
    if let Some(acl) = v.get("acl").filter(|x| !x.is_null()) {
        out.push_str(&format!(
            "    ACL:                    {}\n",
            serde_json::to_string(acl).unwrap_or_default()
        ));
    }
    out
}

fn parse_gsutil_retention_secs(raw: &str) -> Option<u64> {
    // Strictly match upstream `platform/gsutil/gslib/utils/retention_util.py`:
    // ONLY lowercase `<uint>[s|d|m|y]` where `m` = MONTHS (`31 * 86_400 = 2_678_400`s)
    // and `y` = YEARS (`31_557_600`s). Bare integers, `h`, `w`, and uppercase suffixes are rejected.
    let s = raw.trim();
    if s.len() < 2 {
        return None;
    }
    let last = s.chars().last()?;
    let mult: u64 = match last {
        's' => 1,
        'd' => 86_400,
        'm' => 31 * 86_400,
        'y' => 31_557_600,
        _ => return None,
    };
    let num_str = &s[..s.len() - last.len_utf8()];
    if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u64 = num_str.parse().ok()?;
    num.checked_mul(mult)
}
