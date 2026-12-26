use crate::error::{AetherError, Result};
use crate::model::{ProbeResult, Protocol};
use crate::protocol::{DownloadContext, TaskControl};
use crate::util::{filename_from_url, parse_content_disposition, verify_checksum};
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, ETAG, LAST_MODIFIED, RANGE, REFERER};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{debug, warn};
use url::Url;

const MIN_MULTIPART_SIZE: u64 = 2 * 1024 * 1024;
const MAX_RETRIES: u32 = 3;
const READ_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PartPlan {
    etag: Option<String>,
    last_modified: Option<String>,
    total: u64,
    parts: Vec<PartRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PartRange {
    start: u64,
    end: u64,
}

fn build_client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("AetherDownloader/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .pool_max_idle_per_host(16)
        .build()?)
}

/// Build request headers from an optional JSON object and a browser referrer.
/// Hop-by-hop and range-related headers are ignored so they cannot break
/// resumable transfers; invalid names/values are rejected by reqwest.
fn build_extra_headers(
    headers: Option<&Value>,
    referrer: Option<&str>,
) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    let mut has_referer = false;
    if let Some(Value::Object(obj)) = headers {
        for (key, value) in obj {
            let Some(raw) = value.as_str() else { continue };
            let Ok(name) = HeaderName::from_bytes(key.as_bytes()) else { continue };
            let lower = name.as_str().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "range" | "host" | "content-length" | "connection"
                    | "transfer-encoding" | "te" | "upgrade" | "proxy-authorization"
            ) {
                continue;
            }
            let Ok(parsed) = HeaderValue::from_str(raw) else { continue };
            if lower == "referer" {
                has_referer = true;
            }
            map.insert(name, parsed);
        }
    }
    if !has_referer {
        if let Some(referrer) = referrer.filter(|s| !s.trim().is_empty()) {
            if let Ok(parsed) = HeaderValue::from_str(referrer) {
                map.insert(REFERER, parsed);
            }
        }
    }
    Ok(map)
}

pub async fn probe(raw_url: &str) -> Result<ProbeResult> {
    probe_with_options(raw_url, None, None).await
}

pub async fn probe_with_options(
    raw_url: &str,
    referrer: Option<&str>,
    headers: Option<&Value>,
) -> Result<ProbeResult> {
    let url = Url::parse(raw_url)?;
    let client = build_client()?;
    let extra = build_extra_headers(headers, referrer)?;
    let mut resp = client
        .head(url.clone())
        .headers(extra.clone())
        .send()
        .await?;

    // Some servers reject HEAD (405/501/403/404). A 404 HEAD response still carries
    // Content-Length: 0, which must not be mistaken for the file size.
    if !resp.status().is_success() {
        resp = client
            .get(url.clone())
            .headers(extra)
            .header(RANGE, "bytes=0-0")
            .send()
            .await?;
    }
    if !resp.status().is_success() {
        return Err(crate::error::AetherError::Protocol(format!(
            "HTTP probe failed with status {}",
            resp.status()
        )));
    }

    let headers = resp.headers().clone();
    let status = resp.status();
    drop(resp);

    let total_bytes = if status == StatusCode::PARTIAL_CONTENT {
        headers
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.rsplit('/').next())
            .and_then(|s| s.parse::<u64>().ok())
            .or_else(|| content_range_total(&headers))
    } else {
        headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
    };

    let supports_range = status == StatusCode::PARTIAL_CONTENT
        || headers
            .get("accept-ranges")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.to_ascii_lowercase().contains("bytes"));

    let filename = headers
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition)
        .unwrap_or_else(|| filename_from_url(&url));

    Ok(ProbeResult {
        filename,
        total_bytes,
        supports_range,
        protocol: Protocol::detect(raw_url),
        etag: header_str(&headers, ETAG),
        last_modified: header_str(&headers, LAST_MODIFIED),
    })
}

fn header_str(headers: &reqwest::header::HeaderMap, key: reqwest::header::HeaderName) -> Option<String> {
    headers.get(key).and_then(|v| v.to_str().ok()).map(|s| s.to_string())
}

fn content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split('/').next_back())
        .and_then(|s| s.parse::<u64>().ok())
}

fn plan_path(parts_dir: &std::path::Path) -> PathBuf {
    parts_dir.join("plan.json")
}

fn part_path(parts_dir: &std::path::Path, index: usize) -> PathBuf {
    parts_dir.join(format!("part_{index:04}.bin"))
}

async fn existing_size(path: &std::path::Path) -> u64 {
    tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0)
}

fn make_plan(total: u64, connections: u32, etag: Option<String>, last_modified: Option<String>) -> PartPlan {
    let count = if total >= MIN_MULTIPART_SIZE && connections > 1 {
        (connections as u64).min((total / (512 * 1024)).max(1)).max(1) as usize
    } else {
        1
    };
    let chunk = total.div_ceil(count as u64);
    let mut parts = Vec::with_capacity(count);
    let mut start = 0;
    for _ in 0..count {
        if start >= total {
            break;
        }
        let end = (start + chunk - 1).min(total - 1);
        parts.push(PartRange { start, end });
        start = end + 1;
    }
    PartPlan { etag, last_modified, total, parts }
}

pub async fn download(ctx: DownloadContext) -> Result<()> {
    let client = build_client()?;
    let url = Url::parse(&ctx.task.url)?;
    tokio::fs::create_dir_all(&ctx.parts_dir).await?;

    let extra_headers = build_extra_headers(ctx.task.headers.as_ref(), ctx.task.referrer.as_deref())?;
    let probe = probe_with_options(
        &ctx.task.url,
        ctx.task.referrer.as_deref(),
        ctx.task.headers.as_ref(),
    )
    .await
    .unwrap_or_else(|e| {
        debug!("HTTP probe failed, continuing with direct download: {e}");
        ProbeResult {
            filename: ctx.task.filename.clone(),
            total_bytes: ctx.task.total_bytes,
            supports_range: false,
            protocol: Protocol::Http,
            etag: None,
            last_modified: None,
        }
    });
    let total = probe.total_bytes.or(ctx.task.total_bytes);
    // Multi-part plans require Range support; otherwise every part would fetch
    // the full body and merging would duplicate the file.
    let supports_range = probe.supports_range && total.unwrap_or(0) > 0;
    let connections = if supports_range { ctx.task.connections } else { 1 };

    let plan = match total {
        Some(total) if total > 0 => {
            let loaded = load_plan(&ctx.parts_dir).await;
            let valid = loaded.as_ref().is_some_and(|p| {
                p.total == total
                    && p.etag == probe.etag
                    && p.last_modified == probe.last_modified
                    && !p.parts.is_empty()
                    && (supports_range || p.parts.len() == 1)
            });
            if valid {
                loaded.unwrap()
            } else {
                let p = make_plan(total, connections, probe.etag.clone(), probe.last_modified.clone());
                save_plan(&ctx.parts_dir, &p).await?;
                p
            }
        }
        _ => {
            // Unknown size: single streaming connection into part_0.
            PartPlan {
                etag: probe.etag.clone(),
                last_modified: probe.last_modified.clone(),
                total: 0,
                parts: vec![PartRange { start: 0, end: u64::MAX }],
            }
        }
    };

    let mut handles = Vec::with_capacity(plan.parts.len());

    for (index, range) in plan.parts.iter().enumerate() {
        let client = client.clone();
        let url = url.clone();
        let ctx = ctx_clone(&ctx);
        let range = range.clone();
        let total = if plan.total > 0 { Some(plan.total) } else { None };
        let path = part_path(&ctx.parts_dir, index);
        let extra = extra_headers.clone();

        handles.push(tokio::spawn(async move {
            download_part(&client, url, &ctx, &path, index, &range, total, supports_range, &extra).await
        }));
    }

    let mut first_err = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
                ctx.control.cancel();
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(AetherError::Protocol(format!("part task panicked: {e}")));
                }
                ctx.control.cancel();
            }
        }
    }
    if let Some(err) = first_err {
        return Err(err);
    }

    let final_path = PathBuf::from(&ctx.task.save_path);
    if let Some(parent) = final_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp_path = final_path.with_extension("aether-tmp");
    let mut out = tokio::fs::File::create(&tmp_path).await?;
    let mut written = 0u64;

    for index in 0..plan.parts.len() {
        let path = part_path(&ctx.parts_dir, index);
        let mut file = tokio::fs::File::open(&path).await?;
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            ctx.control.check()?;
            ctx.control.wait_if_paused().await?;
            let n = file.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).await?;
            written += n as u64;
        }
    }
    out.flush().await?;
    drop(out);

    if plan.total > 0 && written != plan.total {
        return Err(AetherError::Protocol(format!(
            "assembled size mismatch: expected {}, got {written}",
            plan.total
        )));
    }

    if let Some(checksum) = &ctx.task.checksum {
        verify_checksum(&tmp_path, checksum).await?;
    }

    tokio::fs::rename(&tmp_path, &final_path).await?;
    let _ = tokio::fs::remove_dir_all(&ctx.parts_dir).await;
    Ok(())
}

fn ctx_clone(ctx: &DownloadContext) -> DownloadContext {
    DownloadContext {
        task: ctx.task.clone(),
        parts_dir: ctx.parts_dir.clone(),
        control: ctx.control.clone(),
        limiter: ctx.limiter.clone(),
        on_progress: ctx.on_progress.clone(),
    }
}

async fn download_part(
    client: &Client,
    url: Url,
    ctx: &DownloadContext,
    path: &std::path::Path,
    index: usize,
    range: &PartRange,
    total: Option<u64>,
    supports_range: bool,
    extra_headers: &HeaderMap,
) -> Result<()> {
    let mut retries = 0;
    loop {
        ctx.control.check()?;
        let offset = existing_size(path).await;
        let expected = if !supports_range {
            // Single full-body stream: validate against the known total when available.
            total.unwrap_or(0)
        } else if range.end != u64::MAX {
            range.end - range.start + 1
        } else {
            0
        };
        if expected > 0 && offset >= expected {
            return Ok(());
        }

        let mut req = client.get(url.clone()).headers(extra_headers.clone());
        if supports_range && range.end != u64::MAX {
            let start = range.start + offset;
            req = req.header(RANGE, format!("bytes={start}-{}", range.end));
        } else if supports_range && offset > 0 {
            req = req.header(RANGE, format!("bytes={offset}-"));
        } else if offset > 0 {
            // Without Range support a resumed stream cannot continue from offset.
            let _ = tokio::fs::remove_file(path).await;
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) if retries < MAX_RETRIES && !ctx.control.is_cancelled() => {
                retries += 1;
                warn!("part {index} request failed, retry {retries}: {e}");
                tokio::time::sleep(Duration::from_millis(300 * retries as u64)).await;
                continue;
            }
            Err(e) => return Err(AetherError::Network(e.to_string())),
        };

        if !resp.status().is_success() && resp.status() != StatusCode::PARTIAL_CONTENT {
            return Err(AetherError::Protocol(format!(
                "part {index} HTTP {}",
                resp.status()
            )));
        }

        // Server ignored Range and returned full body: restart from scratch.
        if resp.status() == StatusCode::OK && (offset > 0 || range.start > 0) {
            let _ = tokio::fs::remove_file(path).await;
        }

        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .await?;

        let mut stream = resp.bytes_stream();
        let mut stream_err = None;
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) if !bytes.is_empty() => {
                    if let Err(e) = ctx.control.wait_if_paused().await {
                        stream_err = Some(e);
                        break;
                    }
                    if let Err(e) = ctx.account(bytes.len() as u64, total).await {
                        stream_err = Some(e);
                        break;
                    }
                    if let Err(e) = file.write_all(&bytes).await {
                        stream_err = Some(AetherError::Io(e));
                        break;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    stream_err = Some(AetherError::Network(e.to_string()));
                    break;
                }
            }
        }
        let _ = file.flush().await;
        drop(file);

        let actual = existing_size(path).await;
        if expected > 0 && actual >= expected {
            return Ok(());
        }
        if expected == 0 && stream_err.is_none() {
            // Unknown content length: a clean EOF means the transfer finished.
            return Ok(());
        }

        if let Some(err) = stream_err {
            if matches!(err, AetherError::Cancelled) || retries >= MAX_RETRIES {
                return Err(err);
            }
            retries += 1;
            warn!("part {index} stream interrupted, retry {retries}: {err}");
            tokio::time::sleep(Duration::from_millis(400 * retries as u64)).await;
            continue;
        }
        if retries >= MAX_RETRIES {
            return Err(AetherError::Protocol(format!(
                "part {index} incomplete: {actual}/{expected}"
            )));
        }
        retries += 1;
    }
}

async fn load_plan(parts_dir: &std::path::Path) -> Option<PartPlan> {
    let data = tokio::fs::read(plan_path(parts_dir)).await.ok()?;
    serde_json::from_slice(&data).ok()
}

async fn save_plan(parts_dir: &std::path::Path, plan: &PartPlan) -> Result<()> {
    let data = serde_json::to_vec_pretty(plan)?;
    tokio::fs::write(plan_path(parts_dir), data).await?;
    Ok(())
}

/// Keep `TaskControl` referenced for potential future cancellation hooks.
#[allow(dead_code)]
fn _assert_control(_: &TaskControl) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extra_headers_apply_referrer_and_filter_unsafe() {
        let map = build_extra_headers(
            Some(&json!({
                "Authorization": "Bearer token",
                "Range": "bytes=0-10",
                "Host": "evil.example",
                "X-Bad": "a\r\nInjected: 1"
            })),
            Some("https://origin.example/page"),
        )
        .unwrap();
        assert_eq!(map.get("authorization").unwrap(), "Bearer token");
        assert_eq!(map.get("referer").unwrap(), "https://origin.example/page");
        assert!(map.get("range").is_none());
        assert!(map.get("host").is_none());
        assert!(map.get("x-bad").is_none());
    }

    #[test]
    fn explicit_referer_header_wins() {
        let map = build_extra_headers(
            Some(&json!({ "Referer": "https://explicit.example/" })),
            Some("https://fallback.example/"),
        )
        .unwrap();
        assert_eq!(map.get("referer").unwrap(), "https://explicit.example/");
    }

    #[test]
    fn make_plan_splits_large_files_and_keeps_small_single() {
        let total = 10 * 1024 * 1024;
        let plan = make_plan(total, 4, None, None);
        assert_eq!(plan.parts.len(), 4);
        assert_eq!(plan.parts[0].start, 0);
        assert_eq!(plan.parts.last().unwrap().end, total - 1);
        assert_eq!(make_plan(1024, 8, None, None).parts.len(), 1);
    }
}
