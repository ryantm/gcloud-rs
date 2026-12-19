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

pub fn run_cli(args: &[String]) -> i32 {
    let mut encode_b64 = false;
    let mut offset: u64 = 0;
    let mut length: Option<u64> = None;
    let mut inline_data: Option<String> = None;
    let mut file_path: Option<String> = None;

    let mut i = 0;
    let mut after_double_dash = false;
    while i < args.len() {
        if after_double_dash {
            file_path = Some(args[i].clone());
            i += 1;
            continue;
        }
        if args[i] == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        let norm_flag = args[i].strip_prefix("--").map(|rest| format!("-{rest}"));
        let tok = norm_flag.as_deref().unwrap_or(args[i].as_str());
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
                match raw.to_ascii_lowercase().as_str() {
                    "true" | "t" | "1" => encode_b64 = true,
                    "false" | "f" | "0" => encode_b64 = false,
                    _ => {
                        eprintln!("invalid boolean value {:?} for -e: parse error", raw);
                        return 2;
                    }
                }
            }
            "-o" if i + 1 < args.len() => {
                i += 1;
                match args[i].parse() {
                    Ok(v) => offset = v,
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -o: parse error", args[i]);
                        return 2;
                    }
                }
            }
            other if other.starts_with("-o=") => {
                let raw = &other[3..];
                match raw.parse() {
                    Ok(v) => offset = v,
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -o: parse error", raw);
                        return 2;
                    }
                }
            }
            "-l" if i + 1 < args.len() => {
                i += 1;
                match args[i].parse::<u64>() {
                    Ok(0) => length = None,
                    Ok(v) => length = Some(v),
                    Err(_) => {
                        eprintln!("invalid value {:?} for flag -l: parse error", args[i]);
                        return 2;
                    }
                }
            }
            other if other.starts_with("-l=") => {
                let raw = &other[3..];
                match raw.parse::<u64>() {
                    Ok(0) => length = None,
                    Ok(v) => length = Some(v),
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
            other if !other.starts_with('-') => {
                file_path = Some(other.to_string());
            }
            _ => {
                eprintln!("Unknown flag: {}", args[i]);
                return 2;
            }
        }
        i += 1;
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
    } else if let Some(path) = file_path {
        let mut f = match File::open(&path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("Failed to open {path}: {e}");
                return 1;
            }
        };
        if offset > 0 && f.seek(SeekFrom::Start(offset)).is_err() {
            return 1;
        }
        let mut crc = 0u32;
        let mut remaining = length;
        let mut buf = [0u8; 65536];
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
        crc
    } else {
        eprintln!("Usage: gcloud-crc32c [-l LENGTH] [-o OFFSET] [-e] (-d DATA | FILE_PATH)");
        return 2;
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
