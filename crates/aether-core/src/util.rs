use crate::error::{AetherError, Result};
use crate::model::ChecksumSpec;
use md5::Md5;
use parking_lot::Mutex;
use sha2::{Digest, Sha256, Sha512};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;

/// Sanitize a filename so it is safe on Windows, macOS and Linux.
pub fn sanitize_filename(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim_matches(|c: char| c == '.' || c == ' ' || c == '_');
    let mut result = trimmed.to_string();
    while result.len() > 180 {
        result.pop();
    }
    if result.is_empty() || result == "." || result == ".." {
        "download".to_string()
    } else {
        result
    }
}

/// Parse `Content-Disposition`, supporting RFC 5987 `filename*=UTF-8''...`.
pub fn parse_content_disposition(header: &str) -> Option<String> {
    let mut extended = None;
    let mut plain = None;
    for part in header.split(';').skip(1) {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        if key == "filename*" {
            extended = Some(decode_rfc5987(value));
        } else if key == "filename" && plain.is_none() {
            plain = Some(value.to_string());
        }
    }
    extended.or(plain).map(|s| sanitize_filename(&s))
}

fn decode_rfc5987(value: &str) -> String {
    let (_, encoded) = value.split_once("''").unwrap_or(("UTF-8", value));
    percent_encoding::percent_decode_str(encoded)
        .decode_utf8_lossy()
        .to_string()
}

/// Derive a safe filename from a URL path.
pub fn filename_from_url(url: &url::Url) -> String {
    let raw = url
        .path_segments()
        .and_then(|mut segs| segs.next_back())
        .filter(|s| !s.is_empty())
        .map(|s| percent_encoding::percent_decode_str(s).decode_utf8_lossy().to_string())
        .unwrap_or_else(|| format!("download_{}", uuid::Uuid::new_v4().simple()));
    sanitize_filename(&raw)
}

/// Return a non-existing destination path, preserving file extension.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let name = sanitize_filename(name);
    let candidate = dir.join(&name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    let ext = Path::new(&name)
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..1000 {
        let candidate = dir.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem} ({}){ext}", uuid::Uuid::new_v4().simple()))
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

pub fn format_duration(secs: u64) -> String {
    if secs >= 86_400 {
        format!("{}天 {}小时", secs / 86_400, (secs % 86_400) / 3600)
    } else if secs >= 3600 {
        format!("{}小时 {}分", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}分 {}秒", secs / 60, secs % 60)
    } else {
        format!("{secs}秒")
    }
}

/// Shared asynchronous token-bucket limiter for global bandwidth throttling.
#[derive(Clone)]
pub struct RateLimiter {
    limit_bps: Arc<AtomicU64>,
    state: Arc<Mutex<(f64, Instant)>>,
}

impl RateLimiter {
    pub fn new(limit_bps: u64) -> Self {
        Self {
            limit_bps: Arc::new(AtomicU64::new(limit_bps)),
            state: Arc::new(Mutex::new((limit_bps as f64, Instant::now()))),
        }
    }

    pub fn set_limit(&self, limit_bps: u64) {
        self.limit_bps.store(limit_bps, Ordering::Relaxed);
        let mut state = self.state.lock();
        state.0 = state.0.min(limit_bps as f64);
        state.1 = Instant::now();
    }

    pub fn limit(&self) -> u64 {
        self.limit_bps.load(Ordering::Relaxed)
    }

    pub async fn acquire(&self, bytes: u64) {
        let limit = self.limit();
        if limit == 0 || bytes == 0 {
            return;
        }
        loop {
            let wait_secs = {
                let mut state = self.state.lock();
                let now = Instant::now();
                let elapsed = now.duration_since(state.1).as_secs_f64();
                state.1 = now;
                state.0 = (state.0 + elapsed * limit as f64).min(limit as f64 * 1.5);
                if state.0 >= bytes as f64 {
                    state.0 -= bytes as f64;
                    None
                } else {
                    Some((bytes as f64 - state.0) / limit as f64)
                }
            };
            match wait_secs {
                None => return,
                Some(secs) => tokio::time::sleep(Duration::from_secs_f64(secs.min(0.5))).await,
            }
        }
    }
}

/// Move a completed part file into a temporary destination, falling back to
/// copying when the parts directory and download directory are on different
/// filesystems.
pub async fn finalize_part_file(part: &Path, tmp: &Path) -> Result<()> {
    if let Some(parent) = tmp.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if tokio::fs::rename(part, tmp).await.is_err() {
        tokio::fs::copy(part, tmp).await?;
    }
    Ok(())
}

pub async fn verify_checksum(path: &Path, spec: &ChecksumSpec) -> Result<()> {
    let algo = spec.algo.to_ascii_lowercase();
    let mut file = tokio::fs::File::open(path).await?;
    let mut buf = vec![0u8; 256 * 1024];
    let expected = spec.expected.trim().to_ascii_lowercase();

    let actual = match algo.as_str() {
        "sha256" => {
            let mut hasher = Sha256::new();
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            hex::encode(hasher.finalize())
        }
        "sha512" => {
            let mut hasher = Sha512::new();
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            hex::encode(hasher.finalize())
        }
        "md5" => {
            let mut hasher = Md5::new();
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            hex::encode(hasher.finalize())
        }
        other => {
            return Err(AetherError::Other(format!("unsupported checksum algorithm: {other}")));
        }
    };

    if actual != expected {
        return Err(AetherError::ChecksumMismatch { expected, actual });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_rfc5987() {
        let s = parse_content_disposition(
            "attachment; filename=\"fallback.zip\"; filename*=UTF-8''%E4%B8%AD%E6%96%87%20%E6%96%87%E4%BB%B6.zip",
        );
        assert_eq!(s.as_deref(), Some("中文 文件.zip"));
    }

    #[test]
    fn sanitize_windows_reserved() {
        assert_eq!(sanitize_filename("../a:b*c?.txt"), "a_b_c_.txt");
    }
}
