use crate::crc32c::{crc32c, crc32c_base64};
use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::{HttpClient, HttpRequest, build_query_string, format_api_error};
use indexmap::IndexMap;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use std::io::{Read, Write};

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

fn encode_gs_seg(seg: &str, _cmd: &str, kind: &str) -> gcloud_core::Result<String> {
    if kind == "OBJECT" {
        encode_gs_object(seg)
    } else {
        encode_gs_bucket(seg)
    }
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
    let mut global_opts: std::collections::BTreeMap<(String, String), String> =
        std::collections::BTreeMap::new();
    let mut quiet = false;
    let mut i = 0;
    let mut seen_sub = false;
    while i < args.len() {
        let a = &args[i];
        if !seen_sub && a.starts_with('-') && a != "--help" {
            if a == "--" {
                seen_sub = true;
                i += 1;
                continue;
            }
            if a == "--version" {
                sub_args.push("version".to_string());
                seen_sub = true;
                i += 1;
                continue;
            }
            if a.starts_with("--") || a.len() < 2 {
                eprintln!("CommandException: Unrecognized global flag '{a}'.");
                return 1;
            }
            // Upstream `gslib/utils/arg_helper.py:32`: `getopt.getopt(sys.argv[1:], 'dDvo:?h:i:u:mq', ...)`
            // Supports attached values (`-oK=V`, `-hK:V`, `-uPROJ`, `-iSA`) and clusters (`-qoK=V`).
            let rest = &a[1..];
            let mut consumed_next = false;
            for (pos, ch) in rest.char_indices() {
                match ch {
                    'q' => quiet = true,
                    'm' | 'd' | 'D' => {}
                    '?' => {
                        print!("{}", gsutil_help_text(None));
                        return 0;
                    }
                    'v' => {
                        sub_args.push("version".to_string());
                        seen_sub = true;
                        break;
                    }
                    'i' | 'u' | 'h' | 'o' => {
                        let tail = &rest[pos + ch.len_utf8()..];
                        let val_str: String = if !tail.is_empty() {
                            tail.to_string()
                        } else if i + 1 < args.len() {
                            consumed_next = true;
                            args[i + 1].clone()
                        } else {
                            eprintln!("CommandException: option -{ch} requires argument");
                            return 1;
                        };
                        match ch {
                            'i' => gflags.impersonate_service_account = Some(val_str),
                            'u' => gflags.billing_project = Some(val_str),
                            'h' => {
                                let Some((raw_k, raw_v)) = val_str.split_once(':') else {
                                    eprintln!(
                                        "CommandException: Invalid -h header '{val_str}': expected 'Name:Value'."
                                    );
                                    return 1;
                                };
                                let k = raw_k.trim();
                                let v = raw_v.trim();
                                if !is_valid_http_header_name(k) || !is_valid_http_header_value(v) {
                                    eprintln!(
                                        "CommandException: Invalid HTTP header name or value in -h '{val_str}'."
                                    );
                                    return 1;
                                }
                                if k.eq_ignore_ascii_case("transfer-encoding")
                                    || k.eq_ignore_ascii_case("content-length")
                                    || k.eq_ignore_ascii_case("host")
                                {
                                    eprintln!(
                                        "CommandException: Disallowed HTTP framing header '{k}' in -h."
                                    );
                                    return 1;
                                }
                                global_headers.insert(k.to_string(), v.to_string());
                            }
                            'o' => {
                                let Some((lhs, val)) = val_str.split_once('=') else {
                                    eprintln!(
                                        "CommandException: Invalid -o option '{val_str}': expected 'section:option=value'."
                                    );
                                    return 1;
                                };
                                let Some((sec, key)) = lhs.split_once(':') else {
                                    eprintln!(
                                        "CommandException: Invalid -o option '{val_str}': expected 'section:option=value'."
                                    );
                                    return 1;
                                };
                                let sec_t = sec.trim();
                                let key_t = key.trim();
                                if sec_t.is_empty() || key_t.is_empty() {
                                    eprintln!(
                                        "CommandException: Invalid -o option '{val_str}': expected 'section:option=value'."
                                    );
                                    return 1;
                                }
                                global_opts.insert(
                                    (sec_t.to_string(), key_t.to_string()),
                                    val.to_string(),
                                );
                                if sec_t.eq_ignore_ascii_case("GSUtil")
                                    && key_t.eq_ignore_ascii_case("default_project_id")
                                    && gflags.project.is_none()
                                    && !val.trim().is_empty()
                                {
                                    gflags.project = Some(val.trim().to_string());
                                }
                            }
                            _ => {}
                        }
                        break;
                    }
                    _ => {
                        eprintln!("CommandException: Unrecognized global flag '{a}'.");
                        return 1;
                    }
                }
            }
            i += if consumed_next { 2 } else { 1 };
            continue;
        }
        seen_sub = true;
        sub_args.push(a.clone());
        i += 1;
    }
    let sub = sub_args.first().map(|s| s.as_str()).unwrap_or("help");
    let ctx = RuntimeContext::new(gflags, format!("gsutil.{sub}"));
    match execute_gsutil(&ctx, &sub_args, &global_headers, &global_opts, quiet) {
        Ok(bytes) => {
            let _ = std::io::stdout().write_all(&bytes);
            0
        }
        Err(e) => {
            let msg = e.to_string();
            if !msg.is_empty() {
                eprintln!("{msg}");
            }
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

fn gcs_append_user_project(ctx: &RuntimeContext, url: &str) -> String {
    if let Some(bp) = ctx
        .flags
        .billing_project
        .as_deref()
        .filter(|s| !s.is_empty())
        && !url.contains("userProject=")
    {
        let sep = if url.contains('?') { '&' } else { '?' };
        let enc = utf8_percent_encode(bp, GCS_ENCODE_SET);
        return format!("{url}{sep}userProject={enc}");
    }
    url.to_string()
}

trait GcsHttpExt {
    fn gcs_api_request(
        &self,
        ctx: &RuntimeContext,
        method: &str,
        url: &str,
        token: Option<&str>,
        body: Option<&Value>,
        extra_headers: Option<&IndexMap<String, String>>,
    ) -> gcloud_core::Result<gcloud_http::HttpResponse>;
}

impl GcsHttpExt for HttpClient {
    fn gcs_api_request(
        &self,
        ctx: &RuntimeContext,
        method: &str,
        url: &str,
        token: Option<&str>,
        body: Option<&Value>,
        extra_headers: Option<&IndexMap<String, String>>,
    ) -> gcloud_core::Result<gcloud_http::HttpResponse> {
        let final_url = gcs_append_user_project(ctx, url);
        self.api_request(ctx, method, &final_url, token, body, extra_headers)
    }
}

fn resolve_storage_base(ctx: &RuntimeContext) -> gcloud_core::Result<String> {
    if let Ok(emu) = std::env::var("STORAGE_EMULATOR_HOST")
        && !emu.is_empty()
    {
        let u = if emu.starts_with("http://") || emu.starts_with("https://") {
            emu
        } else {
            format!("http://{emu}")
        };
        return Ok(if u.ends_with('/') { u } else { format!("{u}/") });
    }
    ctx.try_resolve_api_base_url("storage", STORAGE_BASE)
}

fn has_gs_glob_meta(s: &str) -> bool {
    s.contains('*') || s.contains('?') || (s.contains('[') && s.contains(']'))
}

/// Python `fnmatch.fnmatch` semantics (`*` matches any sequence including `/`, `?` matches any
/// single char including `/`, `[...]` / `[!...]` matches character classes including `/`).
fn py_fnmatch(pat: &str, text: &str) -> bool {
    fn match_cc(p: &[char], start: usize, ch: char) -> Option<(bool, usize)> {
        let mut idx = start + 1;
        if idx >= p.len() {
            return None;
        }
        let negate = if p[idx] == '!' {
            idx += 1;
            true
        } else {
            false
        };
        let mut matched = false;
        let first_idx = idx;
        while idx < p.len() {
            if p[idx] == ']' && idx > first_idx {
                let final_match = if negate { !matched } else { matched };
                return Some((final_match, idx + 1));
            }
            if idx + 2 < p.len() && p[idx + 1] == '-' && p[idx + 2] != ']' {
                if ch >= p[idx] && ch <= p[idx + 2] {
                    matched = true;
                }
                idx += 3;
            } else {
                if ch == p[idx] {
                    matched = true;
                }
                idx += 1;
            }
        }
        None
    }
    fn rec(
        p: &[char],
        t: &[char],
        memo: &mut Vec<Vec<Option<bool>>>,
        pi: usize,
        ti: usize,
    ) -> bool {
        if let Some(cached) = memo[pi][ti] {
            return cached;
        }
        let res = if pi == p.len() {
            ti == t.len()
        } else if p[pi] == '*' {
            rec(p, t, memo, pi + 1, ti) || (ti < t.len() && rec(p, t, memo, pi, ti + 1))
        } else if p[pi] == '?' {
            ti < t.len() && rec(p, t, memo, pi + 1, ti + 1)
        } else if p[pi] == '[' {
            if ti < t.len() {
                if let Some((ok, next_pi)) = match_cc(p, pi, t[ti]) {
                    ok && rec(p, t, memo, next_pi, ti + 1)
                } else {
                    t[ti] == '[' && rec(p, t, memo, pi + 1, ti + 1)
                }
            } else {
                false
            }
        } else {
            ti < t.len() && p[pi] == t[ti] && rec(p, t, memo, pi + 1, ti + 1)
        };
        memo[pi][ti] = Some(res);
        res
    }
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut memo = vec![vec![None; t.len() + 1]; p.len() + 1];
    rec(&p, &t, &mut memo, 0, 0)
}

fn gs_glob_match(pat: &str, text: &str) -> bool {
    fn match_char_class(p: &[char], start: usize, ch: char) -> Option<(bool, usize)> {
        let mut idx = start + 1;
        if idx >= p.len() {
            return None;
        }
        let negate = if p[idx] == '!' || p[idx] == '^' {
            idx += 1;
            true
        } else {
            false
        };
        let mut matched = false;
        let first_idx = idx;
        while idx < p.len() {
            if p[idx] == ']' && idx > first_idx {
                let final_match = if negate { !matched } else { matched };
                return Some((final_match && ch != '/', idx + 1));
            }
            if idx + 2 < p.len() && p[idx + 1] == '-' && p[idx + 2] != ']' {
                if ch >= p[idx] && ch <= p[idx + 2] {
                    matched = true;
                }
                idx += 3;
            } else {
                if ch == p[idx] {
                    matched = true;
                }
                idx += 1;
            }
        }
        None
    }
    fn rec(
        p: &[char],
        t: &[char],
        memo: &mut Vec<Vec<Option<bool>>>,
        pi: usize,
        ti: usize,
    ) -> bool {
        if let Some(cached) = memo[pi][ti] {
            return cached;
        }
        let res = if pi == p.len() {
            ti == t.len()
        } else if p[pi] == '*' {
            let is_double = pi + 1 < p.len() && p[pi + 1] == '*';
            if is_double {
                let mut next_pi = pi + 2;
                while next_pi < p.len() && p[next_pi] == '*' {
                    next_pi += 1;
                }
                rec(p, t, memo, next_pi, ti) || (ti < t.len() && rec(p, t, memo, pi, ti + 1))
            } else {
                rec(p, t, memo, pi + 1, ti)
                    || (ti < t.len() && t[ti] != '/' && rec(p, t, memo, pi, ti + 1))
            }
        } else if p[pi] == '[' && ti < t.len() {
            if let Some((ok, next_pi)) = match_char_class(p, pi, t[ti]) {
                ok && rec(p, t, memo, next_pi, ti + 1)
            } else {
                t[ti] == '[' && rec(p, t, memo, pi + 1, ti + 1)
            }
        } else if ti < t.len() && ((p[pi] == '?' && t[ti] != '/') || p[pi] == t[ti]) {
            rec(p, t, memo, pi + 1, ti + 1)
        } else {
            false
        };
        memo[pi][ti] = Some(res);
        res
    }
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut memo = vec![vec![None; t.len() + 1]; p.len() + 1];
    rec(&p, &t, &mut memo, 0, 0)
}

fn execute_gsutil(
    ctx: &RuntimeContext,
    args: &[String],
    global_headers: &IndexMap<String, String>,
    _global_opts: &std::collections::BTreeMap<(String, String), String>,
    quiet: bool,
) -> gcloud_core::Result<Vec<u8>> {
    const KNOWN_GSUTIL_SUBCMDS: &[&str] = &[
        "version",
        "help",
        "--help",
        "-h",
        "hash",
        "ls",
        "cat",
        "cp",
        "mv",
        "rm",
        "mb",
        "rb",
        "stat",
        "du",
        "rsync",
        "setmeta",
        "versioning",
        "lifecycle",
        "cors",
        "label",
        "iam",
        "compose",
    ];
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    if !KNOWN_GSUTIL_SUBCMDS.contains(&sub) {
        return Err(gcloud_core::GcloudError::Message(format!(
            "CommandException: Invalid command \"{sub}\"."
        )));
    }
    // R25-S4-14 + R26-S4-20: Support `gsutil <valid_subcmd> --help` and `gsutil help <subcmd>`.
    if sub != "help"
        && sub != "--help"
        && sub != "-h"
        && args
            .iter()
            .skip(1)
            .take_while(|a| a.as_str() != "--")
            .any(|a| a == "--help")
    {
        return Ok(gsutil_help_text(Some(sub)).into_bytes());
    }
    match sub {
        "version" => Ok(b"gsutil version: 5.38\n".to_vec()),
        "help" | "--help" | "-h" => {
            Ok(gsutil_help_text(args.get(1).map(|s| s.as_str())).into_bytes())
        }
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
            let mut gcs_client: Option<(HttpClient, String, String)> = None;
            for path in targets {
                if path.starts_with("gs://") {
                    let (b, obj_opt) = parse_gs_url("hash", path)?;
                    let o_raw = obj_opt.ok_or_else(|| {
                        gcloud_core::GcloudError::Message(format!(
                            "CommandException: hash command requires an object URL: {path}"
                        ))
                    })?;
                    let (o, obj_gen) = split_obj_gen(o_raw);
                    let enc_b = encode_gs_bucket(b)?;
                    let enc_o = encode_gs_object(o)?;
                    if gcs_client.is_none() {
                        let http = HttpClient::from_context(ctx)?;
                        let tok = AuthManager::get_access_token(ctx, &http)?;
                        let base = resolve_storage_base(ctx)?;
                        gcs_client = Some((http, tok, base));
                    }
                    let (http, tok, base) = gcs_client.as_ref().unwrap();
                    let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                    if let Some(g) = obj_gen {
                        q.push(("generation", g));
                    }
                    let qs = build_query_string(&q);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(base, &format!("storage/v1/b/{enc_b}/o/{enc_o}"))
                    );
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.hash", &resp));
                    }
                    let val = resp.json()?;
                    out.push_str(&format!("Hashes [{fmt_label}] for {o}:\n"));
                    use base64::Engine;
                    if show_md5 && let Some(raw_md5) = val.get("md5Hash").and_then(|v| v.as_str()) {
                        let m_str = if use_hex {
                            base64::engine::general_purpose::STANDARD
                                .decode(raw_md5)
                                .map(|bs| bs.iter().map(|x| format!("{x:02x}")).collect::<String>())
                                .unwrap_or_else(|_| raw_md5.to_string())
                        } else {
                            raw_md5.to_string()
                        };
                        out.push_str(&format!("\tHash (md5):\t\t{m_str}\n"));
                    }
                    if show_crc && let Some(raw_crc) = val.get("crc32c").and_then(|v| v.as_str()) {
                        let c_str = if use_hex {
                            base64::engine::general_purpose::STANDARD
                                .decode(raw_crc)
                                .map(|bs| bs.iter().map(|x| format!("{x:02X}")).collect::<String>())
                                .unwrap_or_else(|_| raw_crc.to_string())
                        } else {
                            raw_crc.to_string()
                        };
                        out.push_str(&format!("\tHash (crc32c):\t\t{c_str}\n"));
                    }
                    continue;
                }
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
                        digest
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>()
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
                    let chars: Vec<char> = args[idx][1..].chars().collect();
                    let mut ci = 0;
                    while ci < chars.len() {
                        match chars[ci] {
                            'a' => ls_all_versions = true,
                            'b' => ls_buckets_only = true,
                            'd' => ls_dirs_only = true,
                            'e' => ls_etag = true,
                            'h' => ls_human = true,
                            'l' => ls_long = true,
                            'L' => ls_full = true,
                            'r' | 'R' => ls_recursive = true,
                            'p' => {
                                let byte_off: usize =
                                    1 + chars[..=ci].iter().map(|c| c.len_utf8()).sum::<usize>();
                                if byte_off < args[idx].len() {
                                    proj_override = Some(&args[idx][byte_off..]);
                                } else {
                                    if idx + 1 >= args.len() {
                                        return Err(gcloud_core::GcloudError::Message(
                                            "CommandException: Option '-p' requires an argument."
                                                .into(),
                                        ));
                                    }
                                    proj_override = Some(args[idx + 1].as_str());
                                    idx += 1;
                                }
                                break;
                            }
                            ch => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect option(s) specified: '-{ch}' for ls command."
                                )));
                            }
                        }
                        ci += 1;
                    }
                }
                idx += 1;
            }
            let ls_proj = if ls_full { "full" } else { "noAcl" };
            let targets = collect_positionals_skipping_flags(args, &["-p"]);
            let mut raw_ls_targets: Vec<(&str, &str, Option<&str>, bool)> =
                Vec::with_capacity(targets.len());
            let mut any_bucket_wild = false;
            for t in &targets {
                let (b, pref) = parse_gs_url("ls", t)?;
                let b_wild = has_gs_glob_meta(b);
                if b_wild {
                    any_bucket_wild = true;
                }
                if ls_buckets_only && pref.is_some() {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: ls -b request includes non-bucket URL: {t}"
                    )));
                }
                raw_ls_targets.push((*t, b, pref, b_wild));
            }
            let proj_for_empty = if targets.is_empty() || any_bucket_wild {
                Some(match proj_override {
                    Some(p) => p.to_string(),
                    None => ctx.require_project()?,
                })
            } else {
                None
            };
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let mut parsed_ls_targets: Vec<(String, String, String, Option<String>)> = Vec::new();
            let mut unmatched_bucket_wild = false;
            if any_bucket_wild {
                let proj = proj_for_empty.as_deref().unwrap();
                let mut all_buckets: Vec<String> = Vec::new();
                let mut pt: Option<String> = None;
                let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json"), ("project", proj), ("projection", ls_proj)];
                    if let Some(ref tok_p) = pt {
                        q.push(("pageToken", tok_p.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for b_item in items {
                            if let Some(n) = b_item.get("name").and_then(|v| v.as_str()) {
                                all_buckets.push(n.to_string());
                            }
                        }
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(npt) if !npt.is_empty() && seen.insert(npt.to_string()) => {
                            pt = Some(npt.to_string());
                        }
                        _ => break,
                    }
                }
                for (t, b_pat, pref, b_wild) in raw_ls_targets {
                    if b_wild {
                        let mut matched_b = 0usize;
                        for bn in &all_buckets {
                            if gs_glob_match(b_pat, bn) {
                                matched_b += 1;
                                let enc_b = encode_gs_bucket(bn)?;
                                parsed_ls_targets.push((
                                    t.to_string(),
                                    bn.clone(),
                                    enc_b,
                                    pref.map(str::to_string),
                                ));
                            }
                        }
                        if matched_b == 0 {
                            unmatched_bucket_wild = true;
                        }
                    } else {
                        let enc_b = encode_gs_bucket(b_pat)?;
                        parsed_ls_targets.push((
                            t.to_string(),
                            b_pat.to_string(),
                            enc_b,
                            pref.map(str::to_string),
                        ));
                    }
                }
            } else {
                for (t, b, pref, _) in raw_ls_targets {
                    let enc_b = encode_gs_bucket(b)?;
                    parsed_ls_targets.push((
                        t.to_string(),
                        b.to_string(),
                        enc_b,
                        pref.map(str::to_string),
                    ));
                }
            }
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
                    out.push_str(&format_gsutil_stat_object(&uri, o, true));
                } else if ls_long {
                    let sz_s = if ls_human {
                        format_gsutil_human_bytes(sz)
                    } else {
                        sz.to_string()
                    };
                    let raw_ts = o
                        .get("timeCreated")
                        .or_else(|| o.get("updated"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let ts = format_gsutil_ls_timestamp(raw_ts);
                    let mut line = format!("{sz_s:>10}  {ts}  {uri}");
                    if ls_all_versions
                        && let Some(mg) = o.get("metageneration").and_then(|v| {
                            v.as_str()
                                .map(|s| s.to_string())
                                .or_else(|| v.as_i64().map(|n| n.to_string()))
                        })
                    {
                        line.push_str(&format!("  metageneration={mg}"));
                    }
                    if ls_etag {
                        let et = o.get("etag").and_then(|v| v.as_str()).unwrap_or("");
                        line.push_str(&format!("  etag={et}"));
                    }
                    line.push('\n');
                    out.push_str(&line);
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
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.ls", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for b in items {
                            if let Some(n) = b.get("name").and_then(|v| v.as_str()) {
                                if ls_full {
                                    out.push_str(&format_gsutil_bucket_full(n, b));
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
                if unmatched_bucket_wild && parsed_ls_targets.is_empty() {
                    return Err(gcloud_core::GcloudError::Message(
                        "CommandException: One or more URLs matched no objects.".into(),
                    ));
                }
                for (_t, b, enc_b, _pref) in parsed_ls_targets {
                    let qs = build_query_string(&[("alt", "json"), ("projection", ls_proj)]);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                    );
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.ls", &resp));
                    }
                    let val = resp.json()?;
                    let name = val
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(b.as_str());
                    if ls_full {
                        out.push_str(&format_gsutil_bucket_full(name, &val));
                    } else {
                        out.push_str(&format!("gs://{name}/\n"));
                    }
                }
            } else {
                let mut unmatched_any = unmatched_bucket_wild;
                let mut total_objs: u64 = 0;
                let mut total_bytes: u64 = 0;
                for (_t, b_owned, enc_b, pref_owned) in parsed_ls_targets {
                    let b = b_owned.as_str();
                    let pref = pref_owned.as_deref();
                    let is_wild = pref.is_some_and(has_gs_glob_meta);
                    let has_multi_wild = pref.is_some_and(|p| {
                        p.contains("**")
                            || p.find(['*', '?', '['])
                                .is_some_and(|pos| p[pos..].contains('/'))
                    });
                    let api_prefix = pref.map(|p| {
                        let cut = p.find(['*', '?', '[']).unwrap_or(p.len());
                        &p[..cut]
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
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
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
                            let resp =
                                http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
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
            let mut targets: Vec<&str> = Vec::new();
            let mut after_dd = false;
            while idx < args.len() {
                let a = args[idx].as_str();
                if !after_dd && a == "--" {
                    after_dd = true;
                    idx += 1;
                    continue;
                }
                if !after_dd && a.starts_with('-') && a != "-" {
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
                    for (ci, ch) in a[1..].char_indices() {
                        match ch {
                            'h' => show_header = true,
                            'r' => {
                                let rest = &a[1 + ci + ch.len_utf8()..];
                                if !rest.is_empty() {
                                    range_val = Some(rest.to_string());
                                } else {
                                    if idx + 1 >= args.len() {
                                        return Err(gcloud_core::GcloudError::Message(
                                            "CommandException: Option '-r' requires an argument."
                                                .into(),
                                        ));
                                    }
                                    idx += 1;
                                    range_val = Some(args[idx].clone());
                                }
                                break;
                            }
                            other => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect option(s) specified: '-{other}' for cat command."
                                )));
                            }
                        }
                    }
                    idx += 1;
                    continue;
                }
                targets.push(a);
                idx += 1;
            }
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: Wrong number of arguments for \"cat\".".into(),
                ));
            }
            let mut extra_hdrs = global_headers.clone();
            if let Some(ref r) = range_val
                && r != "-"
            {
                if !is_valid_byte_range(r) {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid -r range value '{r}'."
                    )));
                }
                extra_hdrs.insert("Range".into(), format!("bytes={r}"));
            }
            enum CatTarget<'a> {
                Direct(&'a str, String, String, Option<&'a str>),
                Wildcard(&'a str, &'a str, String, &'a str),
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
                if has_gs_glob_meta(o) {
                    parsed_targets.push(CatTarget::Wildcard(t, b, enc_b, o));
                } else {
                    let enc = encode_gs_object(o)?;
                    parsed_targets.push(CatTarget::Direct(t, enc_b, enc, obj_gen));
                }
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let hdrs_opt = if extra_hdrs.is_empty() {
                None
            } else {
                Some(&extra_hdrs)
            };
            let mut out: Vec<u8> = Vec::new();
            let mut printed_one = false;
            for ct in parsed_targets {
                let objs_to_fetch: Vec<(String, String, String, Option<String>)> = match ct {
                    CatTarget::Direct(t, enc_b, enc, obj_gen) => {
                        vec![(t.to_string(), enc_b, enc, obj_gen.map(str::to_string))]
                    }
                    CatTarget::Wildcard(raw_t, b, enc_b, pat) => {
                        let pre = &pat[..pat.find(['*', '?', '[']).unwrap_or(pat.len())];
                        let mut matched_objs = Vec::new();
                        let mut page_token: Option<String> = None;
                        let mut seen_tokens: std::collections::HashSet<String> =
                            std::collections::HashSet::new();
                        for _page in 0..10_000usize {
                            let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                            if !pre.is_empty() {
                                q.push(("prefix", pre));
                            }
                            if let Some(ref pt) = page_token {
                                q.push(("pageToken", pt.as_str()));
                            }
                            let qs = build_query_string(&q);
                            let url = format!(
                                "{}?{qs}",
                                join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                            );
                            let resp =
                                http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                            if !resp.is_success() {
                                return Err(format_api_error("gsutil.cat", &resp));
                            }
                            let val = resp.json()?;
                            if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                                for o in items {
                                    if let Some(n) = o.get("name").and_then(|v| v.as_str())
                                        && gs_glob_match(pat, n)
                                    {
                                        let enc_n = encode_gs_object(n)?;
                                        matched_objs.push((
                                            format!("gs://{b}/{n}"),
                                            enc_b.clone(),
                                            enc_n,
                                            None,
                                        ));
                                    }
                                }
                            }
                            match val.get("nextPageToken").and_then(|v| v.as_str()) {
                                Some(pt)
                                    if !pt.is_empty() && seen_tokens.insert(pt.to_string()) =>
                                {
                                    page_token = Some(pt.to_string());
                                }
                                _ => break,
                            }
                        }
                        if matched_objs.is_empty() {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: No URLs matched: {raw_t}"
                            )));
                        }
                        matched_objs
                    }
                };
                for (display_t, enc_b, enc, obj_gen) in objs_to_fetch {
                    let mut q = vec![("alt", "media")];
                    if let Some(ref g) = obj_gen {
                        q.push(("generation", g.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                    );
                    let resp =
                        http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, hdrs_opt)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cat", &resp));
                    }
                    if show_header {
                        if printed_one {
                            eprintln!();
                        }
                        eprintln!("==> {display_t} <==");
                        printed_one = true;
                    }
                    // Preserve exact raw bytes — never transcode binary payloads through from_utf8_lossy!
                    out.extend_from_slice(&resp.body);
                }
            }
            Ok(out)
        }
        "cp" | "mv" => {
            // Upstream CP_SUB_ARGS = 'a:AcDeIL:MNnpPrRs:tUvz:Zj:J'
            // `mv` shares the exact same parser & per-item copy-then-delete semantics (always
            // implies `-r`, forbids moving a source bucket, and never deletes skipped `-n` items).
            let is_mv = sub == "mv";
            let cp_val_flags = ["-a", "-L", "-s", "-z", "-j"];
            let mut cp_recursive = is_mv;
            let mut cp_no_clobber = false;
            let mut cp_storage_class: Option<String> = None;
            let mut cp_predefined_acl: Option<String> = None;
            let mut pos: Vec<&str> = Vec::new();
            let mut ci = 1;
            let mut after_dd = false;
            while ci < args.len() {
                let a = args[ci].as_str();
                if !after_dd && a == "--" {
                    after_dd = true;
                    ci += 1;
                    continue;
                }
                if after_dd || !a.starts_with('-') || a == "-" {
                    pos.push(a);
                    ci += 1;
                    continue;
                }
                if cp_val_flags.contains(&a) {
                    if ci + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Option '{a}' requires an argument."
                        )));
                    }
                    let val = args[ci + 1].clone();
                    match a {
                        "-s" => cp_storage_class = Some(val),
                        "-a" => cp_predefined_acl = Some(val),
                        _ => {}
                    }
                    ci += 2;
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}' for {sub} command."
                    )));
                }
                let chars: Vec<char> = a[1..].chars().collect();
                for (k, ch) in chars.iter().enumerate() {
                    if matches!(ch, 'a' | 'L' | 's' | 'z' | 'j') {
                        let val = if k + 1 < chars.len() {
                            // Attached option value (e.g. `-sNEARLINE` or `-rsNEARLINE`)
                            chars[k + 1..].iter().collect::<String>()
                        } else {
                            if ci + 1 >= args.len() {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Option '-{ch}' requires an argument."
                                )));
                            }
                            ci += 1;
                            args[ci].clone()
                        };
                        match ch {
                            's' => cp_storage_class = Some(val),
                            'a' => cp_predefined_acl = Some(val),
                            _ => {}
                        }
                        break;
                    }
                    match ch {
                        'r' | 'R' => cp_recursive = true,
                        'n' => cp_no_clobber = true,
                        'A' | 'c' | 'D' | 'e' | 'I' | 'M' | 'N' | 'p' | 'P' | 't' | 'U' | 'v'
                        | 'Z' | 'J' => {}
                        _ => {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '-{ch}' for {sub} command."
                            )));
                        }
                    }
                }
                ci += 1;
            }
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "Usage: gsutil {sub} <src>... <dst>"
                )));
            }
            let dst = *pos.last().unwrap();
            let sources = &pos[..pos.len() - 1];
            if cp_storage_class.is_some() && !dst.starts_with("gs://") {
                return Err(gcloud_core::GcloudError::Message(
                    "CommandException: Cannot specify storage class for a non-cloud destination."
                        .into(),
                ));
            }
            if is_mv {
                for &src in sources {
                    if src.starts_with("gs://") {
                        let (_, sobj) = strip_gs_preserve_slash(src);
                        if sobj.is_none() {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Moving a bucket ({src}) is not supported."
                            )));
                        }
                    }
                }
            }
            if sources.len() > 1
                && !dst.starts_with("gs://")
                && dst != "-"
                && !std::path::Path::new(dst).is_dir()
            {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: Destination URL must name a directory when copying multiple sources ({dst})."
                )));
            }
            // R25-S4-12: Pure local-to-local `gsutil cp`/`mv` must work without requiring GCS auth.
            let needs_gcs =
                dst.starts_with("gs://") || sources.iter().any(|s| s.starts_with("gs://"));
            if !needs_gcs {
                let mut stdout_bytes = Vec::new();
                for src in sources {
                    if *src == "-" {
                        let mut data = Vec::new();
                        std::io::stdin().read_to_end(&mut data)?;
                        if dst == "-" {
                            stdout_bytes.extend_from_slice(&data);
                        } else {
                            let dst_path = std::path::Path::new(dst);
                            if cp_no_clobber && dst_path.exists() {
                                continue;
                            }
                            if let Some(parent) =
                                dst_path.parent().filter(|p| !p.as_os_str().is_empty())
                            {
                                std::fs::create_dir_all(parent)?;
                            }
                            std::fs::write(dst_path, &data)?;
                        }
                        continue;
                    }
                    let src_path = std::path::Path::new(src);
                    if !src_path.exists() {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: No URLs matched: {src}"
                        )));
                    }
                    if src_path.is_dir() {
                        if !cp_recursive {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "Omitting directory \"file://{src}\". (Did you mean to do cp -r?)"
                            )));
                        }
                        copy_local_dir_recursive(
                            src_path,
                            std::path::Path::new(dst),
                            cp_no_clobber,
                            is_mv,
                        )?;
                    } else if dst == "-" {
                        let data = std::fs::read(src_path)?;
                        stdout_bytes.extend_from_slice(&data);
                    } else {
                        let dst_path = std::path::Path::new(dst);
                        let final_dst = if dst_path.is_dir() || dst.ends_with('/') {
                            let fname = src_path.file_name().ok_or_else(|| {
                                gcloud_core::GcloudError::Message(format!(
                                    "Invalid source path: {src}"
                                ))
                            })?;
                            dst_path.join(fname)
                        } else {
                            dst_path.to_path_buf()
                        };
                        if cp_no_clobber && final_dst.exists() {
                            // Never delete source when `-n` skipped the copy!
                            continue;
                        }
                        if let Some(parent) =
                            final_dst.parent().filter(|p| !p.as_os_str().is_empty())
                        {
                            std::fs::create_dir_all(parent)?;
                        }
                        let same_file = matches!(
                            (src_path.canonicalize(), final_dst.canonicalize()),
                            (Ok(cs), Ok(cd)) if cs == cd
                        );
                        if !same_file {
                            std::fs::copy(src_path, &final_dst)?;
                            if is_mv {
                                std::fs::remove_file(src_path)?;
                            }
                        }
                    }
                }
                return Ok(stdout_bytes);
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let mut stdout_bytes: Vec<u8> = Vec::new();
            let list_gcs_src_objects = |enc_sb: &str,
                                        sobj: Option<&str>,
                                        recursive: bool|
             -> gcloud_core::Result<
                Vec<(String, Option<String>, String)>,
            > {
                let is_wild = sobj.is_some_and(has_gs_glob_meta);
                let is_dir = sobj.is_none() || sobj.is_some_and(|s| s.ends_with('/'));
                if !is_wild && !recursive && !is_dir {
                    let so_raw = sobj.unwrap();
                    let (so, src_gen) = split_obj_gen(so_raw);
                    let fname = so.rsplit('/').next().unwrap_or(so).to_string();
                    return Ok(vec![(so.to_string(), src_gen.map(str::to_string), fname)]);
                }
                let (pat_no_gen, explicit_gen) = match sobj {
                    Some(s) => {
                        let (n, g) = split_obj_gen(s);
                        (Some(n), g)
                    }
                    None => (None, None),
                };
                let api_prefix = pat_no_gen.map(|p| {
                    let cut = p.find(['*', '?', '[']).unwrap_or(p.len());
                    &p[..cut]
                });
                let base_dir = pat_no_gen
                    .map(|p| {
                        if is_wild {
                            let cut = p.find(['*', '?', '[']).unwrap_or(p.len());
                            p[..cut]
                                .rsplit_once('/')
                                .map(|(d, _)| format!("{d}/"))
                                .unwrap_or_default()
                        } else if p.ends_with('/') {
                            p.to_string()
                        } else {
                            format!("{p}/")
                        }
                    })
                    .unwrap_or_default();
                let mut matched = Vec::new();
                let mut pt: Option<String> = None;
                let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                    if !recursive && is_wild && !pat_no_gen.is_some_and(|p| p.contains("**")) {
                        q.push(("delimiter", "/"));
                    }
                    if let Some(p) = api_prefix.filter(|s| !s.is_empty()) {
                        q.push(("prefix", p));
                    }
                    if let Some(ref tok_p) = pt {
                        q.push(("pageToken", tok_p.as_str()));
                    }
                    let qs = build_query_string(&q);
                    let url = format!(
                        "{}?{qs}",
                        join_gcs_url(&base, &format!("storage/v1/b/{enc_sb}/o"))
                    );
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        return Err(format_api_error("gsutil.cp", &resp));
                    }
                    let val = resp.json()?;
                    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                        for it in items {
                            let Some(name) = it.get("name").and_then(|v| v.as_str()) else {
                                continue;
                            };
                            if let Some(pat) = pat_no_gen {
                                if is_wild {
                                    let rec_pat = format!("{}/**", pat.trim_end_matches('/'));
                                    if !gs_glob_match(pat, name)
                                        && !(recursive && gs_glob_match(&rec_pat, name))
                                    {
                                        continue;
                                    }
                                } else if !pat.ends_with('/') {
                                    let dir_p = format!("{pat}/");
                                    if name != pat && !name.starts_with(&dir_p) {
                                        continue;
                                    }
                                }
                            }
                            let rel = if !base_dir.is_empty() && name.starts_with(&base_dir) {
                                name[base_dir.len()..].to_string()
                            } else if !recursive {
                                name.rsplit('/').next().unwrap_or(name).to_string()
                            } else {
                                name.to_string()
                            };
                            matched.push((name.to_string(), explicit_gen.map(str::to_string), rel));
                        }
                    }
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(npt) if !npt.is_empty() && seen.insert(npt.to_string()) => {
                            pt = Some(npt.to_string());
                        }
                        _ => break,
                    }
                }
                if matched.is_empty() {
                    return Err(gcloud_core::GcloudError::Message(
                        "CommandException: No URLs matched.".into(),
                    ));
                }
                Ok(matched)
            };
            let build_rewrite_metadata_body = || -> Option<serde_json::Value> {
                let mut body_obj = serde_json::Map::new();
                if let Some(ref sc) = cp_storage_class {
                    body_obj.insert("storageClass".into(), json!(sc));
                }
                let mut custom_meta = serde_json::Map::new();
                for (hk, hv) in global_headers {
                    let low = hk.to_ascii_lowercase();
                    if low.starts_with("x-goog-meta-") {
                        // Preserve original case of custom metadata key after `x-goog-meta-`.
                        let mk = &hk["x-goog-meta-".len()..];
                        custom_meta.insert(mk.to_string(), json!(hv));
                    } else {
                        match low.as_str() {
                            "content-type" => {
                                body_obj.insert("contentType".into(), json!(hv));
                            }
                            "cache-control" => {
                                body_obj.insert("cacheControl".into(), json!(hv));
                            }
                            "content-disposition" => {
                                body_obj.insert("contentDisposition".into(), json!(hv));
                            }
                            "content-encoding" => {
                                body_obj.insert("contentEncoding".into(), json!(hv));
                            }
                            "content-language" => {
                                body_obj.insert("contentLanguage".into(), json!(hv));
                            }
                            _ => {}
                        }
                    }
                }
                if !custom_meta.is_empty() {
                    body_obj.insert("metadata".into(), serde_json::Value::Object(custom_meta));
                }
                if body_obj.is_empty() {
                    None
                } else {
                    Some(serde_json::Value::Object(body_obj))
                }
            };
            for &src in sources {
                if src.starts_with("gs://") && dst.starts_with("gs://") {
                    let (sb, sobj) = strip_gs_preserve_slash(src);
                    let enc_sb = encode_gs_bucket(sb)?;
                    if sobj.is_none() && !cp_recursive {
                        return Err(gcloud_core::GcloudError::Message(
                            "Source URL must include object name".into(),
                        ));
                    }
                    let src_items = list_gcs_src_objects(&enc_sb, sobj, cp_recursive)?;
                    let multi_items = src_items.len() > 1 || sources.len() > 1 || cp_recursive;
                    let (db, dobj_opt) = strip_gs_preserve_slash(dst);
                    let enc_db = encode_gs_bucket(db)?;
                    let req_json = build_rewrite_metadata_body();
                    for (so, src_gen, rel_name) in src_items {
                        let enc_so = encode_gs_object(&so)?;
                        let dst_obj_name = match dobj_opt {
                            Some(o) if !o.ends_with('/') && !multi_items => o.to_string(),
                            Some(o) => {
                                if o.ends_with('/') {
                                    format!("{o}{rel_name}")
                                } else {
                                    format!("{o}/{rel_name}")
                                }
                            }
                            None => rel_name,
                        };
                        let enc_do = encode_gs_object(&dst_obj_name)?;
                        let mut rewrite_token: Option<String> = None;
                        let mut skipped_no_clobber = false;
                        for _step in 0..10_000usize {
                            let mut q: Vec<(&str, &str)> = vec![("alt", "json")];
                            if let Some(ref g) = src_gen {
                                q.push(("sourceGeneration", g.as_str()));
                            }
                            if cp_no_clobber {
                                q.push(("ifGenerationMatch", "0"));
                            }
                            if let Some(ref acl) = cp_predefined_acl {
                                q.push(("destinationPredefinedAcl", acl.as_str()));
                            }
                            if let Some(ref rt) = rewrite_token {
                                q.push(("rewriteToken", rt.as_str()));
                            }
                            let qs = build_query_string(&q);
                            let url = format!(
                                "{}?{qs}",
                                join_gcs_url(
                                    &base,
                                    &format!(
                                        "storage/v1/b/{enc_sb}/o/{enc_so}/rewriteTo/b/{enc_db}/o/{enc_do}"
                                    )
                                )
                            );
                            let resp = http.api_request(
                                ctx,
                                "POST",
                                &url,
                                Some(&tok),
                                req_json.as_ref(),
                                None,
                            )?;
                            if cp_no_clobber && resp.status == 412 {
                                skipped_no_clobber = true;
                                break;
                            }
                            if !resp.is_success() {
                                return Err(format_api_error(&format!("gsutil.{sub}"), &resp));
                            }
                            let val = resp.json()?;
                            if val.get("done").and_then(|v| v.as_bool()).unwrap_or(true) {
                                break;
                            }
                            match val.get("rewriteToken").and_then(|v| v.as_str()) {
                                Some(rt) if !rt.is_empty() => rewrite_token = Some(rt.to_string()),
                                _ => break,
                            }
                        }
                        if is_mv && !skipped_no_clobber && !(sb == db && so == dst_obj_name) {
                            let mut dq = vec![("alt", "json")];
                            if let Some(ref g) = src_gen {
                                dq.push(("generation", g.as_str()));
                            }
                            let durl = format!(
                                "{}?{}",
                                join_gcs_url(&base, &format!("storage/v1/b/{enc_sb}/o/{enc_so}")),
                                build_query_string(&dq)
                            );
                            let dresp =
                                http.gcs_api_request(ctx, "DELETE", &durl, Some(&tok), None, None)?;
                            if !dresp.is_success() {
                                return Err(format_api_error("gsutil.mv", &dresp));
                            }
                        }
                    }
                } else if src.starts_with("gs://") && !dst.starts_with("gs://") {
                    let (b, obj) = strip_gs_preserve_slash(src);
                    let enc_b = encode_gs_bucket(b)?;
                    if obj.is_none() && !cp_recursive {
                        return Err(gcloud_core::GcloudError::Message(
                            "Source URL must include object name".into(),
                        ));
                    }
                    let src_items = list_gcs_src_objects(&enc_b, obj, cp_recursive)?;
                    let dst_path = std::path::Path::new(dst);
                    if src_items.len() > 1
                        && dst != "-"
                        && !dst_path.is_dir()
                        && !dst.ends_with('/')
                    {
                        return Err(gcloud_core::GcloudError::Message(format!(
                            "CommandException: Destination URL must name a directory when copying multiple sources ({dst})."
                        )));
                    }
                    for (o, obj_gen, rel_name) in src_items {
                        let enc = encode_gs_object(&o)?;
                        let mut q = vec![("alt", "media")];
                        if let Some(ref g) = obj_gen {
                            q.push(("generation", g.as_str()));
                        }
                        let qs = build_query_string(&q);
                        let url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                        );
                        let hdrs_opt = if global_headers.is_empty() {
                            None
                        } else {
                            Some(global_headers)
                        };
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, hdrs_opt)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.cp", &resp));
                        }
                        if dst == "-" {
                            stdout_bytes.extend_from_slice(&resp.body);
                        } else {
                            let target_path = if dst_path.is_dir() || dst.ends_with('/') {
                                // CRITICAL SECURITY: reject path traversal (`..`, leading `/`, `\`, NUL)
                                // in remote GCS object names before joining onto a local destination dir.
                                let rel_p = std::path::Path::new(&rel_name);
                                let unsafe_rel = rel_name.contains('\0')
                                    || rel_name.contains('\\')
                                    || rel_p.components().any(|c| {
                                        matches!(
                                            c,
                                            std::path::Component::ParentDir
                                                | std::path::Component::RootDir
                                                | std::path::Component::Prefix(_)
                                        )
                                    });
                                if unsafe_rel {
                                    return Err(gcloud_core::GcloudError::Message(format!(
                                        "CommandException: Invalid destination path for object '{rel_name}': path traversal is not allowed."
                                    )));
                                }
                                dst_path.join(rel_p)
                            } else {
                                dst_path.to_path_buf()
                            };
                            if cp_no_clobber && target_path.exists() {
                                continue;
                            }
                            if let Some(parent) = target_path.parent()
                                && !parent.as_os_str().is_empty()
                            {
                                std::fs::create_dir_all(parent)?;
                            }
                            std::fs::write(target_path, &resp.body)?;
                            if is_mv {
                                let mut dq = vec![("alt", "json")];
                                if let Some(ref g) = obj_gen {
                                    dq.push(("generation", g.as_str()));
                                }
                                let durl = format!(
                                    "{}?{}",
                                    join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}")),
                                    build_query_string(&dq)
                                );
                                let dresp = http.gcs_api_request(
                                    ctx,
                                    "DELETE",
                                    &durl,
                                    Some(&tok),
                                    None,
                                    None,
                                )?;
                                if !dresp.is_success() {
                                    return Err(format_api_error("gsutil.mv", &dresp));
                                }
                            }
                        }
                    }
                } else if !src.starts_with("gs://") && dst.starts_with("gs://") {
                    let (b, obj_opt) = strip_gs_preserve_slash(dst);
                    let enc_b = encode_gs_bucket(b)?;
                    let mut upload_pairs: Vec<(Option<std::path::PathBuf>, String)> = Vec::new();
                    if src == "-" {
                        let obj_name = match obj_opt {
                            Some(o) if !o.ends_with('/') && sources.len() == 1 => o.to_string(),
                            Some(o) => {
                                if o.ends_with('/') {
                                    format!("{o}stdin")
                                } else {
                                    format!("{o}/stdin")
                                }
                            }
                            None => {
                                return Err(gcloud_core::GcloudError::Message(
                                    "Destination object name required when copying from stdin (-)"
                                        .into(),
                                ));
                            }
                        };
                        upload_pairs.push((None, obj_name));
                    } else {
                        let src_path = std::path::Path::new(src);
                        if src_path.is_dir() {
                            if !cp_recursive {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "Omitting directory \"file://{src}\". (Did you mean to copy with -r?)"
                                )));
                            }
                            fn collect_dir_files(
                                root: &std::path::Path,
                                cur: &std::path::Path,
                                out: &mut Vec<(std::path::PathBuf, String)>,
                            ) -> std::io::Result<()> {
                                let mut entries: Vec<_> =
                                    std::fs::read_dir(cur)?.filter_map(|e| e.ok()).collect();
                                entries.sort_by_key(|e| e.file_name());
                                for ent in entries {
                                    let p = ent.path();
                                    if p.is_dir() {
                                        collect_dir_files(root, &p, out)?;
                                    } else if p.is_file() {
                                        let rel = p
                                            .strip_prefix(root)
                                            .unwrap_or(&p)
                                            .to_string_lossy()
                                            .replace('\\', "/");
                                        out.push((p, rel));
                                    }
                                }
                                Ok(())
                            }
                            let dir_name =
                                src_path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                            let mut files = Vec::new();
                            collect_dir_files(src_path, src_path, &mut files)?;
                            let dst_base = obj_opt
                                .map(|o| o.trim_end_matches('/').to_string())
                                .filter(|o| !o.is_empty());
                            for (fp, rel) in files {
                                let obj_name = match (&dst_base, dir_name.is_empty()) {
                                    (Some(db), false) => format!("{db}/{dir_name}/{rel}"),
                                    (Some(db), true) => format!("{db}/{rel}"),
                                    (None, false) => format!("{dir_name}/{rel}"),
                                    (None, true) => rel,
                                };
                                upload_pairs.push((Some(fp), obj_name));
                            }
                        } else {
                            let obj_name = match obj_opt {
                                Some(o) if !o.ends_with('/') && sources.len() == 1 => o.to_string(),
                                Some(o) => {
                                    let fname = src_path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("object");
                                    if o.ends_with('/') {
                                        format!("{o}{fname}")
                                    } else {
                                        format!("{o}/{fname}")
                                    }
                                }
                                None => src_path
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("object")
                                    .to_string(),
                            };
                            upload_pairs.push((Some(src_path.to_path_buf()), obj_name));
                        }
                    }

                    for (file_path_opt, obj_name) in upload_pairs {
                        let guessed_ct = file_path_opt
                            .as_deref()
                            .and_then(|p| p.extension().and_then(|e| e.to_str()))
                            .map(|ext| match ext.to_ascii_lowercase().as_str() {
                                "json" => "application/json",
                                "txt" | "log" | "md" => "text/plain",
                                "html" | "htm" => "text/html",
                                "css" => "text/css",
                                "js" | "mjs" => "application/javascript",
                                "csv" => "text/csv",
                                "xml" => "application/xml",
                                "yaml" | "yml" => "application/x-yaml",
                                "pdf" => "application/pdf",
                                "png" => "image/png",
                                "jpg" | "jpeg" => "image/jpeg",
                                "gif" => "image/gif",
                                "svg" => "image/svg+xml",
                                "webp" => "image/webp",
                                "gz" => "application/gzip",
                                "zip" => "application/zip",
                                "tar" => "application/x-tar",
                                _ => "application/octet-stream",
                            })
                            .unwrap_or("application/octet-stream");
                        let data = match file_path_opt.as_ref() {
                            None => {
                                use std::io::Read;
                                let mut buf = Vec::new();
                                std::io::stdin().read_to_end(&mut buf)?;
                                buf
                            }
                            Some(fp) => std::fs::read(fp)?,
                        };
                        let ct = global_headers
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| guessed_ct.to_string());
                        let mut meta_obj = serde_json::Map::new();
                        let mut custom_meta = serde_json::Map::new();
                        let mut has_obj_metadata = cp_storage_class.is_some();
                        if let Some(ref sc) = cp_storage_class {
                            meta_obj.insert("storageClass".into(), json!(sc));
                        }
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
                                meta_obj.insert(
                                    "metadata".into(),
                                    serde_json::Value::Object(custom_meta),
                                );
                            }
                            let meta_bytes =
                                serde_json::to_vec(&serde_json::Value::Object(meta_obj))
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
                            mp.extend_from_slice(
                                format!(
                                    "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n"
                                )
                                .as_bytes(),
                            );
                            mp.extend_from_slice(&meta_bytes);
                            mp.extend_from_slice(
                                format!("\r\n--{boundary}\r\nContent-Type: {ct}\r\n\r\n")
                                    .as_bytes(),
                            );
                            mp.extend_from_slice(&data);
                            mp.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
                            headers.insert(
                                "content-type".into(),
                                format!("multipart/related; boundary={boundary}"),
                            );
                            let mut q = vec![("uploadType", "multipart")];
                            if cp_no_clobber {
                                q.push(("ifGenerationMatch", "0"));
                            }
                            if let Some(ref acl) = cp_predefined_acl {
                                q.push(("predefinedAcl", acl.as_str()));
                            }
                            let qs = build_query_string(&q);
                            (
                                format!(
                                    "{}?{qs}",
                                    join_gcs_url(&base, &format!("upload/storage/v1/b/{enc_b}/o"))
                                ),
                                mp,
                            )
                        } else {
                            headers.insert("content-type".into(), ct);
                            let mut q = vec![("name", obj_name.as_str()), ("uploadType", "media")];
                            if cp_no_clobber {
                                q.push(("ifGenerationMatch", "0"));
                            }
                            if let Some(ref acl) = cp_predefined_acl {
                                q.push(("predefinedAcl", acl.as_str()));
                            }
                            let qs = build_query_string(&q);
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
                        let final_url = gcs_append_user_project(ctx, &url);
                        let resp = http.execute(&HttpRequest {
                            method: "POST".into(),
                            url: final_url,
                            headers,
                            body: req_body,
                        })?;
                        if cp_no_clobber && resp.status == 412 {
                            continue;
                        }
                        if !resp.is_success() {
                            return Err(format_api_error(&format!("gsutil.{sub}"), &resp));
                        }
                        if is_mv && let Some(ref fp) = file_path_opt {
                            let _ = std::fs::remove_file(fp);
                        }
                    }
                } else {
                    return Err(gcloud_core::GcloudError::Message(
                        "gsutil cp currently supports local <-> gs:// and gs:// -> gs:// transfers"
                            .into(),
                    ));
                }
            }
            Ok(stdout_bytes)
        }
        "du" => {
            // Upstream du supported_sub_args = '0ace:hsX:'
            let mut exclude_globs: Vec<String> = Vec::new();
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
                        exclude_globs.push(args[di + 1].clone());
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
                            exclude_globs.push(pat.to_string());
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
                    let chars: Vec<char> = a[1..].chars().collect();
                    let mut ci = 0;
                    while ci < chars.len() {
                        match chars[ci] {
                            '0' => du_zero = true,
                            'a' => du_all_versions = true,
                            'c' => du_grand_total = true,
                            'h' => du_human = true,
                            's' => du_summary = true,
                            opt @ ('e' | 'X') => {
                                let byte_off: usize =
                                    1 + chars[..=ci].iter().map(|c| c.len_utf8()).sum::<usize>();
                                let opt_val = if byte_off < a.len() {
                                    &a[byte_off..]
                                } else {
                                    if di + 1 >= args.len() {
                                        return Err(gcloud_core::GcloudError::Message(format!(
                                            "CommandException: Option '-{opt}' requires an argument."
                                        )));
                                    }
                                    di += 1;
                                    args[di].as_str()
                                };
                                if opt == 'e' {
                                    exclude_globs.push(opt_val.to_string());
                                } else {
                                    let raw_x = if opt_val == "-" {
                                        use std::io::Read;
                                        let mut buf = String::new();
                                        std::io::stdin().read_to_string(&mut buf)?;
                                        buf
                                    } else {
                                        std::fs::read_to_string(opt_val)?
                                    };
                                    for line in raw_x.lines() {
                                        let pat = line.trim();
                                        if !pat.is_empty() {
                                            exclude_globs.push(pat.to_string());
                                        }
                                    }
                                }
                                break;
                            }
                            ch => {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect option(s) specified: '-{ch}' for du command."
                                )));
                            }
                        }
                        ci += 1;
                    }
                }
                di += 1;
            }
            let raw_targets = collect_positionals_skipping_flags(args, &["-e", "-X"]);
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let mut parsed_du_targets: Vec<(String, String, Option<String>, String)> = Vec::new();
            if raw_targets.is_empty() || raw_targets == ["gs://"] {
                let proj = ctx.require_project()?;
                let mut b_pt: Option<String> = None;
                let mut b_seen: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for _page in 0..10_000usize {
                    let mut bq = vec![
                        ("alt", "json"),
                        ("project", proj.as_str()),
                        ("projection", "noAcl"),
                    ];
                    if let Some(ref tok_p) = b_pt {
                        bq.push(("pageToken", tok_p.as_str()));
                    }
                    let qs = build_query_string(&bq);
                    let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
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
                    match val.get("nextPageToken").and_then(|v| v.as_str()) {
                        Some(pt) if !pt.is_empty() && b_seen.insert(pt.to_string()) => {
                            b_pt = Some(pt.to_string());
                        }
                        _ => break,
                    }
                }
            } else {
                let mut cached_proj_buckets: Option<Vec<String>> = None;
                for t in &raw_targets {
                    let (b, pref) = parse_gs_url("du", t)?;
                    if has_gs_glob_meta(b) {
                        if cached_proj_buckets.is_none() {
                            let proj = ctx.require_project()?;
                            let mut bnames = Vec::new();
                            let mut b_pt: Option<String> = None;
                            let mut b_seen: std::collections::HashSet<String> =
                                std::collections::HashSet::new();
                            for _page in 0..10_000usize {
                                let mut bq = vec![
                                    ("alt", "json"),
                                    ("project", proj.as_str()),
                                    ("projection", "noAcl"),
                                ];
                                if let Some(ref tok_p) = b_pt {
                                    bq.push(("pageToken", tok_p.as_str()));
                                }
                                let qs = build_query_string(&bq);
                                let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                                let resp =
                                    http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                                if !resp.is_success() {
                                    return Err(format_api_error("gsutil.du", &resp));
                                }
                                let val = resp.json()?;
                                if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                                    for bi in items {
                                        if let Some(bn) = bi.get("name").and_then(|v| v.as_str()) {
                                            bnames.push(bn.to_string());
                                        }
                                    }
                                }
                                match val.get("nextPageToken").and_then(|v| v.as_str()) {
                                    Some(pt) if !pt.is_empty() && b_seen.insert(pt.to_string()) => {
                                        b_pt = Some(pt.to_string());
                                    }
                                    _ => break,
                                }
                            }
                            cached_proj_buckets = Some(bnames);
                        }
                        for bn in cached_proj_buckets.as_deref().unwrap_or(&[]) {
                            if gs_glob_match(b, bn) {
                                let enc_b = encode_gs_bucket(bn)?;
                                let disp = match pref {
                                    Some(p) => format!("gs://{bn}/{p}"),
                                    None => format!("gs://{bn}"),
                                };
                                parsed_du_targets.push((
                                    bn.clone(),
                                    enc_b,
                                    pref.map(str::to_string),
                                    disp,
                                ));
                            }
                        }
                    } else {
                        let enc_b = encode_gs_bucket(b)?;
                        parsed_du_targets.push((
                            b.to_string(),
                            enc_b,
                            pref.map(str::to_string),
                            (*t).to_string(),
                        ));
                    }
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
                let is_wild = pref.is_some_and(has_gs_glob_meta);
                let api_prefix = pref.map(|p| {
                    let cut = p.find(['*', '?', '[']).unwrap_or(p.len());
                    &p[..cut]
                });
                let mut target_sum: u64 = 0;
                let mut matched_any = false;
                let mut subdir_totals: std::collections::BTreeMap<String, u64> =
                    std::collections::BTreeMap::new();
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
                    let resp = http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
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
                                // Upstream `gsutil du -e / -X`: Python `fnmatch.fnmatch(full_uri, pat)`
                                // (`*` matches `/` too, anchored against the full `gs://...` URL,
                                // with no bare-basename fallback).
                                if exclude_globs.iter().any(|pat| py_fnmatch(pat, &full_uri)) {
                                    continue;
                                }
                                matched_any = true;
                                target_sum += sz_u64;
                                grand_total += sz_u64;
                                if !du_summary {
                                    let sz_s = fmt_sz(sz_u64);
                                    out.push_str(&format!("{sz_s:<11}  {full_uri}{term}"));
                                    // Accumulate subdirectory subtotals matching upstream `gsutil du`
                                    // without producing double slashes (`dir//`) when `pref` omits trailing `/`.
                                    let base_pref = pref.unwrap_or("").trim_end_matches('/');
                                    let rel = if base_pref.is_empty() {
                                        n
                                    } else if let Some(rest) =
                                        n.strip_prefix(&format!("{base_pref}/"))
                                    {
                                        *subdir_totals
                                            .entry(format!("{base_pref}/"))
                                            .or_insert(0) += sz_u64;
                                        rest
                                    } else {
                                        ""
                                    };
                                    if rel.contains('/') {
                                        let mut acc = if base_pref.is_empty() {
                                            String::new()
                                        } else {
                                            format!("{base_pref}/")
                                        };
                                        let segs: Vec<&str> = rel.split('/').collect();
                                        for seg in &segs[..segs.len() - 1] {
                                            if seg.is_empty() {
                                                continue;
                                            }
                                            acc.push_str(seg);
                                            acc.push('/');
                                            *subdir_totals.entry(acc.clone()).or_insert(0) +=
                                                sz_u64;
                                        }
                                    }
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
                if is_wild && !matched_any && exclude_globs.is_empty() {
                    return Err(gcloud_core::GcloudError::Message(
                        "CommandException: One or more URLs matched no objects.".into(),
                    ));
                }
                if du_summary {
                    let sz_s = fmt_sz(target_sum);
                    let display_t = if pref.is_none() {
                        raw_t.trim_end_matches('/')
                    } else {
                        raw_t.as_str()
                    };
                    out.push_str(&format!("{sz_s:<11}  {display_t}{term}"));
                } else {
                    // Upstream `gsutil du` emits deepest subdirectories before their parents.
                    let mut ordered_subs: Vec<(String, u64)> = subdir_totals.into_iter().collect();
                    ordered_subs.sort_by(|(a, _), (b, _)| {
                        let da = a.matches('/').count();
                        let db = b.matches('/').count();
                        db.cmp(&da).then_with(|| a.cmp(b))
                    });
                    for (sub_dir, sub_sz) in ordered_subs {
                        let sz_s = fmt_sz(sub_sz);
                        out.push_str(&format!("{sz_s:<11}  gs://{b}/{sub_dir}{term}"));
                    }
                }
            }
            if du_grand_total {
                let sz_s = fmt_sz(grand_total);
                out.push_str(&format!("{sz_s:<11}  total{term}"));
            }
            Ok(out.into_bytes())
        }
        "mb" => {
            let mut proj_override: Option<&str> = None;
            let mut loc_override: Option<&str> = None;
            let mut class_override: Option<String> = None;
            let mut ubla_override: Option<bool> = None;
            let mut pap_override: Option<&str> = None;
            let mut rpo_override: Option<&str> = None;
            let mut retention_override: Option<&str> = None;
            let mut kms_key_override: Option<&str> = None;
            let mut placement_override: Option<&str> = None;
            let mut autoclass_enabled = false;
            let normalize_mb_storage_class = |val: &str| -> String {
                match val.to_ascii_lowercase().as_str() {
                    "s" | "std" | "standard" => "standard".to_string(),
                    "nl" | "nearline" => "nearline".to_string(),
                    "cl" | "coldline" => "coldline".to_string(),
                    "a" | "archive" => "archive".to_string(),
                    "dra" | "durable_reduced_availability" => {
                        "durable_reduced_availability".to_string()
                    }
                    "regional" => "regional".to_string(),
                    "multi_regional" => "multi_regional".to_string(),
                    other => other.to_string(),
                }
            };
            let mut idx = 1;
            let mut targets: Vec<&str> = Vec::new();
            while idx < args.len() {
                if args[idx] == "--" {
                    for rest in &args[idx + 1..] {
                        targets.push(rest.as_str());
                    }
                    break;
                }
                let a = args[idx].as_str();
                // Support both separated (`-p val`) and attached (`-pval`) short options
                // matching Python `getopt` in `gsutil mb`.
                let attached_short: Option<(&str, &str)> = if a.len() > 2
                    && a.starts_with('-')
                    && !a.starts_with("--")
                    && matches!(&a[..2], "-p" | "-l" | "-c" | "-s" | "-k" | "-b")
                {
                    Some((&a[..2], &a[2..]))
                } else {
                    None
                };
                if let Some((opt, val)) = attached_short {
                    match opt {
                        "-p" => proj_override = Some(val),
                        "-l" => loc_override = Some(val),
                        "-c" | "-s" => class_override = Some(normalize_mb_storage_class(val)),
                        "-b" => {
                            ubla_override = match val {
                                "on" => Some(true),
                                "off" => Some(false),
                                _ => {
                                    return Err(gcloud_core::GcloudError::Message(format!(
                                        "CommandException: Invalid value '{val}' for -b (expected 'on' or 'off')."
                                    )));
                                }
                            };
                        }
                        "-k" => kms_key_override = Some(val),
                        _ => {}
                    }
                    idx += 1;
                    continue;
                }
                match a {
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
                            "-c" | "-s" => class_override = Some(normalize_mb_storage_class(val)),
                            "-b" => {
                                ubla_override = match val {
                                    "on" => Some(true),
                                    "off" => Some(false),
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
                    _ => {
                        targets.push(a);
                        idx += 1;
                    }
                }
            }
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
            let validated_rpo: Option<String> = if let Some(rpo) = rpo_override {
                if matches!(rpo, "ASYNC_TURBO" | "DEFAULT") {
                    Some(rpo.to_string())
                } else {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid value '{rpo}' for --rpo (expected 'ASYNC_TURBO' or 'DEFAULT')."
                    )));
                }
            } else {
                None
            };
            if let Some(kms) = kms_key_override {
                let kms_parts: Vec<&str> = kms.split('/').collect();
                let valid_kms = kms_parts.len() == 8
                    && kms_parts[0] == "projects"
                    && !kms_parts[1].is_empty()
                    && kms_parts[2] == "locations"
                    && !kms_parts[3].is_empty()
                    && kms_parts[4] == "keyRings"
                    && !kms_parts[5].is_empty()
                    && kms_parts[6] == "cryptoKeys"
                    && !kms_parts[7].is_empty();
                if !valid_kms {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid KMS key name '{kms}'. Expected 'projects/<project>/locations/<location>/keyRings/<keyring>/cryptoKeys/<key>'."
                    )));
                }
            }
            let validated_placement: Option<Vec<String>> = if let Some(pl) = placement_override {
                if pl.chars().any(char::is_whitespace) {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid --placement '{pl}': expected 2 comma-separated regions with no spaces."
                    )));
                }
                let locs: Vec<String> = pl.split(',').map(|s| s.to_string()).collect();
                if locs.len() != 2 || locs.iter().any(|s| s.is_empty()) {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Invalid --placement '{pl}': expected exactly 2 comma-separated regions."
                    )));
                }
                Some(locs)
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
                // Upstream `gslib/commands/mb.py:180-182`:
                // BUCKET_NAME_RE = r'^[a-zA-Z0-9][a-zA-Z0-9\._-]{1,253}[a-zA-Z0-9]$'
                // TOO_LONG_DNS_NAME_COMP = r'[-_a-z0-9]{64}'
                let b_bytes = b.as_bytes();
                let mut dns_run = 0usize;
                let mut has_too_long_dns = false;
                for &c in b_bytes {
                    if c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_' {
                        dns_run += 1;
                        if dns_run >= 64 {
                            has_too_long_dns = true;
                            break;
                        }
                    } else {
                        dns_run = 0;
                    }
                }
                let valid_bucket_name = (3..=255).contains(&b_bytes.len())
                    && b_bytes.first().is_some_and(|c| c.is_ascii_alphanumeric())
                    && b_bytes.last().is_some_and(|c| c.is_ascii_alphanumeric())
                    && b_bytes
                        .iter()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'.' | b'_' | b'-'))
                    && !has_too_long_dns;
                if !valid_bucket_name {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "InvalidUrlError: Invalid bucket name in URL \"{b}\"."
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
            let base = resolve_storage_base(ctx)?;
            for b in validated_buckets {
                let qs = build_query_string(&[("alt", "json"), ("project", proj.as_str())]);
                let url = format!("{}?{qs}", join_gcs_url(&base, "storage/v1/b"));
                let mut body = serde_json::Map::new();
                body.insert("name".into(), json!(b));
                if let Some(l) = loc_override {
                    body.insert("location".into(), json!(l.to_ascii_lowercase()));
                }
                if let Some(ref c) = class_override {
                    body.insert("storageClass".into(), json!(c));
                }
                if let Some(ref rpo) = validated_rpo {
                    body.insert("rpo".into(), json!(rpo));
                }
                if let Some(kms) = kms_key_override {
                    body.insert("encryption".into(), json!({"defaultKmsKeyName": kms}));
                }
                if autoclass_enabled {
                    body.insert("autoclass".into(), json!({"enabled": true}));
                }
                if let Some(ref locs) = validated_placement {
                    body.insert(
                        "customPlacementConfig".into(),
                        json!({"dataLocations": locs}),
                    );
                }
                if let Some(secs) = validated_retention_secs {
                    body.insert(
                        "retentionPolicy".into(),
                        json!({"retentionPeriod": secs.to_string()}),
                    );
                }
                let mut iam_cfg = serde_json::Map::new();
                // Upstream `gsutil mb`: `-b on` emits `uniformBucketLevelAccess: {enabled: true}`,
                // while `-b off` omits `uniformBucketLevelAccess` (and `iamConfiguration` if empty).
                if ubla_override == Some(true) {
                    iam_cfg.insert("uniformBucketLevelAccess".into(), json!({"enabled": true}));
                }
                if let Some(pap) = pap_override {
                    iam_cfg.insert("publicAccessPrevention".into(), json!(pap));
                }
                if !iam_cfg.is_empty() {
                    body.insert(
                        "iamConfiguration".into(),
                        serde_json::Value::Object(iam_cfg),
                    );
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
            let mut read_stdin = false;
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
                        ("rm", 'r' | 'R') => {
                            recursive = true;
                            all_versions = true;
                        }
                        ("rm", 'a') => all_versions = true,
                        ("rm", 'I') => read_stdin = true,
                        ("rm" | "rb", 'f') => force = true,
                        _ => {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '-{ch}' for \"gsutil {sub}\"."
                            )));
                        }
                    }
                }
            }
            let mut targets_owned: Vec<String> = collect_positionals_skipping_flags(args, &[])
                .into_iter()
                .map(|s| s.to_string())
                .collect();
            if read_stdin {
                if !targets_owned.is_empty() {
                    return Err(gcloud_core::GcloudError::Message(
                        "CommandException: No arguments allowed with the -I flag.".into(),
                    ));
                }
                use std::io::Read;
                let mut buf = String::new();
                let _ = std::io::stdin().read_to_string(&mut buf);
                for line in buf.lines() {
                    let t = line.trim();
                    if !t.is_empty() {
                        targets_owned.push(t.to_string());
                    }
                }
            }
            let targets: Vec<&str> = targets_owned.iter().map(|s| s.as_str()).collect();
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
            let base = resolve_storage_base(ctx)?;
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
                    let resp = http.gcs_api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        let err = format_api_error("gsutil.rb", &resp);
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    } else {
                        out.push_str(&format!("Removing gs://{b}/...\n"));
                    }
                    continue;
                }
                let is_wildcard = obj.is_some_and(has_gs_glob_meta);
                let has_multi_seg_wild = obj.is_some_and(|o| {
                    o.find(['*', '?', '['])
                        .is_some_and(|pos| o[pos..].contains('/'))
                });
                if recursive || all_versions || is_wildcard {
                    let (obj_no_gen, explicit_gen) = match obj {
                        Some(o) => {
                            let (n, g) = split_obj_gen(o);
                            (Some(n), g)
                        }
                        None => (None, None),
                    };
                    let prefix_clean =
                        obj_no_gen.map(|o| &o[..o.find(['*', '?', '[']).unwrap_or(o.len())]);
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
                        if !recursive
                            && !obj.is_some_and(|o| o.contains("**"))
                            && !has_multi_seg_wild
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
                            http.gcs_api_request(ctx, "GET", &list_url, Some(&tok), None, None)?;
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
                                if is_wildcard && let Some(pat) = obj_no_gen {
                                    let rec_pat = format!("{}/**", pat.trim_end_matches('/'));
                                    let m = if recursive {
                                        gs_glob_match(pat, name) || gs_glob_match(&rec_pat, name)
                                    } else {
                                        gs_glob_match(pat, name)
                                    };
                                    if !m {
                                        continue;
                                    }
                                } else if let Some(target) =
                                    obj_no_gen.filter(|o| !o.ends_with('/'))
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
                                let dresp = http.gcs_api_request(
                                    ctx,
                                    "DELETE",
                                    &durl,
                                    Some(&tok),
                                    None,
                                    None,
                                )?;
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
                                    if (all_versions || explicit_gen.is_some())
                                        && let Some(ref g) = item_gen
                                    {
                                        out.push_str(&format!("Removing gs://{b}/{name}#{g}...\n"));
                                    } else {
                                        out.push_str(&format!("Removing gs://{b}/{name}...\n"));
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
                    if obj.is_none() && recursive && !list_failed {
                        let burl = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let bresp =
                            http.gcs_api_request(ctx, "DELETE", &burl, Some(&tok), None, None)?;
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
                    let resp = http.gcs_api_request(ctx, "DELETE", &url, Some(&tok), None, None)?;
                    if !resp.is_success() {
                        let err = format_api_error("gsutil.rm", &resp);
                        if !force {
                            return Err(err);
                        }
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    } else {
                        match obj_gen {
                            Some(g) => out.push_str(&format!("Removing gs://{b}/{o}#{g}...\n")),
                            None => out.push_str(&format!("Removing gs://{b}/{o}...\n")),
                        }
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
            // Upstream `platform/gsutil/gslib/commands/stat.py`: `supported_sub_args=''`.
            // Only global `-q` (before `stat`) suppresses output; subcommand `-q` is invalid.
            let stat_quiet = quiet;
            for a in args.iter().skip(1).take_while(|a| a.as_str() != "--") {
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
                Direct(&'a str, &'a str, String, &'a str, String, Option<&'a str>),
                Wildcard(&'a str, &'a str, String, &'a str),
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
                if has_gs_glob_meta(o) {
                    parsed_targets.push(StatTarget::Wildcard(t, b, enc_b, o));
                } else {
                    let enc = encode_gs_object(o)?;
                    parsed_targets.push(StatTarget::Direct(t, b, enc_b, o, enc, obj_gen));
                }
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let mut out = String::new();
            let mut found_nonmatching_arg = false;
            for st in parsed_targets {
                match st {
                    StatTarget::Direct(raw_t, b, enc_b, o, enc, obj_gen) => {
                        let mut q = vec![("alt", "json")];
                        if let Some(g) = obj_gen {
                            q.push(("generation", g));
                        }
                        let qs = build_query_string(&q);
                        let url = format!(
                            "{}?{qs}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc}"))
                        );
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if resp.status == 404 {
                            if !stat_quiet {
                                eprintln!("No URLs matched: {raw_t}");
                            }
                            found_nonmatching_arg = true;
                            continue;
                        }
                        if resp.status == 403 {
                            if !stat_quiet {
                                eprintln!("You aren't authorized to read {raw_t} - skipping");
                                eprintln!("No URLs matched: {raw_t}");
                            }
                            found_nonmatching_arg = true;
                            continue;
                        }
                        if !resp.is_success() {
                            if !out.is_empty() {
                                let _ = std::io::stdout().write_all(out.as_bytes());
                            }
                            return Err(format_api_error("gsutil.stat", &resp));
                        }
                        let v = resp.json()?;
                        if !stat_quiet {
                            let display_uri = match obj_gen {
                                Some(g) => format!("gs://{b}/{o}#{g}"),
                                None => format!("gs://{b}/{o}"),
                            };
                            out.push_str(&format_gsutil_stat_object(&display_uri, &v, false));
                        }
                    }
                    StatTarget::Wildcard(raw_t, b, enc_b, pat) => {
                        let pre = &pat[..pat.find(['*', '?', '[']).unwrap_or(pat.len())];
                        let mut matched = 0usize;
                        let mut page_token: Option<String> = None;
                        let mut seen_tokens: std::collections::HashSet<String> =
                            std::collections::HashSet::new();
                        let mut not_found = false;
                        for _page in 0..10_000usize {
                            let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                            if !pre.is_empty() {
                                q.push(("prefix", pre));
                            }
                            if let Some(ref pt) = page_token {
                                q.push(("pageToken", pt.as_str()));
                            }
                            let qs = build_query_string(&q);
                            let url = format!(
                                "{}?{qs}",
                                join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o"))
                            );
                            let resp =
                                http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                            if resp.status == 404 {
                                not_found = true;
                                break;
                            }
                            if !resp.is_success() {
                                if !out.is_empty() {
                                    let _ = std::io::stdout().write_all(out.as_bytes());
                                }
                                return Err(format_api_error("gsutil.stat", &resp));
                            }
                            let val = resp.json()?;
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
                                                false,
                                            ));
                                        }
                                    }
                                }
                            }
                            match val.get("nextPageToken").and_then(|v| v.as_str()) {
                                Some(pt)
                                    if !pt.is_empty() && seen_tokens.insert(pt.to_string()) =>
                                {
                                    page_token = Some(pt.to_string());
                                }
                                _ => break,
                            }
                        }
                        if not_found || matched == 0 {
                            if !stat_quiet {
                                eprintln!("No URLs matched: {raw_t}");
                            }
                            found_nonmatching_arg = true;
                        }
                    }
                }
            }
            if found_nonmatching_arg {
                if !out.is_empty() {
                    let _ = std::io::stdout().write_all(out.as_bytes());
                }
                return Err(gcloud_core::GcloudError::Message(String::new()));
            }
            Ok(out.into_bytes())
        }
        "rsync" => {
            // Upstream `rsync.py`: `supported_sub_args='a:cCdenpPriRuUx:y:j:J'`
            let mut recursive = false;
            let mut delete_extra = false;
            let mut dry_run = false;
            let mut use_checksums = false;
            let mut exclude_re: Option<regex::Regex> = None;
            let mut pos: Vec<&str> = Vec::new();
            let mut ri = 1usize;
            let mut after_dd = false;
            while ri < args.len() {
                let a = args[ri].as_str();
                if !after_dd && a == "--" {
                    after_dd = true;
                    ri += 1;
                    continue;
                }
                if after_dd || !a.starts_with('-') || a == "-" {
                    pos.push(a);
                    ri += 1;
                    continue;
                }
                if a.starts_with("--") {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}'."
                    )));
                }
                let chars: Vec<char> = a[1..].chars().collect();
                for (k, &ch) in chars.iter().enumerate() {
                    if matches!(ch, 'a' | 'j' | 'x' | 'y') {
                        let val = if k + 1 < chars.len() {
                            chars[k + 1..].iter().collect::<String>()
                        } else {
                            if ri + 1 >= args.len() {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Option -{ch} requires an argument."
                                )));
                            }
                            ri += 1;
                            args[ri].clone()
                        };
                        if ch == 'x' {
                            exclude_re = Some(regex::Regex::new(&val).map_err(|e| {
                                gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Invalid exclude regex '{val}': {e}"
                                ))
                            })?);
                        }
                        break;
                    }
                    match ch {
                        'r' | 'R' => recursive = true,
                        'd' => delete_extra = true,
                        'n' => dry_run = true,
                        'c' => use_checksums = true,
                        'C' | 'e' | 'i' | 'J' | 'p' | 'P' | 'u' | 'U' => {}
                        other => {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '-{other}'."
                            )));
                        }
                    }
                }
                ri += 1;
            }
            if pos.len() != 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil rsync [-r] [-d] [-n] [-c] [-x <regex>] <src_url> <dst_url>"
                        .into(),
                ));
            }
            let (src_root, dst_root) = (pos[0], pos[1]);
            if !src_root.starts_with("gs://") {
                let sp = std::path::Path::new(src_root);
                if !sp.is_dir() {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: arg ({src_root}) does not name a directory, bucket, or bucket subdir."
                    )));
                }
            }
            let mut src_files: std::collections::BTreeMap<String, (String, u64, Option<String>)> =
                std::collections::BTreeMap::new();
            let mut dst_files: std::collections::BTreeMap<String, (String, u64, Option<String>)> =
                std::collections::BTreeMap::new();
            let collect_side = |root: &str,
                                out: &mut std::collections::BTreeMap<
                String,
                (String, u64, Option<String>),
            >|
             -> gcloud_core::Result<()> {
                if root.starts_with("gs://") {
                    let (b, pfx_opt) = parse_gs_url("rsync", root)?;
                    let pfx = pfx_opt.map(|s| {
                        if s.ends_with('/') {
                            s.to_string()
                        } else {
                            format!("{s}/")
                        }
                    });
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let enc_b = encode_gs_seg(b, "rsync", "BUCKET")?;
                    let mut page_token: Option<String> = None;
                    for _ in 0..1000 {
                        let mut q = vec![("alt", "json".to_string())];
                        if let Some(ref p) = pfx {
                            q.push(("prefix", p.clone()));
                        }
                        if !recursive {
                            q.push(("delimiter", "/".to_string()));
                        }
                        if let Some(ref pt) = page_token {
                            q.push(("pageToken", pt.clone()));
                        }
                        let qrefs: Vec<(&str, &str)> =
                            q.iter().map(|(k, v)| (*k, v.as_str())).collect();
                        let url = format!(
                            "{}?{}",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o")),
                            build_query_string(&qrefs)
                        );
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.rsync", &resp));
                        }
                        let val = resp.json()?;
                        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                            for it in items {
                                if let Some(n) = it.get("name").and_then(|v| v.as_str()) {
                                    let rel = match &pfx {
                                        Some(p) => n.strip_prefix(p.as_str()).unwrap_or(n),
                                        None => n,
                                    };
                                    if rel.is_empty() || rel.ends_with('/') {
                                        continue;
                                    }
                                    let sz = it
                                        .get("size")
                                        .and_then(|s| s.as_str())
                                        .and_then(|s| s.parse::<u64>().ok())
                                        .unwrap_or(0);
                                    let crc = it
                                        .get("crc32c")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string());
                                    out.insert(rel.to_string(), (format!("gs://{b}/{n}"), sz, crc));
                                }
                            }
                        }
                        page_token = val
                            .get("nextPageToken")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        if page_token.is_none() {
                            break;
                        }
                    }
                } else {
                    let p = std::path::Path::new(root);
                    if p.exists() {
                        collect_local_dir_files(p, p, recursive, use_checksums, out)?;
                    }
                }
                if let Some(ref re) = exclude_re {
                    out.retain(|rel, _| !re.is_match(rel));
                }
                Ok(())
            };
            collect_side(src_root, &mut src_files)?;
            collect_side(dst_root, &mut dst_files)?;
            for (rel, (src_u, src_sz, src_crc)) in &src_files {
                let needs_copy = match dst_files.get(rel) {
                    None => true,
                    Some((_, dsz, dst_crc)) => {
                        if dsz != src_sz {
                            true
                        } else if use_checksums {
                            match (src_crc.as_deref(), dst_crc.as_deref()) {
                                (Some(sc), Some(dc)) => sc != dc,
                                _ => true,
                            }
                        } else {
                            false
                        }
                    }
                };
                if needs_copy {
                    let dst_u = if dst_root.starts_with("gs://") {
                        format!("{}/{}", dst_root.trim_end_matches('/'), rel)
                    } else {
                        std::path::Path::new(dst_root)
                            .join(rel)
                            .to_string_lossy()
                            .into_owned()
                    };
                    if dry_run {
                        eprintln!("Would copy {src_u} to {dst_u}");
                    } else {
                        let cp_args = vec!["cp".to_string(), src_u.clone(), dst_u];
                        let _ = execute_gsutil(ctx, &cp_args, global_headers, _global_opts, quiet)?;
                    }
                }
            }
            if delete_extra {
                for (rel, (dst_u, _, _)) in &dst_files {
                    if !src_files.contains_key(rel) {
                        if dry_run {
                            eprintln!("Would remove {dst_u}");
                        } else if dst_u.starts_with("gs://") {
                            let rm_args = vec!["rm".to_string(), dst_u.clone()];
                            let _ =
                                execute_gsutil(ctx, &rm_args, global_headers, _global_opts, quiet)?;
                        } else {
                            let _ = std::fs::remove_file(dst_u);
                        }
                    }
                }
            }
            Ok(Vec::new())
        }
        "setmeta" => {
            let mut meta_headers: Vec<(String, String)> = Vec::new();
            let mut targets: Vec<&str> = Vec::new();
            let mut si = 1usize;
            let mut after_dd = false;
            while si < args.len() {
                let a = args[si].as_str();
                if !after_dd && a == "--" {
                    after_dd = true;
                    si += 1;
                    continue;
                }
                if !after_dd && a == "-h" {
                    if si + 1 >= args.len() {
                        return Err(gcloud_core::GcloudError::Message(
                            "CommandException: Option -h requires an argument.".into(),
                        ));
                    }
                    let raw = &args[si + 1];
                    let (k, v) = raw.split_once(':').unwrap_or((raw.as_str(), ""));
                    meta_headers.push((k.trim().to_string(), v.trim().to_string()));
                    si += 2;
                    continue;
                }
                if !after_dd && let Some(attached) = a.strip_prefix("-h") {
                    let (k, v) = attached.split_once(':').unwrap_or((attached, ""));
                    meta_headers.push((k.trim().to_string(), v.trim().to_string()));
                    si += 1;
                    continue;
                }
                if !after_dd && a.starts_with('-') {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}'."
                    )));
                }
                targets.push(a);
                si += 1;
            }
            if targets.is_empty() {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil setmeta -h \"Key:Value\" <gs_url>...".into(),
                ));
            }
            let mut patch_body = serde_json::Map::new();
            let mut custom_meta = serde_json::Map::new();
            for (k, v) in meta_headers {
                let val_json = if v.is_empty() { Value::Null } else { json!(v) };
                let kl = k.to_ascii_lowercase();
                if kl.starts_with("x-goog-meta-") {
                    let orig_key = &k["x-goog-meta-".len()..];
                    custom_meta.insert(orig_key.to_string(), val_json);
                } else {
                    match kl.as_str() {
                        "content-type" => {
                            patch_body.insert("contentType".into(), val_json);
                        }
                        "cache-control" => {
                            patch_body.insert("cacheControl".into(), val_json);
                        }
                        "content-encoding" => {
                            patch_body.insert("contentEncoding".into(), val_json);
                        }
                        "content-disposition" => {
                            patch_body.insert("contentDisposition".into(), val_json);
                        }
                        "content-language" => {
                            patch_body.insert("contentLanguage".into(), val_json);
                        }
                        "custom-time" => {
                            patch_body.insert("customTime".into(), val_json);
                        }
                        _ => {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Invalid or disallowed header ({k})."
                            )));
                        }
                    }
                }
            }
            if !custom_meta.is_empty() {
                patch_body.insert("metadata".into(), Value::Object(custom_meta));
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let body_val = Value::Object(patch_body);
            for t in targets {
                let (b, obj_opt) = parse_gs_url("setmeta", t)?;
                let o = obj_opt.ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "CommandException: setmeta requires object URLs, got '{t}'."
                    ))
                })?;
                let (obj_name, gen_opt) = split_obj_gen(o);
                let enc_b = encode_gs_seg(b, "setmeta", "BUCKET")?;
                let enc_o = encode_gs_seg(obj_name, "setmeta", "OBJECT")?;
                let mut url = format!(
                    "{}?alt=json",
                    join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc_o}"))
                );
                if let Some(g) = gen_opt {
                    url.push_str("&generation=");
                    url.push_str(g);
                }
                if !quiet {
                    eprintln!("Setting metadata on {t}...");
                }
                let resp =
                    http.gcs_api_request(ctx, "PATCH", &url, Some(&tok), Some(&body_val), None)?;
                if !resp.is_success() {
                    return Err(format_api_error("gsutil.setmeta", &resp));
                }
            }
            Ok(Vec::new())
        }
        "versioning" => {
            let act = args.get(1).map(|s| s.as_str()).unwrap_or("");
            match act {
                "get" => {
                    let buckets = parse_gs_bucket_only_urls("versioning", &args[2..])?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let mut out = String::new();
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "versioning", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.versioning", &resp));
                        }
                        let v = resp.json()?;
                        let en = v
                            .pointer("/versioning/enabled")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false);
                        out.push_str(&format!(
                            "gs://{b}: {}\n",
                            if en { "Enabled" } else { "Suspended" }
                        ));
                    }
                    Ok(out.into_bytes())
                }
                "set" => {
                    let state = args
                        .get(2)
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    let enabled = match state.as_str() {
                        "on" => true,
                        "off" => false,
                        _ => {
                            return Err(gcloud_core::GcloudError::Message(
                                "Usage: gsutil versioning set <on|off> <gs://bucket>...".into(),
                            ));
                        }
                    };
                    let buckets = parse_gs_bucket_only_urls("versioning", &args[3..])?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let body = json!({ "versioning": { "enabled": enabled } });
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "versioning", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        if !quiet {
                            eprintln!(
                                "{} versioning for gs://{b}/...",
                                if enabled { "Enabling" } else { "Suspending" }
                            );
                        }
                        let resp = http.gcs_api_request(
                            ctx,
                            "PATCH",
                            &url,
                            Some(&tok),
                            Some(&body),
                            None,
                        )?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.versioning", &resp));
                        }
                    }
                    Ok(Vec::new())
                }
                _ => Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil versioning <get|set on|off> <gs://bucket>...".into(),
                )),
            }
        }
        "lifecycle" | "cors" => {
            let field = sub;
            let disp_field = if field == "cors" { "CORS" } else { field };
            let act = args.get(1).map(|s| s.as_str()).unwrap_or("");
            match act {
                "get" => {
                    let buckets = parse_gs_bucket_only_urls(sub, &args[2..])?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let mut out = String::new();
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, sub, "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error(&format!("gsutil.{sub}"), &resp));
                        }
                        let v = resp.json()?;
                        let cfg_present = v.get(field).filter(|cfg| {
                            !cfg.is_null()
                                && !cfg.as_array().is_some_and(|a| a.is_empty())
                                && !cfg.as_object().is_some_and(|m| m.is_empty())
                        });
                        if let Some(cfg) = cfg_present {
                            out.push_str(&format!(
                                "{}\n",
                                serde_json::to_string_pretty(cfg).unwrap_or_default()
                            ));
                        } else {
                            out.push_str(&format!(
                                "gs://{b}/ has no {disp_field} configuration.\n"
                            ));
                        }
                    }
                    Ok(out.into_bytes())
                }
                "set" => {
                    let cfg_file = args.get(2).ok_or_else(|| {
                        gcloud_core::GcloudError::Message(format!(
                            "Usage: gsutil {sub} set <config.json> <gs://bucket>..."
                        ))
                    })?;
                    let buckets = parse_gs_bucket_only_urls(sub, &args[3..])?;
                    let raw_cfg = std::fs::read_to_string(cfg_file)?;
                    let parsed: Value = serde_json::from_str(&raw_cfg).map_err(|e| {
                        gcloud_core::GcloudError::Message(format!(
                            "Invalid JSON in [{cfg_file}]: {e}"
                        ))
                    })?;
                    let body = if field == "lifecycle" {
                        let is_empty_lifecycle = parsed.as_object().is_some_and(|m| m.is_empty())
                            || parsed
                                .get("rule")
                                .and_then(|v| v.as_array())
                                .is_some_and(|a| a.is_empty())
                            || parsed
                                .pointer("/lifecycle/rule")
                                .and_then(|v| v.as_array())
                                .is_some_and(|a| a.is_empty())
                            || parsed.get("lifecycle").is_some_and(|v| {
                                v.is_null() || v.as_object().is_some_and(|m| m.is_empty())
                            });
                        if is_empty_lifecycle {
                            json!({ "lifecycle": Value::Null })
                        } else if parsed.get("lifecycle").is_some() {
                            parsed
                        } else {
                            json!({ "lifecycle": parsed })
                        }
                    } else {
                        let mut m = serde_json::Map::new();
                        m.insert(field.to_string(), parsed);
                        Value::Object(m)
                    };
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, sub, "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        if !quiet {
                            if field == "cors" {
                                eprintln!("Setting CORS on gs://{b}/...");
                            } else {
                                eprintln!("Setting lifecycle configuration on gs://{b}/...");
                            }
                        }
                        let resp = http.gcs_api_request(
                            ctx,
                            "PATCH",
                            &url,
                            Some(&tok),
                            Some(&body),
                            None,
                        )?;
                        if !resp.is_success() {
                            return Err(format_api_error(&format!("gsutil.{sub}"), &resp));
                        }
                    }
                    Ok(Vec::new())
                }
                _ => Err(gcloud_core::GcloudError::Message(format!(
                    "Usage: gsutil {sub} <get|set <file>> <gs://bucket>..."
                ))),
            }
        }
        "label" => {
            let act = args.get(1).map(|s| s.as_str()).unwrap_or("");
            match act {
                "get" => {
                    let buckets = parse_gs_bucket_only_urls("label", &args[2..])?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let mut out = String::new();
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "label", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.label", &resp));
                        }
                        let v = resp.json()?;
                        match v.get("labels").and_then(|l| l.as_object()) {
                            Some(m) if !m.is_empty() => {
                                out.push_str(&format!(
                                    "{}\n",
                                    serde_json::to_string_pretty(&Value::Object(m.clone()))
                                        .unwrap_or_default()
                                ));
                            }
                            _ => {
                                out.push_str(&format!("gs://{b}/ has no label configuration.\n"));
                            }
                        }
                    }
                    Ok(out.into_bytes())
                }
                "set" => {
                    let cfg_file = args.get(2).ok_or_else(|| {
                        gcloud_core::GcloudError::Message(
                            "Usage: gsutil label set <labels.json> <gs://bucket>...".into(),
                        )
                    })?;
                    let buckets = parse_gs_bucket_only_urls("label", &args[3..])?;
                    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(cfg_file)?)
                        .map_err(|e| {
                        gcloud_core::GcloudError::Message(format!("Invalid JSON: {e}"))
                    })?;
                    let new_map = parsed.as_object().cloned().ok_or_else(|| {
                        gcloud_core::GcloudError::Message(
                            "CommandException: Label JSON file must contain a JSON object.".into(),
                        )
                    })?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "label", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        let mut merged = new_map.clone();
                        let gresp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !gresp.is_success() {
                            return Err(format_api_error("gsutil.label", &gresp));
                        }
                        if let Ok(cur_val) = gresp.json()
                            && let Some(cur_labels) =
                                cur_val.get("labels").and_then(|l| l.as_object())
                        {
                            for old_k in cur_labels.keys() {
                                merged.entry(old_k.clone()).or_insert(Value::Null);
                            }
                        }
                        if !quiet {
                            eprintln!("Setting label configuration on gs://{b}/...");
                        }
                        let body = json!({ "labels": Value::Object(merged) });
                        let resp = http.gcs_api_request(
                            ctx,
                            "PATCH",
                            &url,
                            Some(&tok),
                            Some(&body),
                            None,
                        )?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.label", &resp));
                        }
                    }
                    Ok(Vec::new())
                }
                "ch" => {
                    let mut patch = serde_json::Map::new();
                    let mut bucket_raws: Vec<String> = Vec::new();
                    let mut li = 2usize;
                    let mut after_dd = false;
                    while li < args.len() {
                        let a = args[li].as_str();
                        if !after_dd && a == "--" {
                            after_dd = true;
                            li += 1;
                        } else if !after_dd && a == "-l" {
                            if li + 1 >= args.len() {
                                return Err(gcloud_core::GcloudError::Message(
                                    "CommandException: Option -l requires an argument.".into(),
                                ));
                            }
                            let spec = &args[li + 1];
                            let Some((k, v)) = spec.split_once(':') else {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Found incorrectly formatted option for \"gsutil label ch\": \"{spec}\". To add a label, please use the form <key>:<value>."
                                )));
                            };
                            patch.insert(k.to_string(), json!(v));
                            li += 2;
                        } else if !after_dd && let Some(spec) = a.strip_prefix("-l") {
                            let Some((k, v)) = spec.split_once(':') else {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Found incorrectly formatted option for \"gsutil label ch\": \"{spec}\". To add a label, please use the form <key>:<value>."
                                )));
                            };
                            patch.insert(k.to_string(), json!(v));
                            li += 1;
                        } else if !after_dd && a == "-d" {
                            if li + 1 >= args.len() {
                                return Err(gcloud_core::GcloudError::Message(
                                    "CommandException: Option -d requires an argument.".into(),
                                ));
                            }
                            patch.insert(args[li + 1].clone(), Value::Null);
                            li += 2;
                        } else if !after_dd && let Some(k) = a.strip_prefix("-d") {
                            patch.insert(k.to_string(), Value::Null);
                            li += 1;
                        } else if !after_dd && a.starts_with('-') {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '{a}'."
                            )));
                        } else {
                            bucket_raws.push(a.to_string());
                            li += 1;
                        }
                    }
                    if patch.is_empty() {
                        return Err(gcloud_core::GcloudError::Message(
                            "CommandException: Please specify at least one label change with the -l or -d flags.".into(),
                        ));
                    }
                    let buckets = parse_gs_bucket_only_urls("label", &bucket_raws)?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let body = json!({ "labels": Value::Object(patch) });
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "label", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}"))
                        );
                        if !quiet {
                            eprintln!("Setting label configuration on gs://{b}/...");
                        }
                        let resp = http.gcs_api_request(
                            ctx,
                            "PATCH",
                            &url,
                            Some(&tok),
                            Some(&body),
                            None,
                        )?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.label", &resp));
                        }
                    }
                    Ok(Vec::new())
                }
                _ => Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil label <get|set <file>|ch -l k:v -d k> <gs://bucket>...".into(),
                )),
            }
        }
        "iam" => {
            let act = args.get(1).map(|s| s.as_str()).unwrap_or("");
            match act {
                "get" => {
                    let buckets = parse_gs_bucket_only_urls("iam", &args[2..])?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    let mut out = String::new();
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "iam", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json&optionsRequestedPolicyVersion=3",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/iam"))
                        );
                        let resp =
                            http.gcs_api_request(ctx, "GET", &url, Some(&tok), None, None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.iam", &resp));
                        }
                        let v = resp.json()?;
                        out.push_str(&format!(
                            "{}\n",
                            serde_json::to_string_pretty(&v).unwrap_or_default()
                        ));
                    }
                    Ok(out.into_bytes())
                }
                "set" => {
                    let pol_file = args.get(2).ok_or_else(|| {
                        gcloud_core::GcloudError::Message(
                            "Usage: gsutil iam set <policy.json> <gs://bucket>...".into(),
                        )
                    })?;
                    let buckets = parse_gs_bucket_only_urls("iam", &args[3..])?;
                    let body: Value = serde_json::from_str(&std::fs::read_to_string(pol_file)?)
                        .map_err(|e| {
                            gcloud_core::GcloudError::Message(format!("Invalid policy JSON: {e}"))
                        })?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "iam", "BUCKET")?;
                        let url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/iam"))
                        );
                        let resp =
                            http.gcs_api_request(ctx, "PUT", &url, Some(&tok), Some(&body), None)?;
                        if !resp.is_success() {
                            return Err(format_api_error("gsutil.iam", &resp));
                        }
                    }
                    Ok(Vec::new())
                }
                "ch" => {
                    let mut grants: Vec<(String, String)> = Vec::new();
                    let mut removes: Vec<(String, Option<String>)> = Vec::new();
                    let mut bucket_raws: Vec<String> = Vec::new();
                    let mut ii = 2usize;
                    let canonicalize_member = |raw_member: &str,
                                               is_grant: bool,
                                               full_spec: &str|
                     -> gcloud_core::Result<String> {
                        if raw_member.eq_ignore_ascii_case("allUsers") {
                            return Ok("allUsers".to_string());
                        }
                        if raw_member.eq_ignore_ascii_case("allAuthenticatedUsers") {
                            return Ok("allAuthenticatedUsers".to_string());
                        }
                        // Upstream `gslib/utils/iam_helper.py:30-33, 241-290`: support 2-token
                        // `deleted:user:<id>`, `deleted:serviceAccount:<id>`, `deleted:group:<id>`
                        // as well as `principal`, `principalSet`, `principalHierarchy`.
                        let (deleted_pfx, rest_member) = if raw_member.len() >= 8
                            && raw_member[..8].eq_ignore_ascii_case("deleted:")
                        {
                            (true, &raw_member[8..])
                        } else {
                            (false, raw_member)
                        };
                        let Some((mtype_raw, mid)) = rest_member.split_once(':') else {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect member type for binding {full_spec}"
                            )));
                        };
                        if mid.is_empty() || mid.contains(':') {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect binding specification \"{full_spec}\"."
                            )));
                        }
                        let canonical_type = if deleted_pfx {
                            match mtype_raw.to_ascii_lowercase().as_str() {
                                "user" => "deleted:user",
                                "group" => "deleted:group",
                                "serviceaccount" => "deleted:serviceAccount",
                                _ => {
                                    return Err(gcloud_core::GcloudError::Message(format!(
                                        "CommandException: Incorrect member type for binding {full_spec}"
                                    )));
                                }
                            }
                        } else {
                            match mtype_raw.to_ascii_lowercase().as_str() {
                                "user" => "user",
                                "group" => "group",
                                "serviceaccount" => "serviceAccount",
                                "domain" => "domain",
                                "principal" => "principal",
                                "principalset" => "principalSet",
                                "principalhierarchy" => "principalHierarchy",
                                "projectowner" => "projectOwner",
                                "projecteditor" => "projectEditor",
                                "projectviewer" => "projectViewer",
                                _ => {
                                    return Err(gcloud_core::GcloudError::Message(format!(
                                        "CommandException: Incorrect member type for binding {full_spec}"
                                    )));
                                }
                            }
                        };
                        if is_grant
                            && matches!(
                                canonical_type,
                                "projectOwner" | "projectEditor" | "projectViewer"
                            )
                        {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Assigning roles to {canonical_type} for project convenience groups is not supported by gsutil."
                            )));
                        }
                        Ok(format!("{canonical_type}:{mid}"))
                    };
                    let resolve_gsutil_role = |r: &str| -> String {
                        if r.contains("roles/") {
                            r.to_string()
                        } else {
                            format!("roles/storage.{r}")
                        }
                    };
                    let is_bare_member = |spec: &str| -> bool {
                        if spec.eq_ignore_ascii_case("allUsers")
                            || spec.eq_ignore_ascii_case("allAuthenticatedUsers")
                        {
                            return true;
                        }
                        let (is_del, rest_spec) =
                            if spec.len() >= 8 && spec[..8].eq_ignore_ascii_case("deleted:") {
                                (true, &spec[8..])
                            } else {
                                (false, spec)
                            };
                        if let Some((pfx, rest)) = rest_spec.split_once(':') {
                            let valid_type = if is_del {
                                matches!(
                                    pfx.to_ascii_lowercase().as_str(),
                                    "user" | "group" | "serviceaccount"
                                )
                            } else {
                                matches!(
                                    pfx.to_ascii_lowercase().as_str(),
                                    "user"
                                        | "group"
                                        | "serviceaccount"
                                        | "domain"
                                        | "principal"
                                        | "principalset"
                                        | "principalhierarchy"
                                        | "projectowner"
                                        | "projecteditor"
                                        | "projectviewer"
                                )
                            };
                            valid_type && !rest.is_empty() && !rest.contains(':')
                        } else {
                            false
                        }
                    };
                    let mut after_dd = false;
                    while ii < args.len() {
                        let a = args[ii].as_str();
                        if !after_dd && a == "--" {
                            after_dd = true;
                            ii += 1;
                            continue;
                        }
                        if !after_dd && (a == "-d" || a.starts_with("-d")) {
                            let spec: &str = if a == "-d" {
                                if ii + 1 >= args.len() {
                                    return Err(gcloud_core::GcloudError::Message(
                                        "CommandException: Option -d requires an argument.".into(),
                                    ));
                                }
                                ii += 1;
                                args[ii].as_str()
                            } else {
                                &a[2..]
                            };
                            if is_bare_member(spec) {
                                let m = canonicalize_member(spec, false, spec)?;
                                removes.push((m, None));
                            } else if let Some((m_raw, r_raw)) = spec.rsplit_once(':')
                                && !m_raw.is_empty()
                                && !r_raw.is_empty()
                            {
                                let m = canonicalize_member(m_raw, false, spec)?;
                                for role_part in r_raw.split(',').filter(|s| !s.is_empty()) {
                                    removes.push((m.clone(), Some(resolve_gsutil_role(role_part))));
                                }
                            } else {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect binding specification \"{spec}\"."
                                )));
                            }
                            ii += 1;
                        } else if !after_dd && matches!(a, "-f" | "-r" | "-R") {
                            ii += 1;
                        } else if !after_dd && a.starts_with('-') {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect option(s) specified: '{a}'."
                            )));
                        } else if a.starts_with("gs://") {
                            bucket_raws.push(a.to_string());
                            ii += 1;
                        } else if let Some((m_raw, r_raw)) = a.rsplit_once(':')
                            && !m_raw.is_empty()
                            && !r_raw.is_empty()
                            && !is_bare_member(a)
                        {
                            let m = canonicalize_member(m_raw, true, a)?;
                            let roles_list: Vec<&str> =
                                r_raw.split(',').filter(|s| !s.is_empty()).collect();
                            if roles_list.is_empty() {
                                return Err(gcloud_core::GcloudError::Message(format!(
                                    "CommandException: Incorrect binding specification \"{a}\"."
                                )));
                            }
                            for role_part in roles_list {
                                grants.push((m.clone(), resolve_gsutil_role(role_part)));
                            }
                            ii += 1;
                        } else {
                            return Err(gcloud_core::GcloudError::Message(format!(
                                "CommandException: Incorrect binding specification \"{a}\"."
                            )));
                        }
                    }
                    let buckets = parse_gs_bucket_only_urls("iam", &bucket_raws)?;
                    let http = HttpClient::from_context(ctx)?;
                    let tok = AuthManager::get_access_token(ctx, &http)?;
                    let base = resolve_storage_base(ctx)?;
                    for b in buckets {
                        let enc_b = encode_gs_seg(b, "iam", "BUCKET")?;
                        let get_url = format!(
                            "{}?alt=json&optionsRequestedPolicyVersion=3",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/iam"))
                        );
                        let put_url = format!(
                            "{}?alt=json",
                            join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/iam"))
                        );
                        let gresp =
                            http.gcs_api_request(ctx, "GET", &get_url, Some(&tok), None, None)?;
                        if !gresp.is_success() {
                            return Err(format_api_error("gsutil.iam", &gresp));
                        }
                        let mut pol = gresp.json()?;
                        // Upstream `commands/iam.py:42, 89-96`: refuse `iam ch` on resources with
                        // conditional IAM bindings (`IamChOnResourceWithConditionsException`).
                        let has_conditions = pol
                            .get("bindings")
                            .and_then(|v| v.as_array())
                            .is_some_and(|arr| {
                                arr.iter().any(|b_entry| {
                                    b_entry.get("condition").is_some_and(|c| !c.is_null())
                                })
                            });
                        if has_conditions {
                            return Err(gcloud_core::GcloudError::Message(
                                "CommandException: This resource contains IAM conditions. `gsutil iam ch` is not supported on resources with IAM conditions. Please use `gcloud storage buckets add-iam-policy-binding` or `gsutil iam set`.".into(),
                            ));
                        }
                        let bindings = pol
                            .as_object_mut()
                            .unwrap()
                            .entry("bindings".to_string())
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .unwrap();
                        for (m, role) in &grants {
                            if let Some(b_entry) = bindings.iter_mut().find(|x| {
                                x.get("role").and_then(|v| v.as_str()) == Some(role.as_str())
                            }) {
                                if let Some(marr) =
                                    b_entry.get_mut("members").and_then(|x| x.as_array_mut())
                                    && !marr.iter().any(|x| x.as_str() == Some(m.as_str()))
                                {
                                    marr.push(json!(m));
                                }
                            } else {
                                bindings.push(json!({ "role": role, "members": [m] }));
                            }
                        }
                        for (m, target_role) in &removes {
                            for b_entry in bindings.iter_mut() {
                                let role_matches = match target_role.as_deref() {
                                    Some(tr) => {
                                        b_entry.get("role").and_then(|v| v.as_str()) == Some(tr)
                                    }
                                    None => true,
                                };
                                if role_matches
                                    && let Some(marr) =
                                        b_entry.get_mut("members").and_then(|x| x.as_array_mut())
                                {
                                    marr.retain(|x| x.as_str() != Some(m.as_str()));
                                }
                            }
                            bindings.retain(|x| {
                                x.get("members")
                                    .and_then(|v| v.as_array())
                                    .is_none_or(|a| !a.is_empty())
                            });
                        }
                        let presp = http.gcs_api_request(
                            ctx,
                            "PUT",
                            &put_url,
                            Some(&tok),
                            Some(&pol),
                            None,
                        )?;
                        if !presp.is_success() {
                            return Err(format_api_error("gsutil.iam", &presp));
                        }
                    }
                    Ok(Vec::new())
                }
                _ => Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil iam <get|set <file>|ch ...> <gs://bucket>...".into(),
                )),
            }
        }
        "compose" => {
            let mut pos: Vec<&str> = Vec::new();
            let mut after_dd = false;
            for a in args.iter().skip(1) {
                if !after_dd && a == "--" {
                    after_dd = true;
                    continue;
                }
                if !after_dd && a.starts_with('-') {
                    return Err(gcloud_core::GcloudError::Message(format!(
                        "CommandException: Incorrect option(s) specified: '{a}'."
                    )));
                }
                pos.push(a.as_str());
            }
            if pos.len() < 2 {
                return Err(gcloud_core::GcloudError::Message(
                    "Usage: gsutil compose <src1> [<src2>...] <dst>".into(),
                ));
            }
            let dst_raw = pos[pos.len() - 1];
            let (dst_b, dst_o_opt) = parse_gs_url("compose", dst_raw)?;
            let dst_o = dst_o_opt.ok_or_else(|| {
                gcloud_core::GcloudError::Message("Destination must be an object URL.".into())
            })?;
            if split_obj_gen(dst_o).1.is_some() {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: A version-specific URL ({dst_raw}) cannot be the destination for gsutil compose - abort."
                )));
            }
            if pos.len() - 1 > 32 {
                return Err(gcloud_core::GcloudError::Message(format!(
                    "CommandException: \"compose\" called with too many component objects ({} > 32).",
                    pos.len() - 1
                )));
            }
            let mut src_objs = Vec::new();
            for s in &pos[..pos.len() - 1] {
                let (sb, so_opt) = parse_gs_url("compose", s)?;
                if sb != dst_b {
                    return Err(gcloud_core::GcloudError::Message(
                        "CommandException: All compose objects must reside in the same bucket."
                            .into(),
                    ));
                }
                let so = so_opt.ok_or_else(|| {
                    gcloud_core::GcloudError::Message(format!(
                        "Source '{s}' must be an object URL."
                    ))
                })?;
                let (so_name, gen_opt) = split_obj_gen(so);
                if let Some(g) = gen_opt.and_then(|gs| gs.parse::<i64>().ok()) {
                    src_objs.push(json!({ "name": so_name, "generation": g }));
                } else {
                    src_objs.push(json!({ "name": so_name }));
                }
            }
            let http = HttpClient::from_context(ctx)?;
            let tok = AuthManager::get_access_token(ctx, &http)?;
            let base = resolve_storage_base(ctx)?;
            let enc_b = encode_gs_seg(dst_b, "compose", "BUCKET")?;
            let enc_o = encode_gs_seg(dst_o, "compose", "OBJECT")?;
            let mut dest_meta = serde_json::Map::new();
            let mut hdr_ct: Option<String> = None;
            let mut hdr_ce: Option<String> = None;
            for (k, v) in global_headers {
                if k.eq_ignore_ascii_case("content-type") {
                    hdr_ct = Some(v.clone());
                } else if k.eq_ignore_ascii_case("content-encoding") {
                    hdr_ce = Some(v.clone());
                }
            }
            if let Some(ref ct) = hdr_ct {
                dest_meta.insert("contentType".into(), json!(ct));
            }
            if let Some(ref ce) = hdr_ce {
                dest_meta.insert("contentEncoding".into(), json!(ce));
            }
            if hdr_ct.is_none()
                && let Some(first_src) = src_objs.first()
                && let Some(first_name) = first_src.get("name").and_then(|v| v.as_str())
            {
                let enc_first = encode_gs_seg(first_name, "compose", "OBJECT")?;
                let mut q = vec![("alt", "json"), ("projection", "noAcl")];
                let gen_s = first_src
                    .get("generation")
                    .and_then(|v| v.as_i64())
                    .map(|g| g.to_string());
                if let Some(ref gs) = gen_s {
                    q.push(("generation", gs.as_str()));
                }
                let src_url = format!(
                    "{}?{}",
                    join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc_first}")),
                    build_query_string(&q)
                );
                if let Ok(sresp) =
                    http.gcs_api_request(ctx, "GET", &src_url, Some(&tok), None, None)
                    && sresp.is_success()
                    && let Ok(sv) = sresp.json()
                {
                    if let Some(ct) = sv.get("contentType").and_then(|v| v.as_str())
                        && !ct.is_empty()
                    {
                        dest_meta.insert("contentType".into(), json!(ct));
                    }
                    if hdr_ce.is_none()
                        && let Some(ce) = sv.get("contentEncoding").and_then(|v| v.as_str())
                        && !ce.is_empty()
                    {
                        dest_meta.insert("contentEncoding".into(), json!(ce));
                    }
                }
            }
            if !quiet {
                eprintln!(
                    "Composing gs://{dst_b}/{dst_o} from {} component object(s).",
                    src_objs.len()
                );
            }
            let url = format!(
                "{}?alt=json",
                join_gcs_url(&base, &format!("storage/v1/b/{enc_b}/o/{enc_o}/compose"))
            );
            let mut body_map = serde_json::Map::new();
            body_map.insert("sourceObjects".into(), Value::Array(src_objs));
            if !dest_meta.is_empty() {
                body_map.insert("destination".into(), Value::Object(dest_meta));
            }
            let body = Value::Object(body_map);
            let resp = http.gcs_api_request(ctx, "POST", &url, Some(&tok), Some(&body), None)?;
            if !resp.is_success() {
                return Err(format_api_error("gsutil.compose", &resp));
            }
            Ok(Vec::new())
        }
        other => Err(gcloud_core::GcloudError::Message(format!(
            "Unsupported gsutil subcommand: {other}"
        ))),
    }
}

fn gsutil_help_text(sub: Option<&str>) -> String {
    match sub {
        Some("cp") => "NAME\n  cp - Copy files and objects\n\nSYNOPSIS\n  gsutil cp [-r] [-n] [-s <class>] [-a <acl>] src_url... dst_url\n".into(),
        Some("mv") => "NAME\n  mv - Move/rename objects and/or subdirectories\n\nSYNOPSIS\n  gsutil mv [-p] src_url... dst_url\n".into(),
        Some("rm") => "NAME\n  rm - Remove objects\n\nSYNOPSIS\n  gsutil rm [-r] [-a] [-f] url...\n".into(),
        Some("ls") => "NAME\n  ls - List providers, buckets, or objects\n\nSYNOPSIS\n  gsutil ls [-a] [-b] [-l] [-L] [-r] [-p proj_id] url...\n".into(),
        Some("rsync") => "NAME\n  rsync - Synchronize content of two buckets/directories\n\nSYNOPSIS\n  gsutil rsync [-r] [-d] [-n] src_url dst_url\n".into(),
        Some("setmeta") => "NAME\n  setmeta - Set metadata on already uploaded objects\n\nSYNOPSIS\n  gsutil setmeta -h \"header:value\"... url...\n".into(),
        Some("versioning") => "NAME\n  versioning - Enable or suspend versioning for one or more buckets\n\nSYNOPSIS\n  gsutil versioning <get|set on|off> gs://bucket...\n".into(),
        Some("lifecycle") => "NAME\n  lifecycle - Get or set lifecycle configuration for a bucket\n\nSYNOPSIS\n  gsutil lifecycle <get|set config.json> gs://bucket...\n".into(),
        Some("label") => "NAME\n  label - Get, set, or change the label configuration of a bucket\n\nSYNOPSIS\n  gsutil label <get|set file.json|ch -l k:v -d k> gs://bucket...\n".into(),
        Some("iam") => "NAME\n  iam - Get, set, or change bucket and/or object IAM permissions\n\nSYNOPSIS\n  gsutil iam <get|set policy.json|ch ...> gs://bucket...\n".into(),
        Some("compose") => "NAME\n  compose - Concatenate a sequence of objects into a new composite object\n\nSYNOPSIS\n  gsutil compose gs://bucket/obj1 [gs://bucket/obj2...] gs://bucket/composite\n".into(),
        Some("cors") => "NAME\n  cors - Get or set a CORS JSON document for one or more buckets\n\nSYNOPSIS\n  gsutil cors <get|set cors.json> gs://bucket...\n".into(),
        Some("cat") => "NAME\n  cat - Concatenate object content to stdout\n\nSYNOPSIS\n  gsutil cat [-h] [-r range] url...\n".into(),
        Some("mb") => "NAME\n  mb - Make buckets\n\nSYNOPSIS\n  gsutil mb [-b on|off] [-c class] [-l location] [-p proj_id] gs://bucket...\n".into(),
        Some("rb") => "NAME\n  rb - Remove buckets\n\nSYNOPSIS\n  gsutil rb [-f] gs://bucket...\n".into(),
        Some("stat") => "NAME\n  stat - Display object status\n\nSYNOPSIS\n  gsutil stat url...\n".into(),
        Some("du") => "NAME\n  du - Display object size usage\n\nSYNOPSIS\n  gsutil du [-0] [-a] [-c] [-e] [-h] [-s] url...\n".into(),
        Some("hash") => "NAME\n  hash - Calculate file hashes\n\nSYNOPSIS\n  gsutil hash [-c] [-h] [-m] filename...\n".into(),
        Some("version") => "NAME\n  version - Print version info about gsutil\n\nSYNOPSIS\n  gsutil version [-l]\n".into(),
        Some("help") => "NAME\n  help - Get help about commands and topics\n\nSYNOPSIS\n  gsutil help [command or topic]\n".into(),
        Some(other) => format!("No help available for \"{other}\"\n"),
        None => "Usage: gsutil [-D] [-DD] [-h header]... [-i service_account] [-m] [-o section:flag=value]... [-q] [-u user_project] [command [opts...] args...]\n\nAvailable commands:\n  ls, cat, cp, mv, rm, mb, rb, stat, du, hash, rsync, setmeta, versioning, lifecycle, label, iam, compose, cors, version, help\n".into(),
    }
}

fn parse_gs_bucket_only_urls<'a>(
    sub: &str,
    raw_urls: &'a [String],
) -> gcloud_core::Result<Vec<&'a str>> {
    if raw_urls.is_empty() {
        return Err(gcloud_core::GcloudError::Message(format!(
            "CommandException: The {sub} command requires at least 2 arguments."
        )));
    }
    let mut out = Vec::with_capacity(raw_urls.len());
    for raw in raw_urls {
        let (b, obj) = parse_gs_url(sub, raw)?;
        if obj.is_some_and(|o| !o.is_empty()) {
            return Err(gcloud_core::GcloudError::Message(format!(
                "CommandException: \"{sub}\" command must specify a bucket."
            )));
        }
        out.push(b);
    }
    Ok(out)
}

fn copy_local_dir_recursive(
    src: &std::path::Path,
    dst: &std::path::Path,
    no_clobber: bool,
    delete_src: bool,
) -> gcloud_core::Result<()> {
    std::fs::create_dir_all(dst)?;
    let mut skipped_any = false;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_local_dir_recursive(&sp, &dp, no_clobber, delete_src)?;
        } else {
            if no_clobber && dp.exists() {
                skipped_any = true;
                continue;
            }
            std::fs::copy(&sp, &dp)?;
            if delete_src {
                std::fs::remove_file(&sp)?;
            }
        }
    }
    if delete_src && !skipped_any {
        let _ = std::fs::remove_dir(src);
    }
    Ok(())
}

fn collect_local_dir_files(
    base: &std::path::Path,
    cur: &std::path::Path,
    recursive: bool,
    compute_crc: bool,
    out: &mut std::collections::BTreeMap<String, (String, u64, Option<String>)>,
) -> gcloud_core::Result<()> {
    for entry in std::fs::read_dir(cur)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            if recursive {
                collect_local_dir_files(base, &p, recursive, compute_crc, out)?;
            }
        } else if let Ok(rel) = p.strip_prefix(base) {
            let rel_s = rel.to_string_lossy().replace('\\', "/");
            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let crc = if compute_crc {
                std::fs::read(&p)
                    .ok()
                    .map(|bytes| crc32c_base64(crc32c(&bytes)))
            } else {
                None
            };
            out.insert(rel_s, (p.to_string_lossy().into_owned(), sz, crc));
        }
    }
    Ok(())
}

fn format_gsutil_human_bytes(bytes: u64) -> String {
    // Exact port of `platform/gsutil/gslib/utils/unit_util.py:MakeHumanReadable`:
    // rounds to 2 decimal places and formats with `%g %s` (no trailing `.00` / `.0`).
    const UNITS: &[(&str, u32)] = &[
        ("EiB", 60),
        ("PiB", 50),
        ("TiB", 40),
        ("GiB", 30),
        ("MiB", 20),
        ("KiB", 10),
    ];
    for &(unit, shift) in UNITS {
        let div = 1u64 << shift;
        if bytes >= div {
            let rounded = ((bytes as f64 / div as f64) * 100.0).round() / 100.0;
            let mut s = format!("{rounded:.2}");
            if s.contains('.') {
                while s.ends_with('0') {
                    s.pop();
                }
                if s.ends_with('.') {
                    s.pop();
                }
            }
            return format!("{s} {unit}");
        }
    }
    format!("{bytes} B")
}

fn format_gsutil_ls_timestamp(raw: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return dt
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
    }
    raw.to_string()
}

fn format_gsutil_rfc2822_gmt(raw: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return dt
            .with_timezone(&chrono::Utc)
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
    }
    raw.to_string()
}

fn format_gsutil_bucket_full(name: &str, b: &serde_json::Value) -> String {
    // Exact port of `platform/gsutil/gslib/commands/ls.py:_PrintBucketInfo` (ListingStyle.LONG_LONG).
    let py_bool_opt = |v: Option<&serde_json::Value>| -> &'static str {
        match v.and_then(|x| x.as_bool()) {
            Some(true) => "True",
            Some(false) => "False",
            None => "None",
        }
    };
    let present = |k: &str| -> &'static str {
        if b.get(k).is_some_and(|v| !v.is_null()) {
            "Present"
        } else {
            "None"
        }
    };
    let sc = b
        .get("storageClass")
        .and_then(|v| v.as_str())
        .unwrap_or("None");
    let loc = b.get("location").and_then(|v| v.as_str()).unwrap_or("None");
    let mut out = format!("gs://{name}/ :\n");
    out.push_str(&format!("\tStorage class:\t\t\t{sc}\n"));
    if let Some(lt) = b.get("locationType").and_then(|v| v.as_str()) {
        out.push_str(&format!("\tLocation type:\t\t\t{lt}\n"));
    }
    out.push_str(&format!("\tLocation constraint:\t\t{loc}\n"));
    if let Some(locs) = b
        .pointer("/customPlacementConfig/dataLocations")
        .and_then(|v| v.as_array())
    {
        let items: Vec<String> = locs
            .iter()
            .filter_map(|x| x.as_str().map(|s| format!("'{s}'")))
            .collect();
        out.push_str(&format!(
            "\tPlacement locations:\t\t[{}]\n",
            items.join(", ")
        ));
    }
    out.push_str(&format!(
        "\tVersioning enabled:\t\t{}\n",
        py_bool_opt(b.pointer("/versioning/enabled"))
    ));
    out.push_str(&format!(
        "\tLogging configuration:\t\t{}\n",
        present("logging")
    ));
    out.push_str(&format!(
        "\tWebsite configuration:\t\t{}\n",
        present("website")
    ));
    out.push_str(&format!("\tCORS configuration: \t\t{}\n", present("cors")));
    out.push_str(&format!(
        "\tLifecycle configuration:\t{}\n",
        present("lifecycle")
    ));
    out.push_str(&format!(
        "\tRequester Pays enabled:\t\t{}\n",
        py_bool_opt(b.pointer("/billing/requesterPays"))
    ));
    if b.get("retentionPolicy").is_some_and(|v| !v.is_null()) {
        out.push_str("\tRetention Policy:\t\tPresent\n");
    }
    if let Some(eh) = b.get("defaultEventBasedHold").and_then(|v| v.as_bool()) {
        out.push_str(&format!(
            "\tDefault Event-Based Hold:\t{}\n",
            if eh { "True" } else { "False" }
        ));
    }
    let labels_s = if let Some(lbls) = b.get("labels").filter(|v| !v.is_null()) {
        let pretty = serde_json::to_string_pretty(lbls).unwrap_or_else(|_| "None".into());
        if pretty.contains('\n') {
            format!("\n\t  {}", pretty.replace('\n', "\n\t  "))
        } else {
            pretty
        }
    } else {
        "None".to_string()
    };
    out.push_str(&format!("\tLabels:\t\t\t\t{labels_s}\n"));
    let kms = b
        .pointer("/encryption/defaultKmsKeyName")
        .and_then(|v| v.as_str())
        .unwrap_or("None");
    out.push_str(&format!("\tDefault KMS key:\t\t{kms}\n"));
    if let Some(t) = b.get("timeCreated").and_then(|v| v.as_str()) {
        out.push_str(&format!(
            "\tTime created:\t\t\t{}\n",
            format_gsutil_rfc2822_gmt(t)
        ));
    }
    if let Some(t) = b.get("updated").and_then(|v| v.as_str()) {
        out.push_str(&format!(
            "\tTime updated:\t\t\t{}\n",
            format_gsutil_rfc2822_gmt(t)
        ));
    }
    if let Some(mg) = b.get("metageneration").and_then(|v| {
        v.as_str()
            .map(|s| s.to_string())
            .or_else(|| v.as_i64().map(|n| n.to_string()))
    }) {
        out.push_str(&format!("\tMetageneration:\t\t\t{mg}\n"));
    }
    if let Some(bpo) = b
        .pointer("/iamConfiguration/bucketPolicyOnly/enabled")
        .or_else(|| b.pointer("/iamConfiguration/uniformBucketLevelAccess/enabled"))
        .and_then(|v| v.as_bool())
    {
        out.push_str(&format!(
            "\tBucket Policy Only enabled:\t{}\n",
            if bpo { "True" } else { "False" }
        ));
    }
    if b.pointer("/autoclass/enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        && let Some(tt) = b.pointer("/autoclass/toggleTime").and_then(|v| v.as_str())
    {
        let date_s = chrono::DateTime::parse_from_rfc3339(tt)
            .map(|dt| {
                dt.with_timezone(&chrono::Utc)
                    .format("%a, %d %b %Y")
                    .to_string()
            })
            .unwrap_or_else(|_| tt.to_string());
        out.push_str(&format!("\tAutoclass:\t\t\tEnabled on {date_s}\n"));
    }
    if let Some(pap) = b
        .pointer("/iamConfiguration/publicAccessPrevention")
        .and_then(|v| v.as_str())
    {
        out.push_str(&format!("\tPublic access prevention:\t{pap}\n"));
    }
    if let Some(rpo) = b.get("rpo").and_then(|v| v.as_str()) {
        out.push_str(&format!("\tRPO:\t\t\t\t{rpo}\n"));
    }
    if let Some(pzs) = b.get("satisfiesPZS").and_then(|v| v.as_bool())
        && pzs
    {
        out.push_str("\tSatisfies PZS:\t\t\tTrue\n");
    }
    let acl_s = b
        .get("acl")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()))
        .unwrap_or_else(|| "[]".into());
    let dacl_s = b
        .get("defaultObjectAcl")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()))
        .unwrap_or_else(|| "[]".into());
    out.push_str(&format!("\tACL:\t\t\t\t{acl_s}\n"));
    out.push_str(&format!("\tDefault ACL:\t\t\t{dacl_s}\n"));
    out
}

fn make_gsutil_meta_line(label: &str, value: &str, indent: usize) -> String {
    let prefix = format!("{}{label}:", " ".repeat(indent * 4));
    if prefix.len() < 28 {
        format!("{prefix:<28}{value}\n")
    } else {
        format!("{prefix}{value}\n")
    }
}

fn format_gsutil_stat_object(uri: &str, v: &serde_json::Value, incl_acl: bool) -> String {
    // Exact port of `platform/gsutil/gslib/utils/ls_helper.py:PrintFullInfoAboutObject`.
    let mut out = format!("{uri}:\n");
    let created = v.get("timeCreated").and_then(|x| x.as_str());
    if let Some(t) = created {
        out.push_str(&make_gsutil_meta_line(
            "Creation time",
            &format_gsutil_rfc2822_gmt(t),
            1,
        ));
    }
    if let Some(t) = v.get("updated").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line(
            "Update time",
            &format_gsutil_rfc2822_gmt(t),
            1,
        ));
    }
    if let Some(t) = v.get("timeStorageClassUpdated").and_then(|x| x.as_str())
        && Some(t) != created
    {
        out.push_str(&make_gsutil_meta_line(
            "Storage class update time",
            &format_gsutil_rfc2822_gmt(t),
            1,
        ));
    }
    if let Some(sc) = v.get("storageClass").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Storage class", sc, 1));
    }
    if v.get("temporaryHold").and_then(|x| x.as_bool()) == Some(true) {
        out.push_str(&make_gsutil_meta_line("Temporary Hold", "Enabled", 1));
    }
    if v.get("eventBasedHold").and_then(|x| x.as_bool()) == Some(true) {
        out.push_str(&make_gsutil_meta_line("Event-Based Hold", "Enabled", 1));
    }
    if let Some(t) = v.get("retentionExpirationTime").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line(
            "Retention Expiration",
            &format_gsutil_rfc2822_gmt(t),
            1,
        ));
    }
    if let Some(kms) = v.get("kmsKeyName").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("KMS key", kms, 1));
    }
    if let Some(cc) = v.get("cacheControl").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Cache-Control", cc, 1));
    }
    if let Some(cd) = v.get("contentDisposition").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Content-Disposition", cd, 1));
    }
    if let Some(ce) = v.get("contentEncoding").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Content-Encoding", ce, 1));
    }
    if let Some(cl) = v.get("contentLanguage").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Content-Language", cl, 1));
    }
    let sz = v
        .get("size")
        .and_then(|x| {
            x.as_str()
                .map(|s| s.to_string())
                .or_else(|| x.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_else(|| "0".to_string());
    out.push_str(&make_gsutil_meta_line("Content-Length", &sz, 1));
    if let Some(ct) = v.get("contentType").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Content-Type", ct, 1));
    }
    if let Some(cc) = v.get("componentCount").and_then(|x| {
        x.as_str()
            .map(|s| s.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    }) {
        out.push_str(&make_gsutil_meta_line("Component-Count", &cc, 1));
    }
    if let Some(ct) = v.get("customTime").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Custom-Time", ct, 1));
    }
    if let Some(t) = v.get("timeDeleted").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line(
            "Noncurrent time",
            &format_gsutil_rfc2822_gmt(t),
            1,
        ));
    }
    if let Some(meta) = v.get("metadata").and_then(|x| x.as_object())
        && !meta.is_empty()
    {
        out.push_str(&make_gsutil_meta_line("Metadata", "", 1));
        for (mk, mv) in meta {
            let mvs = mv
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| mv.to_string());
            out.push_str(&make_gsutil_meta_line(mk, &mvs, 2));
        }
    }
    if let Some(c) = v.get("crc32c").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Hash (crc32c)", c, 1));
    }
    if let Some(m) = v.get("md5Hash").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line("Hash (md5)", m, 1));
    }
    if let Some(e) = v.get("etag").and_then(|x| x.as_str()) {
        out.push_str(&make_gsutil_meta_line(
            "ETag",
            e.trim_matches(&['"', '\''][..]),
            1,
        ));
    }
    if let Some(g) = v.get("generation").and_then(|x| {
        x.as_str()
            .map(|s| s.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    }) {
        out.push_str(&make_gsutil_meta_line("Generation", &g, 1));
    }
    if let Some(mg) = v.get("metageneration").and_then(|x| {
        x.as_str()
            .map(|s| s.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    }) {
        out.push_str(&make_gsutil_meta_line("Metageneration", &mg, 1));
    }
    if incl_acl {
        let acl_s = v
            .get("acl")
            .filter(|x| !x.is_null())
            .map(|acl| serde_json::to_string(acl).unwrap_or_else(|_| "[]".into()))
            .unwrap_or_else(|| "[]".into());
        out.push_str(&make_gsutil_meta_line("ACL", &acl_s, 1));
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
