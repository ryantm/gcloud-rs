use base64::Engine;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Castagnoli CRC32C polynomial (bit-reversed): 0x82F63B78.
const POLY: u32 = 0x82F6_3B78;

const fn make_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ POLY;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        t[i] = crc;
        i += 1;
    }
    t
}

static CRC32C_TABLE: [u32; 256] = make_table();

pub fn crc32c(data: &[u8]) -> u32 {
    crc32c_append(0, data)
}

pub fn crc32c_append(prev: u32, data: &[u8]) -> u32 {
    let mut crc = !prev;
    for &b in data {
        crc = CRC32C_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

pub fn crc32c_base64(hash: u32) -> String {
    base64::engine::general_purpose::STANDARD.encode(hash.to_be_bytes())
}

fn parse_go_int64(raw: &str) -> std::result::Result<i64, ()> {
    // Match Go 1.13+ `strconv.ParseInt(s, 0, 64)`: no whitespace trimming, optional sign,
    // base prefix (`0x`/`0o`/`0b`/`0`), single `_` digit separators, and full `i64::MIN` range.
    let s = raw;
    if s.is_empty() {
        return Err(());
    }
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let (radix, raw_digits, allow_leading_us) =
        if let Some(h) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            (16, h, true)
        } else if let Some(o) = rest.strip_prefix("0o").or_else(|| rest.strip_prefix("0O")) {
            (8, o, true)
        } else if let Some(b) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
            (2, b, true)
        } else if rest.len() > 1 && rest.starts_with('0') {
            (8, &rest[1..], true)
        } else {
            (10, rest, false)
        };
    if raw_digits.is_empty()
        || raw_digits.ends_with('_')
        || (!allow_leading_us && raw_digits.starts_with('_'))
    {
        return Err(());
    }
    let mut digits = String::with_capacity(raw_digits.len());
    let mut prev_us = false;
    for ch in raw_digits.chars() {
        if ch == '_' {
            if prev_us {
                return Err(());
            }
            prev_us = true;
        } else if ch.is_digit(radix) {
            prev_us = false;
            digits.push(ch);
        } else {
            return Err(());
        }
    }
    if digits.is_empty() {
        return Err(());
    }
    let mag = u64::from_str_radix(&digits, radix).map_err(|_| ())?;
    if neg {
        if mag == (i64::MAX as u64) + 1 {
            Ok(i64::MIN)
        } else if mag <= i64::MAX as u64 {
            Ok(-(mag as i64))
        } else {
            Err(())
        }
    } else if mag <= i64::MAX as u64 {
        Ok(mag as i64)
    } else {
        Err(())
    }
}

fn parse_go_bool(raw: &str) -> std::result::Result<bool, ()> {
    match raw {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Ok(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Ok(false),
        _ => Err(()),
    }
}

pub fn run_cli(args: &[String]) -> i32 {
    let mut encode_b64 = false;
    let mut offset: u64 = 0;
    let mut raw_offset: i64 = 0;
    let mut length: Option<u64> = None;
    let mut raw_length: i64 = 0;
    let mut inline_data: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();

    // Go `flag` package stops parsing flags at the first non-flag positional argument (or `--`).
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            positionals.extend(args[i + 1..].iter().cloned());
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            positionals.extend(args[i..].iter().cloned());
            break;
        }
        let norm_flag = arg.strip_prefix("--").map(|rest| format!("-{rest}"));
        let tok = norm_flag.as_deref().unwrap_or(arg);
        match tok {
            "-h" | "-help" => {
                println!(
                    "Usage: gcloud-crc32c [-l LENGTH] [-o OFFSET] [-e] (-d DATA | FILE_PATH)\n  -d value\n    \toptional data chunk to hash. If not set, a file path must be provided.\n  -e\tencode hash as Base64 in big-endian byte order\n  -l int\n    \toptional length in bytes to hash\n  -o int\n    \toptional starting byte"
                );
                return 0;
            }
            "-e" => encode_b64 = true,
            other if other.starts_with("-e=") => {
                let raw = &other[3..];
                match parse_go_bool(raw) {
                    Ok(v) => encode_b64 = v,
                    Err(_) => {
                        eprintln!("invalid boolean value {:?} for -e: parse error", raw);
                        return 2;
                    }
                }
            }
            "-o" | "-l" | "-d" if i + 1 >= args.len() => {
                eprintln!("flag needs an argument: {tok}");
                return 2;
            }
            "-o" => {
                i += 1;
                match parse_go_int64(&args[i]) {
                    Ok(v) => {
                        raw_offset = v;
                        offset = v.max(0) as u64;
                    }
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -o: parse error", args[i]);
                        return 2;
                    }
                }
            }
            other if other.starts_with("-o=") => {
                let raw = &other[3..];
                match parse_go_int64(raw) {
                    Ok(v) => {
                        raw_offset = v;
                        offset = v.max(0) as u64;
                    }
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -o: parse error", raw);
                        return 2;
                    }
                }
            }
            "-l" if i + 1 < args.len() => {
                i += 1;
                match parse_go_int64(&args[i]) {
                    Ok(v) if v <= 0 => {
                        raw_length = v;
                        length = None;
                    }
                    Ok(v) => {
                        raw_length = v;
                        length = Some(v as u64);
                    }
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -l: parse error", args[i]);
                        return 2;
                    }
                }
            }
            other if other.starts_with("-l=") => {
                let raw = &other[3..];
                match parse_go_int64(raw) {
                    Ok(v) if v <= 0 => {
                        raw_length = v;
                        length = None;
                    }
                    Ok(v) => {
                        raw_length = v;
                        length = Some(v as u64);
                    }
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -l: parse error", raw);
                        return 2;
                    }
                }
            }
            "-d" if i + 1 < args.len() => {
                i += 1;
                inline_data = Some(args[i].clone());
            }
            other if other.starts_with("-d=") => {
                inline_data = Some(other[3..].to_string());
            }
            _ => {
                eprintln!("flag provided but not defined: {}", args[i]);
                return 2;
            }
        }
        i += 1;
    }

    if (inline_data.is_some() && !positionals.is_empty())
        || (inline_data.is_none() && positionals.len() != 1)
    {
        eprintln!(
            "Invalid arguments.\nUsage: gcloud-crc32c [-l LENGTH] [-o OFFSET] [-e] (-d DATA | FILE_PATH)"
        );
        return 1;
    }

    let hash = if let Some(data) = inline_data {
        let bytes = data.as_bytes();
        let start = (offset as usize).min(bytes.len());
        let end = length
            .map(|l| {
                start
                    .saturating_add(l.min(usize::MAX as u64) as usize)
                    .min(bytes.len())
            })
            .unwrap_or(bytes.len());
        crc32c(&bytes[start..end])
    } else {
        let path = &positionals[0];
        let mut crc = 0u32;
        let mut remaining = length;
        let mut buf = [0u8; 65536];
        if path == "-" {
            if raw_offset != 0 || raw_length != 0 {
                eprintln!("Offset and length flags are not supported when reading from stdin");
                return 1;
            }
            let stdin = std::io::stdin();
            let mut reader = stdin.lock();
            if offset > 0 {
                let mut to_skip = offset;
                while to_skip > 0 {
                    let chunk = (to_skip as usize).min(buf.len());
                    match reader.read(&mut buf[..chunk]) {
                        Ok(0) => break,
                        Ok(n) => to_skip = to_skip.saturating_sub(n as u64),
                        Err(e) => {
                            eprintln!("Read error: {e}");
                            return 1;
                        }
                    }
                }
            }
            loop {
                let max_read = remaining
                    .map(|r| (r as usize).min(buf.len()))
                    .unwrap_or(buf.len());
                if max_read == 0 {
                    break;
                }
                match reader.read(&mut buf[..max_read]) {
                    Ok(0) => break,
                    Ok(n) => {
                        crc = crc32c_append(crc, &buf[..n]);
                        if let Some(ref mut r) = remaining {
                            *r = r.saturating_sub(n as u64);
                        }
                    }
                    Err(e) => {
                        eprintln!("Read error: {e}");
                        return 1;
                    }
                }
            }
        } else {
            let mut f = match File::open(path) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("Failed to open {path}: {e}");
                    return 1;
                }
            };
            if offset > 0 && f.seek(SeekFrom::Start(offset)).is_err() {
                return 1;
            }
            loop {
                let max_read = remaining
                    .map(|r| (r as usize).min(buf.len()))
                    .unwrap_or(buf.len());
                if max_read == 0 {
                    break;
                }
                match f.read(&mut buf[..max_read]) {
                    Ok(0) => break,
                    Ok(n) => {
                        crc = crc32c_append(crc, &buf[..n]);
                        if let Some(ref mut r) = remaining {
                            *r = r.saturating_sub(n as u64);
                        }
                    }
                    Err(e) => {
                        eprintln!("Read error: {e}");
                        return 1;
                    }
                }
            }
        }
        crc
    };

    if encode_b64 {
        println!("{}", crc32c_base64(hash));
    } else {
        println!("{hash}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_crc32c_matches_google_gcloud_crc32c() {
        // Verified directly against Google's official gcloud-crc32c binary!
        assert_eq!(crc32c(b"hello gcloud"), 3309548260);
        assert_eq!(crc32c(b"123456789"), 0xe3069283);
    }
}
