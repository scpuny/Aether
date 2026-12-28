use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

// Tauri 2 exposes resource_dir() on PathResolver via Manager::path().

pub const HOST_NAME: &str = "com.aether.downloader";
pub const CHROME_EXTENSION_ID: &str = "gejbmiiojgaomohidenfmichblbcgaak";
pub const FIREFOX_EXTENSION_ID: &str = "aether-downloader@xhmes.com";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserInstallReport {
    pub native_host_path: PathBuf,
    pub manifest_path: PathBuf,
    pub extension_dir: PathBuf,
    pub extension_installed: bool,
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

fn app_support_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("aether")
}

fn native_host_file_name() -> &'static str {
    if cfg!(windows) {
        "aether-native-host.exe"
    } else {
        "aether-native-host"
    }
}

/// Resolve an absolute, executable path to the native messaging host.
///
/// Chromium refuses relative paths in NativeMessagingHosts manifests, so the
/// resolved binary must always be canonicalized before being written out.
fn native_host_executable(app: Option<&AppHandle>) -> anyhow::Result<PathBuf> {
    if let Ok(custom) = std::env::var("AETHER_NATIVE_HOST") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Ok(p.canonicalize().unwrap_or(p));
        }
    }

    let file_name = native_host_file_name();
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            // Packaged sidecar or sibling binary in target/{debug,release}.
            candidates.push(parent.join(file_name));
            // macOS app bundle: executable in Contents/MacOS, resources in Contents/Resources.
            candidates.push(parent.join("Resources").join(file_name));
            for ancestor in parent.ancestors().take(5) {
                for profile in ["debug", "release"] {
                    candidates.push(ancestor.join("target").join(profile).join(file_name));
                }
            }
        }
    }
    if let Some(res) = app.and_then(|a| a.path().resource_dir().ok()) {
        candidates.push(res.join(file_name));
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for profile in ["debug", "release"] {
        candidates.push(
            manifest_dir
                .join("../../target")
                .join(profile)
                .join(file_name),
        );
    }

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate.canonicalize().unwrap_or(candidate));
        }
    }
    bail!(
        "未找到 {} 可执行文件：请先执行 cargo build -p aether-native-host（正式安装包应包含该 sidecar）",
        file_name
    )
}

fn extension_source_dir(app: Option<&AppHandle>) -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("AETHER_EXTENSION_DIR") {
        let p = PathBuf::from(custom);
        if p.join("manifest.json").is_file() {
            return Some(p);
        }
    }
    if let Some(res) = app.and_then(|a| a.path().resource_dir().ok()) {
        let p = res.join("browser-extension");
        if p.join("manifest.json").is_file() {
            return Some(p);
        }
    }
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extensions/browser");
    if dev.join("manifest.json").is_file() {
        return Some(dev);
    }
    None
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".DS_Store" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)
                .with_context(|| format!("复制扩展文件失败：{}", from.display()))?;
        }
    }
    Ok(())
}

/// Best-effort detection of whether the unpacked extension is installed in any
/// local Chromium / Firefox profile. Never fails the install flow.
pub fn detect_extension_installed() -> bool {
    if let Some(support) = dirs::home_dir().map(|h| h.join("Library/Application Support")) {
        for rel in [
            "Google/Chrome",
            "Chromium",
            "Microsoft Edge",
            "BraveSoftware/Brave-Browser",
            "Vivaldi",
        ] {
            let root = support.join(rel);
            let Ok(profiles) = std::fs::read_dir(&root) else {
                continue;
            };
            for profile in profiles.flatten() {
                let name = profile.file_name().to_string_lossy().to_string();
                if name != "Default" && !name.starts_with("Profile ") {
                    continue;
                }
                let prefs = profile.path().join("Secure Preferences");
                let Ok(text) = std::fs::read_to_string(prefs) else {
                    continue;
                };
                if text.contains(CHROME_EXTENSION_ID) {
                    return true;
                }
            }
        }
        let ff = support.join("Mozilla/Firefox/Profiles");
        if let Ok(profiles) = std::fs::read_dir(ff) {
            for profile in profiles.flatten() {
                if let Ok(text) = std::fs::read_to_string(profile.path().join("extensions.json")) {
                    if text.contains(FIREFOX_EXTENSION_ID) {
                        return true;
                    }
                }
            }
        }
    }
    if let Some(config) = dirs::config_dir() {
        for dir in [
            "google-chrome",
            "chromium",
            "microsoft-edge",
            "BraveSoftware/Brave-Browser",
            "vivaldi",
        ] {
            let root = config.join(dir);
            let Ok(profiles) = std::fs::read_dir(&root) else {
                continue;
            };
            for profile in profiles.flatten() {
                let name = profile.file_name().to_string_lossy().to_string();
                if name != "Default" && !name.starts_with("Profile ") {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(profile.path().join("Secure Preferences"))
                {
                    if text.contains(CHROME_EXTENSION_ID) {
                        return true;
                    }
                }
            }
        }
        let ff = dirs::home_dir()
            .map(|h| h.join(".mozilla/firefox"))
            .unwrap_or_default();
        if let Ok(profiles) = std::fs::read_dir(ff) {
            for profile in profiles.flatten() {
                if let Ok(text) = std::fs::read_to_string(profile.path().join("extensions.json")) {
                    if text.contains(FIREFOX_EXTENSION_ID) {
                        return true;
                    }
                }
            }
        }
    }
    false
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
        BrowserKind::Chromium => base
            .join("google-chrome/NativeMessagingHosts")
            .join(format!("{HOST_NAME}.json")),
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
            value["allowed_origins"] =
                serde_json::json!([format!("chrome-extension://{CHROME_EXTENSION_ID}/")]);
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

pub fn install_browser_integration(app: Option<&AppHandle>) -> anyhow::Result<BrowserInstallReport> {
    let host_path = native_host_executable(app)?;
    let chromium_manifest = host_manifest_path(&host_path, BrowserKind::Chromium);
    let firefox_manifest = host_manifest_path(&host_path, BrowserKind::Firefox);

    // Copy the extension to a stable, user-writable directory so the loaded
    // unpacked extension never breaks when the app is updated or moved.
    let extension_dir = app_support_dir().join("browser-extension");
    if let Some(source) = extension_source_dir(app) {
        copy_dir_recursive(&source, &extension_dir)?;
    } else if !extension_dir.join("manifest.json").is_file() {
        return Err(anyhow!(
            "未找到浏览器扩展目录 extensions/browser，请确认安装包完整"
        ));
    }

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
        extension_dir,
        extension_installed: detect_extension_installed(),
        installed_browsers: installed,
        chromium_extension_id: CHROME_EXTENSION_ID.to_string(),
        firefox_extension_id: FIREFOX_EXTENSION_ID.to_string(),
    })
}

/// Open the browser's extension management page so the user can load the
/// unpacked extension directly from the settings card.
pub fn open_browser_extensions() -> anyhow::Result<()> {
    let url = "chrome://extensions";
    #[cfg(target_os = "macos")]
    let result = {
        let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
        if Path::new(chrome).exists() {
            // LaunchServices (`open -a ... chrome://...`) rejects chrome:// URLs;
            // invoking the Chrome binary forwards the URL to the running session.
            std::process::Command::new(chrome).arg(url).spawn()
        } else {
            std::process::Command::new("open").arg(url).spawn()
        }
    };
    #[cfg(target_os = "linux")]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    result.map(|_| ()).map_err(|e| anyhow!(e))
}
