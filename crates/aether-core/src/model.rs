use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Http,
    Https,
    Ftp,
    Ftps,
    Sftp,
    Ws,
    Wss,
    Magnet,
}

impl Protocol {
    pub fn detect(url: &str) -> Self {
        let lower = url.trim().to_ascii_lowercase();
        if lower.starts_with("https://") {
            Self::Https
        } else if lower.starts_with("http://") {
            Self::Http
        } else if lower.starts_with("ftps://") {
            Self::Ftps
        } else if lower.starts_with("ftp://") {
            Self::Ftp
        } else if lower.starts_with("sftp://") {
            Self::Sftp
        } else if lower.starts_with("wss://") {
            Self::Wss
        } else if lower.starts_with("ws://") {
            Self::Ws
        } else if lower.starts_with("magnet:?") {
            Self::Magnet
        } else {
            Self::Http
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Https => "HTTPS",
            Self::Ftp => "FTP",
            Self::Ftps => "FTPS",
            Self::Sftp => "SFTP",
            Self::Ws => "WS",
            Self::Wss => "WSS",
            Self::Magnet => "MAGNET",
        }
    }

    pub fn supports_range(&self) -> bool {
        matches!(self, Self::Http | Self::Https | Self::Ftp | Self::Ftps | Self::Sftp)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    #[default]
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChecksumSpec {
    pub algo: String,
    pub expected: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: String,
    pub url: String,
    pub protocol: Protocol,
    pub filename: String,
    pub save_path: String,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: TaskStatus,
    pub connections: u32,
    pub speed_bps: u64,
    pub checksum: Option<ChecksumSpec>,
    pub source: Option<String>,
    pub referrer: Option<String>,
    pub headers: Option<serde_json::Value>,
    pub error: Option<String>,
    pub retries: u32,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl DownloadTask {
    pub fn progress(&self) -> f64 {
        match self.total_bytes {
            Some(total) if total > 0 => (self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineSettings {
    pub download_dir: String,
    pub max_concurrent_tasks: usize,
    pub max_connections_per_task: u32,
    pub speed_limit_bps: u64,
    pub auto_capture_browser: bool,
    pub theme: String,
}

impl Default for EngineSettings {
    fn default() -> Self {
        let download_dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .map(|p| p.join("AetherDownloads"))
            .unwrap_or_else(|| std::path::PathBuf::from("AetherDownloads"))
            .to_string_lossy()
            .to_string();
        Self {
            download_dir,
            max_concurrent_tasks: 4,
            max_connections_per_task: 8,
            speed_limit_bps: 0,
            auto_capture_browser: true,
            theme: "light".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineEvent {
    TaskCreated { task: DownloadTask },
    TaskUpdated { task: DownloadTask },
    TaskRemoved { id: String },
    SettingsChanged { settings: EngineSettings },
    SpeedSample {
        total_speed_bps: u64,
        #[serde(default)]
        net_rx_bps: u64,
        #[serde(default)]
        net_tx_bps: u64,
    },
    Log { level: String, message: String },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewTaskRequest {
    pub url: String,
    pub filename: Option<String>,
    pub save_path: Option<String>,
    pub connections: Option<u32>,
    pub checksum: Option<ChecksumSpec>,
    pub source: Option<String>,
    pub referrer: Option<String>,
    pub headers: Option<serde_json::Value>,
    pub start_immediately: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub filename: String,
    pub total_bytes: Option<u64>,
    pub supports_range: bool,
    pub protocol: Protocol,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MagnetInfo {
    pub info_hash: String,
    pub display_name: Option<String>,
    pub trackers: Vec<String>,
}
