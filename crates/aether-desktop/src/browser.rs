use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const HOST_NAME: &str = "com.aether.downloader";
pub const CHROME_EXTENSION_ID: &str = "gejbmiiojgaomohidenfmichblbcgaak";
pub const FIREFOX_EXTENSION_ID: &str = "aether-downloader@xhmes.com";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserInstallReport {
    pub native_host_path: PathBuf,
    pub manifest_path: PathBuf,
    pub installed_browsers: Vec<String>,
    pub chromium_extension_id: String,
    pub firefox_extension_id: String,
}

#[derive(Debug, Clone)]
struct BrowserTarget {
    name: &'static str,
    kind: BrowserKind,
    /// Relative to config_dir on Linux, or Application Support on macOS.
    dirs: &'static [&'static str],
    windows_key: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowserKind {
    Chromium,
    Firefox,
}

const CHROMIUM_TARGETS: &[BrowserTarget] = &[
    BrowserTarget {
        name: "Google Chrome",
        kind: BrowserKind::Chromium,
        dirs: &["google-chrome", "Google/Chrome"],
        windows_key: Some(r"Software\Google\Chrome\NativeMessagingHosts"),
    },
    BrowserTarget {
        name: "Chromium",
        kind: BrowserKind::Chromium,
        dirs: &["chromium", "Chromium"],
        windows_key: Some(r"Software\Chromium\NativeMessagingHosts"),
    },
    BrowserTarget {
        name: "Microsoft Edge",
        kind: BrowserKind::Chromium,
        dirs: &["microsoft-edge", "Microsoft Edge"],
        windows_key: Some(r"Software\Microsoft\Edge\NativeMessagingHosts"),
    },
    BrowserTarget {
        name: "Brave",
        kind: BrowserKind::Chromium,
        dirs: &["BraveSoftware/Brave-Browser", "BraveSoftware/Brave-Browser"],
        windows_key: Some(r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts"),
    },
    BrowserTarget {
        name: "Vivaldi",
        kind: BrowserKind::Chromium,
        dirs: &["vivaldi", "Vivaldi"],
        windows_key: Some(r"Software\Vivaldi\NativeMessagingHosts"),
    },
];

const FIREFOX_TARGET: BrowserTarget = BrowserTarget {
    name: "Mozilla Firefox",
    kind: BrowserKind::Firefox,
    dirs: &[".mozilla", "Mozilla"],
    windows_key: Some(r"Software\Mozilla\NativeMessagingHosts"),
};

fn native_host_executable() -> PathBuf {
    if let Ok(custom) = std::env::var("AETHER_NATIVE_HOST") {
        let p = PathBuf::from(custom);
        if p.exists() {
            return p;
        }
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let file_name = if cfg!(windows) {
        "aether-native-host.exe"
    } else {
        "aether-native-host"
    };
    let sibling = exe.parent().unwrap_or(Path::new(".")).join(file_name);
    if sibling.exists() {
        return sibling;
    }
    PathBuf::from(file_name)
}

fn host_manifest_path(_host_path: &Path, kind: BrowserKind) -> PathBuf {
    if cfg!(windows) {
        let base = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Aether")
            .join("NativeMessaging");
        let name = match kind {
            BrowserKind::Chromium => format!("{HOST_NAME}.json"),
            BrowserKind::Firefox => format!("{HOST_NAME}-firefox.json"),
        };
        return base.join(name);
    }
    if cfg!(target_os = "macos") {
        let support = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support");
        let rel = match kind {
            BrowserKind::Chromium => "Google/Chrome/NativeMessagingHosts",
            BrowserKind::Firefox => "Mozilla/NativeMessagingHosts",
        };
        return support.join(rel).join(format!("{HOST_NAME}.json"));
    }
    // Linux
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    match kind {
        BrowserKind::Chromium => base.join("google-chrome/NativeMessagingHosts").join(format!("{HOST_NAME}.json")),
        BrowserKind::Firefox => dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".mozilla/native-messaging-hosts")
            .join(format!("{HOST_NAME}.json")),
    }
}

fn manifest_json(host_path: &Path, kind: BrowserKind) -> serde_json::Value {
    let mut value = serde_json::json!({
        "name": HOST_NAME,
        "description": "Aether Downloader native messaging bridge",
        "path": host_path.to_string_lossy(),
        "type": "stdio",
    });
    match kind {
        BrowserKind::Chromium => {
            value["allowed_origins"] = serde_json::json!([
                format!("chrome-extension://{CHROME_EXTENSION_ID}/")
            ]);
        }
        BrowserKind::Firefox => {
            value["allowed_extensions"] = serde_json::json!([FIREFOX_EXTENSION_ID]);
        }
    }
    value
}

#[cfg(windows)]
fn register_windows_host(key_path: &str, manifest_path: &Path) -> std::io::Result<()> {
    let full_key = format!(r"HKCU\{key_path}\{HOST_NAME}");
    let output = std::process::Command::new("reg")
        .args(["add", &full_key, "/ve", "/t", "REG_SZ", "/d"])
        .arg(manifest_path.to_string_lossy().as_ref())
        .args(["/f"])
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "reg add failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(())
}

#[cfg(not(windows))]
fn register_windows_host(_key_path: &str, _manifest_path: &Path) -> std::io::Result<()> {
    Ok(())
}

pub fn install_browser_integration() -> anyhow::Result<BrowserInstallReport> {
    let host_path = native_host_executable();
    let chromium_manifest = host_manifest_path(&host_path, BrowserKind::Chromium);
    let firefox_manifest = host_manifest_path(&host_path, BrowserKind::Firefox);

    let mut installed = Vec::new();
    for target in CHROMIUM_TARGETS.iter().chain(std::iter::once(&FIREFOX_TARGET)) {
        let manifest_path = match target.kind {
            BrowserKind::Chromium => chromium_manifest.clone(),
            BrowserKind::Firefox => firefox_manifest.clone(),
        };
        if let Some(parent) = manifest_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = manifest_json(&host_path, target.kind);
        let content = serde_json::to_string_pretty(&json)?;
        std::fs::write(&manifest_path, &content)?;

        // On Linux and macOS, browser-specific directories need the same manifest.
        if !cfg!(windows) && !cfg!(target_os = "macos") && target.kind == BrowserKind::Chromium {
            if let Some(config) = dirs::config_dir() {
                let specific = config
                    .join(target.dirs[0])
                    .join("NativeMessagingHosts")
                    .join(format!("{HOST_NAME}.json"));
                if specific != manifest_path {
                    if let Some(parent) = specific.parent() {
                        if let Err(e) = std::fs::create_dir_all(parent) {
                            tracing::debug!("skip {}: {e}", specific.display());
                        } else {
                            let _ = std::fs::write(&specific, &content);
                        }
                    }
                }
            }
        } else if cfg!(target_os = "macos") {
            if let Some(support) = dirs::home_dir().map(|h| h.join("Library/Application Support")) {
                let specific = support
                    .join(target.dirs[1])
                    .join("NativeMessagingHosts")
                    .join(format!("{HOST_NAME}.json"));
                if let Some(parent) = specific.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        tracing::debug!("skip {}: {e}", specific.display());
                    } else {
                        let _ = std::fs::write(&specific, &content);
                    }
                }
            }
        }

        if let Some(key) = target.windows_key {
            if cfg!(windows) {
                register_windows_host(key, &manifest_path)?;
            }
        }
        installed.push(target.name.to_string());
    }

    Ok(BrowserInstallReport {
        native_host_path: host_path,
        manifest_path: chromium_manifest,
        installed_browsers: installed,
        chromium_extension_id: CHROME_EXTENSION_ID.to_string(),
        firefox_extension_id: FIREFOX_EXTENSION_ID.to_string(),
    })
}
