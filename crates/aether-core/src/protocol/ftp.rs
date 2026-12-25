use crate::error::{AetherError, Result};
use crate::model::{ProbeResult, Protocol};
use crate::protocol::DownloadContext;
use crate::util::{filename_from_url, verify_checksum};
use futures_util::io::AsyncReadExt;
use std::path::PathBuf;
use std::sync::Arc;
use suppaftp::types::FileType;
use suppaftp::{AsyncFtpStream, AsyncRustlsConnector, AsyncRustlsFtpStream, ImplAsyncFtpStream};
use tokio::io::AsyncWriteExt;
use tracing::debug;
use url::Url;

const READ_CHUNK: usize = 64 * 1024;

fn ftp_url(url: &str) -> Result<(Url, String, u16, String, String, String)> {
    let parsed = Url::parse(url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| AetherError::InvalidUrl("FTP URL missing host".to_string()))?
        .to_string();
    let port = parsed.port().unwrap_or(21);
    let user = if parsed.username().is_empty() {
        "anonymous".to_string()
    } else {
        percent_encoding::percent_decode_str(parsed.username())
            .decode_utf8_lossy()
            .to_string()
    };
    let password = parsed
        .password()
        .map(|p| percent_encoding::percent_decode_str(p).decode_utf8_lossy().to_string())
        .unwrap_or_else(|| "anonymous@aether".to_string());
    let remote_path = percent_encoding::percent_decode_str(parsed.path())
        .decode_utf8_lossy()
        .to_string();
    let remote_path = if remote_path.is_empty() {
        "/".to_string()
    } else {
        remote_path
    };
    Ok((parsed, host, port, user, password, remote_path))
}

#[allow(deprecated)]
fn tls_connector() -> Result<AsyncRustlsConnector> {
    let certs = rustls_native_certs::load_native_certs();
    let mut roots = rustls::RootCertStore::empty();
    for cert in certs.certs {
        let _ = roots.add(cert);
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| AetherError::Protocol(format!("TLS config error: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(AsyncRustlsConnector::from(futures_rustls::TlsConnector::from(Arc::new(config))))
}

macro_rules! ftp_probe {
    ($stream:expr, $user:expr, $pass:expr, $path:expr) => {{
        let mut ftp = $stream;
        ftp.login($user, $pass).await.map_err(ftp_err)?;
        ftp.transfer_type(FileType::Binary).await.map_err(ftp_err)?;
        let total = ftp.size($path).await.ok().map(|s| s as u64);
        let _ = ftp.quit().await;
        total
    }};
}

macro_rules! ftp_transfer {
    ($stream:expr, $ctx:expr, $user:expr, $pass:expr, $path:expr) => {{
        let mut ftp = $stream;
        let ctx = $ctx;
        tokio::fs::create_dir_all(&ctx.parts_dir).await?;
        let part_file = ctx.parts_dir.join("part_0000.bin");
        let mut offset = tokio::fs::metadata(&part_file)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        ftp.login($user, $pass).await.map_err(ftp_err)?;
        ftp.transfer_type(FileType::Binary).await.map_err(ftp_err)?;
        let total = ftp.size($path).await.ok().map(|s| s as u64).or(ctx.task.total_bytes);
        if let Some(total) = total {
            if offset > total {
                tokio::fs::remove_file(&part_file).await?;
                offset = 0;
            }
        }
        if offset > 0 {
            if let Err(e) = ftp.resume_transfer(offset as usize).await {
                debug!("FTP server declined REST, restarting from 0: {e}");
                tokio::fs::remove_file(&part_file).await?;
            }
        }

        let mut stream = ftp.retr_as_stream($path).await.map_err(ftp_err)?;
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part_file)
            .await?;
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            ctx.control.wait_if_paused().await?;
            let n = stream.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            ctx.account(n as u64, total).await?;
            file.write_all(&buf[..n]).await?;
        }
        file.flush().await?;
        drop(file);
        let _ = ftp.finalize_retr_stream(stream).await;
        let _ = ftp.quit().await;

        let final_path = PathBuf::from(&ctx.task.save_path);
        if let Some(parent) = final_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let tmp_path = final_path.with_extension("aether-tmp");
        tokio::fs::copy(&part_file, &tmp_path).await?;
        if let Some(checksum) = &ctx.task.checksum {
            verify_checksum(&tmp_path, checksum).await?;
        }
        tokio::fs::rename(&tmp_path, &final_path).await?;
        let _ = tokio::fs::remove_dir_all(&ctx.parts_dir).await;
    }};
}

pub async fn probe(raw_url: &str) -> Result<ProbeResult> {
    let (parsed, host, port, user, password, remote_path) = ftp_url(raw_url)?;
    let secure = matches!(Protocol::detect(raw_url), Protocol::Ftps);
    let total_bytes = if secure {
        let stream: AsyncRustlsFtpStream = ImplAsyncFtpStream::connect((host.as_str(), port))
            .await
            .map_err(ftp_err)?;
        let stream = stream
            .into_secure(tls_connector()?, &host)
            .await
            .map_err(ftp_err)?;
        ftp_probe!(stream, &user, &password, &remote_path)
    } else {
        let stream = AsyncFtpStream::connect((host.as_str(), port))
            .await
            .map_err(ftp_err)?;
        ftp_probe!(stream, &user, &password, &remote_path)
    };
    Ok(ProbeResult {
        filename: filename_from_url(&parsed),
        total_bytes,
        supports_range: true,
        protocol: Protocol::detect(raw_url),
        etag: None,
        last_modified: None,
    })
}

pub async fn download(ctx: DownloadContext) -> Result<()> {
    let (_, host, port, user, password, remote_path) = ftp_url(&ctx.task.url)?;
    let secure = matches!(ctx.task.protocol, Protocol::Ftps);
    if secure {
        let stream: AsyncRustlsFtpStream = ImplAsyncFtpStream::connect((host.as_str(), port))
            .await
            .map_err(ftp_err)?;
        let stream = stream
            .into_secure(tls_connector()?, &host)
            .await
            .map_err(ftp_err)?;
        ftp_transfer!(stream, &ctx, &user, &password, &remote_path);
    } else {
        let stream = AsyncFtpStream::connect((host.as_str(), port))
            .await
            .map_err(ftp_err)?;
        ftp_transfer!(stream, &ctx, &user, &password, &remote_path);
    }
    Ok(())
}

fn ftp_err(err: suppaftp::FtpError) -> AetherError {
    AetherError::Protocol(format!("FTP: {err}"))
}
