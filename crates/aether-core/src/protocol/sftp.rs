use crate::error::{AetherError, Result};
use crate::model::{ProbeResult, Protocol};
use crate::protocol::DownloadContext;
use crate::util::{filename_from_url, finalize_part_file, verify_checksum};
use russh::keys::PrivateKeyWithHashAlg;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use url::Url;

const READ_CHUNK: usize = 64 * 1024;

struct SftpHandler {
    host: String,
    host_key: String,
}

impl russh::client::Handler for SftpHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        match verify_host_key(&self.host, &self.host_key, server_public_key)? {
            HostKeyStatus::Trusted => Ok(true),
            HostKeyStatus::Unknown => {
                remember_host_key(&self.host_key, server_public_key)?;
                Ok(true)
            }
        }
    }
}

enum HostKeyStatus {
    Trusted,
    Unknown,
}

fn host_pattern_matches(pattern: &str, host: &str, host_key: &str) -> bool {
    pattern.split(',').any(|entry| {
        let entry = entry.trim();
        entry == host_key
            || entry == host
            || entry == "*"
            || (entry.len() > 2
                && entry.starts_with('*')
                && entry.ends_with('*')
                && host.contains(&entry[1..entry.len() - 1]))
    })
}

/// Match OpenSSH hashed host entries (`|1|<base64 salt>|<base64 hmac>`).
fn hashed_host_matches(line: &str, host_key: &str) -> bool {
    use base64::Engine;
    use hmac::{Hmac, Mac};
    use sha1::Sha1;

    let Some(rest) = line.strip_prefix("|1|") else {
        return false;
    };
    let Some((salt_b64, hash_b64)) = rest.split_once('|') else {
        return false;
    };
    let Ok(salt) = base64::engine::general_purpose::STANDARD.decode(salt_b64) else {
        return false;
    };
    let Ok(expected) = base64::engine::general_purpose::STANDARD.decode(hash_b64) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(&salt) else {
        return false;
    };
    mac.update(host_key.as_bytes());
    mac.verify_slice(&expected).is_ok()
}

/// Check ~/.ssh/known_hosts and Aether's trust-on-first-use store.
/// A host with known keys but no matching key is rejected.
fn verify_host_key(
    host: &str,
    host_key: &str,
    server_key: &russh::keys::PublicKey,
) -> anyhow::Result<HostKeyStatus> {
    let Some(home) = dirs::home_dir() else {
        anyhow::bail!("cannot resolve home directory for SSH host key verification");
    };
    let mut found_entry = false;
    for rel in ["ssh/known_hosts", "ssh/aether_known_hosts"] {
        let path = home.join(rel);
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_whitespace();
            let (Some(pattern), Some(algo), Some(b64)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let matched = if pattern.starts_with("|1|") {
                hashed_host_matches(pattern, host_key)
            } else {
                host_pattern_matches(pattern, host, host_key)
            };
            if !matched {
                continue;
            }
            found_entry = true;
            let candidate = russh::keys::PublicKey::from_openssh(&format!("{algo} {b64}")).ok();
            if candidate.as_ref() == Some(server_key) {
                return Ok(HostKeyStatus::Trusted);
            }
        }
    }
    if found_entry {
        anyhow::bail!(
            "host key for {host_key} does not match known_hosts; \
             verify the server or remove the stale entry"
        );
    }
    Ok(HostKeyStatus::Unknown)
}

fn remember_host_key(
    host_key: &str,
    server_key: &russh::keys::PublicKey,
) -> anyhow::Result<()> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("cannot resolve home directory"))?;
    let dir = home.join(".ssh");
    std::fs::create_dir_all(&dir)?;
    let encoded = server_key.to_openssh()?;
    let mut fields = encoded.split_whitespace();
    let algo = fields.next().unwrap_or("");
    let b64 = fields.next().unwrap_or("");
    if algo.is_empty() || b64.is_empty() {
        anyhow::bail!("cannot encode server host key");
    }
    let path = dir.join("aether_known_hosts");
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)?;
        writeln!(file, "{host_key} {algo} {b64}")?;
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
        writeln!(file, "{host_key} {algo} {b64}")?;
    }
    Ok(())
}

struct SftpConnection {
    _session: russh::client::Handle<SftpHandler>,
    sftp: SftpSession,
    remote_path: String,
    parsed: Url,
}

fn parse_sftp_url(raw_url: &str) -> Result<(Url, String, u16, String, Option<String>, String)> {
    let parsed = Url::parse(raw_url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| AetherError::InvalidUrl("SFTP URL missing host".to_string()))?
        .to_string();
    let port = parsed.port().unwrap_or(22);
    let user = if parsed.username().is_empty() {
        whoami().unwrap_or_else(|| "anonymous".to_string())
    } else {
        percent_encoding::percent_decode_str(parsed.username())
            .decode_utf8_lossy()
            .to_string()
    };
    let password = parsed
        .password()
        .map(|p| percent_encoding::percent_decode_str(p).decode_utf8_lossy().to_string());
    let remote_path = percent_encoding::percent_decode_str(parsed.path())
        .decode_utf8_lossy()
        .to_string();
    let remote_path = if remote_path.is_empty() {
        ".".to_string()
    } else {
        remote_path
    };
    Ok((parsed, host, port, user, password, remote_path))
}

fn whoami() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
}

async fn open_sftp(raw_url: &str) -> Result<SftpConnection> {
    let (parsed, host, port, user, password, remote_path) = parse_sftp_url(raw_url)?;
    let config = Arc::new(russh::client::Config::default());
    let host_key = if port == 22 {
        host.clone()
    } else {
        format!("[{host}]:{port}")
    };
    let handler = SftpHandler {
        host: host.clone(),
        host_key,
    };
    let mut session = russh::client::connect(config, (host.as_str(), port), handler)
        .await
        .map_err(|e| AetherError::Protocol(format!("SSH connect failed: {e}")))?;

    let mut authenticated = false;
    if let Some(pass) = password {
        let res = session
            .authenticate_password(&user, pass)
            .await
            .map_err(|e| AetherError::Protocol(format!("SSH password auth failed: {e}")))?;
        authenticated = res.success();
    }

    if !authenticated {
        if let Some(home) = dirs::home_dir() {
            for key_name in ["id_ed25519", "id_rsa", "id_ecdsa"] {
                let key_path = home.join(".ssh").join(key_name);
                if !key_path.exists() {
                    continue;
                }
                if let Ok(key) = russh::keys::PrivateKey::read_openssh_file(&key_path) {
                    let arg = PrivateKeyWithHashAlg::new(Arc::new(key), None);
                    if let Ok(res) = session.authenticate_publickey(&user, arg).await {
                        if res.success() {
                            authenticated = true;
                            break;
                        }
                    }
                }
            }
        }
    }

    if !authenticated {
        return Err(AetherError::AuthRequired(format!("sftp://{host}")));
    }

    let channel = session
        .channel_open_session()
        .await
        .map_err(|e| AetherError::Protocol(format!("SSH channel open failed: {e}")))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| AetherError::Protocol(format!("SFTP subsystem failed: {e}")))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| AetherError::Protocol(format!("SFTP init failed: {e}")))?;

    Ok(SftpConnection {
        _session: session,
        sftp,
        remote_path,
        parsed,
    })
}

pub async fn probe(raw_url: &str) -> Result<ProbeResult> {
    let conn = open_sftp(raw_url).await?;
    let total_bytes = conn
        .sftp
        .metadata(&conn.remote_path)
        .await
        .ok()
        .and_then(|m| m.size);
    Ok(ProbeResult {
        filename: filename_from_url(&conn.parsed),
        total_bytes,
        supports_range: true,
        protocol: Protocol::Sftp,
        etag: None,
        last_modified: None,
    })
}

pub async fn download(ctx: DownloadContext) -> Result<()> {
    let conn = open_sftp(&ctx.task.url).await?;
    tokio::fs::create_dir_all(&ctx.parts_dir).await?;
    let part_file = ctx.parts_dir.join("part_0000.bin");
    let mut offset = tokio::fs::metadata(&part_file)
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    let total = conn
        .sftp
        .metadata(&conn.remote_path)
        .await
        .ok()
        .and_then(|m| m.size)
        .or(ctx.task.total_bytes);
    if let Some(total) = total {
        if offset > total {
            tokio::fs::remove_file(&part_file).await?;
            offset = 0;
        }
    }

    let mut remote = conn
        .sftp
        .open_with_flags(&conn.remote_path, OpenFlags::READ)
        .await
        .map_err(|e| AetherError::Protocol(format!("SFTP open failed: {e}")))?;
    if offset > 0 {
        remote.seek(SeekFrom::Start(offset)).await?;
    }

    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&part_file)
        .await?;
    let mut buf = vec![0u8; READ_CHUNK];
    loop {
        ctx.control.wait_if_paused().await?;
        let n = remote.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        ctx.account(n as u64, total).await?;
        file.write_all(&buf[..n]).await?;
    }
    file.flush().await?;
    drop(file);
    drop(remote);
    drop(conn);

    let final_path = PathBuf::from(&ctx.task.save_path);
    let tmp_path = final_path.with_extension("aether-tmp");
    finalize_part_file(&part_file, &tmp_path).await?;
    if let Some(checksum) = &ctx.task.checksum {
        verify_checksum(&tmp_path, checksum).await?;
    }
    tokio::fs::rename(&tmp_path, &final_path).await?;
    let _ = tokio::fs::remove_dir_all(&ctx.parts_dir).await;
    Ok(())
}
