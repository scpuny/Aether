pub mod ftp;
pub mod http;
pub mod magnet;
pub mod sftp;
pub mod ws;

use crate::error::{AetherError, Result};
use crate::model::{DownloadTask, ProbeResult, Protocol};
use crate::util::RateLimiter;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

pub const RUNNING: u8 = 0;
pub const PAUSED: u8 = 1;
pub const CANCELLED: u8 = 2;

#[derive(Clone)]
pub struct TaskControl {
    pub state: Arc<AtomicU8>,
    pub notify: Arc<Notify>,
}

impl Default for TaskControl {
    fn default() -> Self {
        Self {
            state: Arc::new(AtomicU8::new(RUNNING)),
            notify: Arc::new(Notify::new()),
        }
    }
}

impl TaskControl {
    pub fn pause(&self) {
        self.state.store(PAUSED, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.state.store(RUNNING, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn cancel(&self) {
        self.state.store(CANCELLED, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::SeqCst) == CANCELLED
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(AetherError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub async fn wait_if_paused(&self) -> Result<()> {
        loop {
            self.check()?;
            if self.state.load(Ordering::SeqCst) == PAUSED {
                let notified = self.notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.state.load(Ordering::SeqCst) == PAUSED {
                    notified.await;
                }
            } else {
                return Ok(());
            }
        }
    }
}

pub type ProgressCallback = Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

pub struct DownloadContext {
    pub task: DownloadTask,
    pub parts_dir: PathBuf,
    pub control: TaskControl,
    pub limiter: RateLimiter,
    pub on_progress: ProgressCallback,
}

impl DownloadContext {
    pub async fn account(&self, bytes: u64, total: Option<u64>) -> Result<()> {
        self.control.check()?;
        self.limiter.acquire(bytes).await;
        self.control.check()?;
        (self.on_progress)(bytes, total);
        Ok(())
    }
}

pub async fn probe(url: &str) -> Result<ProbeResult> {
    probe_with_options(url, None, None).await
}

pub async fn probe_with_options(
    url: &str,
    referrer: Option<&str>,
    headers: Option<&serde_json::Value>,
) -> Result<ProbeResult> {
    let protocol = Protocol::detect(url);
    match protocol {
        Protocol::Http | Protocol::Https => http::probe_with_options(url, referrer, headers).await,
        Protocol::Ftp | Protocol::Ftps => ftp::probe(url).await,
        Protocol::Sftp => sftp::probe(url).await,
        Protocol::Ws | Protocol::Wss => Ok(ProbeResult {
            filename: ws::suggested_filename(url),
            total_bytes: None,
            supports_range: false,
            protocol,
            etag: None,
            last_modified: None,
        }),
        Protocol::Magnet => {
            let info = magnet::parse_magnet(url)?;
            Err(AetherError::UnsupportedProtocol(format!(
                "BitTorrent magnet link parsed (info_hash={}, name={:?}); a BT engine plugin is required",
                info.info_hash, info.display_name
            )))
        }
    }
}

pub async fn download(ctx: DownloadContext) -> Result<()> {
    match ctx.task.protocol {
        Protocol::Http | Protocol::Https => http::download(ctx).await,
        Protocol::Ftp | Protocol::Ftps => ftp::download(ctx).await,
        Protocol::Sftp => sftp::download(ctx).await,
        Protocol::Ws | Protocol::Wss => ws::download(ctx).await,
        Protocol::Magnet => Err(AetherError::UnsupportedProtocol(
            "BitTorrent/magnet is a reserved extension point; no BT engine is bundled".to_string(),
        )),
    }
}
