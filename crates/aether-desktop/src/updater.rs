//! 双通道 OTA 更新：
//! 1. 官方通道：读取 GitHub Release 的 `latest.json`，由 tauri-plugin-updater 使用
//!    minisign 公钥验签并安装（签名绑定版本号）。
//! 2. 回退通道：当发布尚未提供签名清单时，读取 GitHub Releases API，按平台/架构挑选
//!    现有安装包，使用 Release 资产自带的 SHA-256 摘要校验后调用系统安装器。
//!
//! 两个通道都只从 `scpuny/Aether` 的 GitHub 发布获取数据，不引入第三方更新服务。

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;
use tokio::io::AsyncWriteExt;

const GITHUB_API_LATEST: &str =
    "https://api.github.com/repos/scpuny/Aether/releases/latest";
const LATEST_JSON_URL: &str =
    "https://github.com/scpuny/Aether/releases/latest/download/latest.json";
const USER_AGENT: &str = "Aether-Updater/1.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub asset_name: String,
    pub size: Option<u64>,
    /// 回退通道使用的 GitHub 资产 SHA-256（65 字符十六进制）
    pub sha256: Option<String>,
    /// 官方通道使用的 minisign 签名（base64）
    pub signature: Option<String>,
    pub download_url: String,
    /// "official" 或 "github"
    pub channel: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheck {
    pub update: Option<UpdateInfo>,
    pub checked_at: String,
    /// 非空表示签名清单不可用、已降级到校验摘要通道，或检查失败
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateProgress {
    pub stage: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<u8>,
}

#[derive(Debug, Deserialize)]
struct StaticManifest {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    pub_date: Option<String>,
    platforms: HashMap<String, StaticPlatform>,
}

#[derive(Debug, Deserialize)]
struct StaticPlatform {
    signature: String,
    url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
pub struct GithubAsset {
    name: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    digest: Option<String>,
    browser_download_url: String,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// 解析 semantic version 的前三段数字，忽略 `v` 前缀与预发布后缀。
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches('v');
    let core = s.split(['-', '+']).next().unwrap_or(s);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_version(remote), parse_version(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// Tauri updater 使用的平台键：`{os}-{arch}`，其中 macOS 记为 `darwin`。
pub fn updater_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-aarch64",
        ("macos", "x86_64") => "darwin-x86_64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        _ => "",
    }
}

/// 按当前系统与架构从 GitHub Release 资产中挑选首选安装包。
pub fn preferred_asset<'a>(assets: &'a [GithubAsset], version: &str) -> Option<&'a GithubAsset> {
    let ver = version.trim_start_matches('v');
    let candidates: Vec<String> = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => vec![format!("Aether_{ver}_aarch64.dmg")],
        ("macos", "x86_64") => vec![format!("Aether_{ver}_x64.dmg")],
        ("windows", "x86_64") => vec![
            format!("Aether_{ver}_x64-setup.exe"),
            format!("Aether_{ver}_x64_en-US.msi"),
        ],
        ("windows", "aarch64") => vec![format!("Aether_{ver}_arm64-setup.exe")],
        ("linux", "x86_64") => vec![
            format!("Aether_{ver}_amd64.AppImage"),
            format!("Aether_{ver}_amd64.deb"),
            format!("Aether-{ver}-1.x86_64.rpm"),
        ],
        ("linux", "aarch64") => vec![
            format!("Aether_{ver}_aarch64.AppImage"),
            format!("Aether_{ver}_arm64.deb"),
            format!("Aether-{ver}-1.aarch64.rpm"),
        ],
        _ => vec![],
    };
    for name in candidates {
        if let Some(asset) = assets.iter().find(|a| a.name == name) {
            return Some(asset);
        }
    }
    None
}

/// 允许开发/测试环境通过环境变量指向自定义更新清单；默认值固定为 GitHub Release。
fn manifest_url() -> String {
    std::env::var("AETHER_UPDATE_MANIFEST_URL")
        .ok()
        .filter(|s| s.starts_with("https://") || (cfg!(debug_assertions) && s.starts_with("http://")))
        .unwrap_or_else(|| LATEST_JSON_URL.to_string())
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(err)
}

async fn check_official(current: &str) -> Result<Option<UpdateInfo>, String> {
    let client = http_client()?;
    let resp = client.get(manifest_url()).send().await.map_err(err)?;
    if !resp.status().is_success() {
        return Err(format!("latest.json 返回 HTTP {}", resp.status()));
    }
    let manifest: StaticManifest = resp.json().await.map_err(err)?;
    if !is_newer(&manifest.version, current) {
        return Ok(None);
    }
    let target = updater_target();
    let platform = manifest
        .platforms
        .get(target)
        .ok_or_else(|| format!("更新清单缺少当前平台条目：{target}"))?;
    let asset_name = platform
        .url
        .rsplit('/')
        .next()
        .unwrap_or("update")
        .to_string();
    Ok(Some(UpdateInfo {
        version: manifest.version,
        current_version: current.to_string(),
        notes: manifest.notes.unwrap_or_default(),
        published_at: manifest.pub_date,
        asset_name,
        size: None,
        sha256: None,
        signature: Some(platform.signature.clone()),
        download_url: platform.url.clone(),
        channel: "official".to_string(),
    }))
}

async fn check_github_api(current: &str) -> Result<Option<UpdateInfo>, String> {
    let client = http_client()?;
    let resp = client
        .get(GITHUB_API_LATEST)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?;
    if !resp.status().is_success() {
        return Err(format!("GitHub Releases API 返回 HTTP {}", resp.status()));
    }
    let release: GithubRelease = resp.json().await.map_err(err)?;
    if !is_newer(&release.tag_name, current) {
        return Ok(None);
    }
    let asset = preferred_asset(&release.assets, &release.tag_name)
        .ok_or_else(|| format!("Release {} 中没有匹配当前平台的安装包", release.tag_name))?;
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_string);
    Ok(Some(UpdateInfo {
        version: release.tag_name.trim_start_matches('v').to_string(),
        current_version: current.to_string(),
        notes: release.body.unwrap_or_default(),
        published_at: release.published_at,
        asset_name: asset.name.clone(),
        size: asset.size,
        sha256,
        signature: None,
        download_url: asset.browser_download_url.clone(),
        channel: "github".to_string(),
    }))
}

pub async fn check_for_updates() -> UpdateCheck {
    let current = env!("CARGO_PKG_VERSION").to_string();
    match check_official(&current).await {
        Ok(update) => UpdateCheck {
            update,
            checked_at: Utc::now().to_rfc3339(),
            warning: None,
        },
        Err(official_err) => {
            tracing::info!(
                "official updater channel unavailable: {official_err}; falling back to GitHub Releases API"
            );
            match check_github_api(&current).await {
                Ok(update) => UpdateCheck {
                    update,
                    checked_at: Utc::now().to_rfc3339(),
                    warning: Some(format!("签名清单暂不可用（{official_err}），已切换至 GitHub SHA-256 校验通道")),
                },
                Err(api_err) => UpdateCheck {
                    update: None,
                    checked_at: Utc::now().to_rfc3339(),
                    warning: Some(format!("检查更新失败：{official_err}；回退通道：{api_err}")),
                },
            }
        }
    }
}

fn emit_progress(app: &AppHandle, stage: &str, downloaded: u64, total: Option<u64>) {
    let percent = total.map(|t| {
        if t == 0 {
            100
        } else {
            ((downloaded as f64 / t as f64) * 100.0).min(100.0) as u8
        }
    });
    let _ = app.emit(
        "update-progress",
        UpdateProgress {
            stage: stage.to_string(),
            downloaded,
            total,
            percent,
        },
    );
}

pub async fn install_update(app: &AppHandle, info: &UpdateInfo) -> Result<(), String> {
    if info.channel == "official" {
        emit_progress(app, "checking", 0, None);
        let mut builder = app.updater_builder();
        if let Ok(url) = std::env::var("AETHER_UPDATE_MANIFEST_URL") {
            let parsed = url::Url::parse(&url).map_err(err)?;
            builder = builder.endpoints(vec![parsed]).map_err(err)?;
        }
        let update = builder
            .build()
            .map_err(err)?
            .check()
            .await
            .map_err(err)?
            .ok_or_else(|| "当前已是最新版本".to_string())?;
        let downloaded = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let emit_handle = app.clone();
        let download_counter = downloaded.clone();
        let finish_handle = app.clone();
        update
            .download_and_install(
                |chunk, total| {
                    let n = download_counter
                        .fetch_add(chunk as u64, std::sync::atomic::Ordering::Relaxed)
                        + chunk as u64;
                    emit_progress(&emit_handle, "downloading", n, total);
                },
                move || {
                    emit_progress(
                        &finish_handle,
                        "installing",
                        downloaded.load(std::sync::atomic::Ordering::Relaxed),
                        None,
                    );
                },
            )
            .await
            .map_err(err)?;
        app.restart();
    }

    // 回退通道：下载 Release 资产 → 校验 SHA-256 → 平台安装
    let expected = info
        .sha256
        .as_deref()
        .ok_or_else(|| "该发布资产缺少 SHA-256 摘要，已拒绝安装".to_string())?;
    let dir = std::env::temp_dir().join("aether-updates");
    std::fs::create_dir_all(&dir).map_err(err)?;
    let file_path = dir.join(&info.asset_name);

    let client = http_client()?;
    let mut resp = client
        .get(&info.download_url)
        .send()
        .await
        .map_err(err)?
        .error_for_status()
        .map_err(err)?;
    let total = resp.content_length().or(info.size);
    let mut file = tokio::fs::File::create(&file_path).await.map_err(err)?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(err)? {
        file.write_all(&chunk).await.map_err(err)?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        emit_progress(app, "downloading", downloaded, total);
    }
    file.flush().await.map_err(err)?;
    drop(file);

    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = std::fs::remove_file(&file_path);
        return Err(format!(
            "SHA-256 校验失败：期望 {expected}，实际 {actual}，已删除临时文件"
        ));
    }
    emit_progress(app, "installing", downloaded, total);
    install_verified_asset(app, &file_path, &info.asset_name)?;
    emit_progress(app, "done", downloaded, total);
    Ok(())
}

/// 校验通过后按平台安装；成功时本函数不会返回（启动新版本后退出当前进程）。
fn install_verified_asset(app: &AppHandle, path: &Path, name: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if name.ends_with(".dmg") {
            let out = Command::new("hdiutil")
                .args(["attach", "-nobrowse", "-noautoopen"])
                .arg(path)
                .output()
                .map_err(err)?;
            if !out.status.success() {
                return Err(format!("挂载 DMG 失败：{}", String::from_utf8_lossy(&out.stderr)));
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            let mount = stdout
                .lines()
                .rev()
                .find_map(|line| {
                    let idx = line.find("mounted at ")?;
                    Some(line[idx + "mounted at ".len()..].trim().to_string())
                })
                .ok_or_else(|| "无法解析 DMG 挂载点".to_string())?;
            let src = Path::new(&mount).join("Aether.app");
            if !src.exists() {
                let _ = Command::new("hdiutil").args(["detach", &mount]).output();
                return Err("DMG 中未找到 Aether.app".to_string());
            }
            let target = macos_install_target()?;
            let backup = std::env::temp_dir().join(format!(
                "aether-updates/Aether.app.backup-{}",
                Utc::now().timestamp()
            ));
            if target.exists() {
                if backup.exists() {
                    let _ = std::fs::remove_dir_all(&backup);
                }
                std::fs::rename(&target, &backup).map_err(err)?;
            }
            let out = Command::new("ditto").arg(&src).arg(&target).output().map_err(err)?;
            if !out.status.success() {
                if target.exists() {
                    let _ = std::fs::remove_dir_all(&target);
                }
                if backup.exists() {
                    let _ = std::fs::rename(&backup, &target);
                }
                let _ = Command::new("hdiutil").args(["detach", &mount]).output();
                return Err(format!("替换应用失败：{}", String::from_utf8_lossy(&out.stderr)));
            }
            let _ = Command::new("hdiutil").args(["detach", &mount]).output();
            let exe = target.join("Contents/MacOS/aether-desktop");
            Command::new(exe).spawn().map_err(err)?;
            app.exit(0);
            return Ok(());
        }
    }

    #[cfg(target_os = "linux")]
    {
        if name.ends_with(".AppImage") {
            let target = std::env::var("APPIMAGE")
                .ok()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .or_else(|| std::env::current_exe().ok())
                .ok_or_else(|| "无法确定当前 AppImage 路径".to_string())?;
            let staged = target.with_extension("AppImage.new");
            std::fs::copy(path, &staged).map_err(err)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
                    .map_err(err)?;
            }
            std::fs::rename(&staged, &target).map_err(err)?;
            Command::new(&target).spawn().map_err(err)?;
            app.exit(0);
            return Ok(());
        }
        if name.ends_with(".deb") || name.ends_with(".rpm") {
            let (program, args) = if name.ends_with(".deb") {
                ("pkexec", vec!["dpkg".to_string(), "-i".to_string()])
            } else {
                ("pkexec", vec!["rpm".to_string(), "-Uvh".to_string()])
            };
            Command::new(program)
                .args(args)
                .arg(path)
                .spawn()
                .map_err(err)?;
            app.exit(0);
            return Ok(());
        }
    }

    #[cfg(windows)]
    {
        let path_str = path.to_string_lossy().to_string();
        if name.ends_with(".msi") {
            Command::new("msiexec")
                .args(["/i", &path_str, "/qn", "/norestart"])
                .spawn()
                .map_err(err)?;
        } else {
            Command::new(path).args(["/S"]).spawn().map_err(err)?;
        }
        app.exit(0);
        return Ok(());
    }

    Err(format!(
        "当前平台暂不支持自动安装 {name}，请手动打开下载文件：{}",
        path.display()
    ))
}

#[cfg(target_os = "macos")]
fn macos_install_target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(err)?;
    if let Some(idx) = exe.components().position(|c| c.as_os_str() == "Aether.app") {
        let bundle: PathBuf = exe.components().take(idx + 1).collect();
        if bundle
            .parent()
            .map(|p| !p.metadata().map(|m| m.permissions().readonly()).unwrap_or(true))
            .unwrap_or(false)
        {
            return Ok(bundle);
        }
    }
    let applications = PathBuf::from("/Applications");
    if !applications
        .metadata()
        .map(|m| m.permissions().readonly())
        .unwrap_or(true)
    {
        return Ok(applications.join("Aether.app"));
    }
    Err("没有写入 /Applications 的权限，请手动打开已下载的 DMG 完成更新".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert_eq!(parse_version("v1.0.9"), Some((1, 0, 9)));
        assert_eq!(parse_version("0.1.0"), Some((0, 1, 0)));
        assert!(is_newer("v1.0.9", "0.1.0"));
        assert!(is_newer("1.0.10", "v1.0.9"));
        assert!(!is_newer("v1.0.9", "1.0.9"));
        assert!(!is_newer("v1.0.8", "1.0.9"));
        assert!(!is_newer("invalid", "1.0.0"));
    }

    #[test]
    fn asset_selection() {
        let assets = vec![
            GithubAsset {
                name: "Aether_1.0.9_aarch64.dmg".into(),
                size: Some(100),
                digest: Some("sha256:abc".into()),
                browser_download_url: "https://example.com/aarch64.dmg".into(),
            },
            GithubAsset {
                name: "Aether_1.0.9_x64.dmg".into(),
                size: Some(100),
                digest: None,
                browser_download_url: "https://example.com/x64.dmg".into(),
            },
            GithubAsset {
                name: "Aether_1.0.9_amd64.AppImage".into(),
                size: Some(100),
                digest: None,
                browser_download_url: "https://example.com/amd64.AppImage".into(),
            },
        ];
        let picked = preferred_asset(&assets, "v1.0.9").unwrap();
        let expected = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => "Aether_1.0.9_aarch64.dmg",
            ("macos", "x86_64") => "Aether_1.0.9_x64.dmg",
            ("linux", "x86_64") => "Aether_1.0.9_amd64.AppImage",
            _ => return,
        };
        assert_eq!(picked.name, expected);
    }

    #[test]
    fn target_key_format() {
        let key = updater_target();
        assert!(key.is_empty() || key.contains('-'));
    }

    /// 验证内置公钥与签名链路（含版本绑定），防止轮换密钥后忘记同步公钥。
    #[test]
    fn minisign_signature_and_version_binding() {
        use base64::Engine;
        use minisign_verify::{PublicKey, Signature};

        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let pubkey = conf["plugins"]["updater"]["pubkey"].as_str().unwrap();
        let sig_b64 = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUYmdTSUE1a0Q2NlpVdWZHMXlwVTVKRFJBTHM1Q2VlZlh6OWdHYlREMG4yVjNzeGlqMDFUSENkbkxXdFRlUk1YdTg2NmJQWkpKSGdZdmhrekIzOXhvWXJuTFR0a2RaQmd3PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NDU3NTI4CWZpbGU6b3RhLWZpeHR1cmUuYmluCXZlcnNpb246MS4wLjEwCmoyWDNaRm42cUNnL0F4a1dJbTYzSzN3YWxzS0lDVFpDVGZsNHBoVUFWM2dYTU5yaHJ2TTR4MXYvQ0VHdTdHV2haT0dMUEFjdVFDZmRNdzYzd2hHOERBPT0K";

        // tauri.conf.json 的 pubkey 与 CLI 输出的 Public signature 都是整份
        // 密钥/签名文件的 base64；解码后直接交给 minisign-verify 解析。
        let decode_file = |s: &str| {
            String::from_utf8(
                base64::engine::general_purpose::STANDARD.decode(s.trim()).unwrap(),
            )
            .unwrap()
        };
        let public_key = PublicKey::decode(&decode_file(pubkey)).unwrap();
        let signature = Signature::decode(&decode_file(sig_b64)).unwrap();
        public_key.verify(b"ota-test-payload", &signature, true).unwrap();
        assert!(signature.trusted_comment().contains("version:1.0.10"));
        assert!(public_key.verify(b"tampered", &signature, true).is_err());
    }
}
