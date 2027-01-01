use crate::browser::{
    install_browser_integration as setup_browser_integration, open_browser_extensions,
    BrowserInstallReport,
};
use crate::ipc::IpcInfo;
use crate::updater::{self, UpdateCheck, UpdateInfo};
use aether_core::{
    DownloadTask, Engine, EngineSettings, NewTaskRequest, ProbeResult,
};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, State, Window};

pub struct AppState {
    pub engine: Engine,
    pub ipc: IpcInfo,
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub data_dir: String,
    pub ipc: IpcInfo,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub fn list_tasks(state: State<'_, AppState>) -> Result<Vec<DownloadTask>, String> {
    state.engine.list_tasks().map_err(err)
}

#[tauri::command]
pub async fn add_task(
    state: State<'_, AppState>,
    req: NewTaskRequest,
) -> Result<DownloadTask, String> {
    state.engine.add_task(req).await.map_err(err)
}

#[tauri::command]
pub async fn probe_url(url: String, referrer: Option<String>) -> Result<ProbeResult, String> {
    aether_core::protocol::probe_with_options(&url, referrer.as_deref(), None)
        .await
        .map_err(err)
}

#[tauri::command]
pub fn pause_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.engine.pause_task(&id).map_err(err)
}

#[tauri::command]
pub fn resume_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.engine.resume_task(&id).map_err(err)
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.engine.cancel_task(&id).map_err(err)
}

#[tauri::command]
pub fn retry_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.engine.retry_task(&id).map_err(err)
}

#[tauri::command]
pub fn remove_task(
    state: State<'_, AppState>,
    id: String,
    delete_file: Option<bool>,
) -> Result<(), String> {
    state.engine.remove_task(&id, delete_file.unwrap_or(false)).map_err(err)
}

#[tauri::command]
pub fn pause_all(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.pause_all().map_err(err)
}

#[tauri::command]
pub fn resume_all(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.resume_all().map_err(err)
}

#[tauri::command]
pub fn clear_completed(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.clear_completed().map_err(err)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> EngineSettings {
    state.engine.settings()
}

#[tauri::command]
pub fn update_settings(
    state: State<'_, AppState>,
    settings: EngineSettings,
) -> Result<EngineSettings, String> {
    state.engine.update_settings(settings).map_err(err)
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        data_dir: state.data_dir.to_string_lossy().to_string(),
        ipc: state.ipc.clone(),
    }
}

#[tauri::command]
pub fn install_browser_integration(app: tauri::AppHandle) -> Result<BrowserInstallReport, String> {
    setup_browser_integration(Some(&app)).map_err(err)
}

#[tauri::command]
pub fn get_browser_integration_status() -> Result<bool, String> {
    Ok(crate::browser::detect_extension_installed())
}

#[tauri::command]
pub fn open_browser_extensions_page() -> Result<(), String> {
    open_browser_extensions().map_err(err)
}

#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let result = std::process::Command::new("xdg-open").arg(&path).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(&path).spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(&path)
        .spawn();
    result.map(|_| ()).map_err(err)
}

#[tauri::command]
pub fn show_in_folder(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    let target = p.parent().unwrap_or(p);
    #[cfg(target_os = "linux")]
    let result = std::process::Command::new("xdg-open").arg(target).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(target).spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("explorer")
        .arg("/select,")
        .arg(&path)
        .spawn();
    result.map(|_| ()).map_err(err)
}

/// Open the OS native folder picker. Returns `None` when the user cancels.
#[tauri::command]
pub async fn pick_directory(current: Option<String>) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || pick_directory_blocking(current))
        .await
        .map_err(err)?
}

#[cfg(target_os = "linux")]
fn soft_gl(cmd: &mut std::process::Command) {
    // Without /dev/dri (Mesa llvmpipe), GTK's GL compositing can hang file chooser
    // dialogs; force software GL just like the WebView startup fallback does.
    if !std::path::Path::new("/dev/dri").exists() {
        cmd.env("LIBGL_ALWAYS_SOFTWARE", "1");
    }
}

fn pick_directory_blocking(current: Option<String>) -> Result<Option<String>, String> {
    let initial = current
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && std::path::Path::new(s).is_dir());

    #[cfg(target_os = "linux")]
    {
        let mut zenity = std::process::Command::new("zenity");
        soft_gl(&mut zenity);
        zenity
            .args(["--file-selection", "--directory", "--title=选择下载目录"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if let Some(dir) = initial {
            zenity.arg(format!("--filename={dir}"));
        }
        match zenity.output() {
            Ok(out) if out.status.success() => {
                let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
                return Ok(if chosen.is_empty() { None } else { Some(chosen) });
            }
            Ok(out) if out.status.code() == Some(1) => return Ok(None),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(e)),
        }

        let mut kdialog = std::process::Command::new("kdialog");
        soft_gl(&mut kdialog);
        kdialog.arg("--getexistingdirectory");
        if let Some(dir) = initial {
            kdialog.arg(dir);
        } else {
            kdialog.arg(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
        }
        match kdialog.output() {
            Ok(out) if out.status.success() => {
                let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
                return Ok(if chosen.is_empty() { None } else { Some(chosen) });
            }
            Ok(out) if out.status.code() == Some(1) => return Ok(None),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(e)),
        }

        let mut yad = std::process::Command::new("yad");
        soft_gl(&mut yad);
        yad.args(["--file-selection", "--directory", "--title=选择下载目录"]);
        if let Some(dir) = initial {
            yad.arg(format!("--filename={dir}"));
        }
        let out = yad.output().map_err(err)?;
        if out.status.success() {
            let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok(if chosen.is_empty() { None } else { Some(chosen) });
        }
        return Ok(None);
    }

    #[cfg(target_os = "macos")]
    {
        let script = match initial {
            Some(dir) => {
                let escaped = dir.replace('\\', "\\\\").replace('"', "\\\"");
                format!(
                    "POSIX path of (choose folder with prompt \"选择下载目录\" default location POSIX file \"{escaped}\")"
                )
            }
            None => "POSIX path of (choose folder with prompt \"选择下载目录\")".to_string(),
        };
        let out = std::process::Command::new("osascript")
            .args(["-e", &script])
            .output()
            .map_err(err)?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.contains("User canceled") || stderr.contains("Cancel") {
                return Ok(None);
            }
            return Err(format!("osascript: {}", stderr.trim()));
        }
        let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if chosen.is_empty() { None } else { Some(chosen) });
    }

    #[cfg(windows)]
    {
        let initial_expr = match initial {
            Some(dir) => format!("'{}'", dir.replace('\'', "''")),
            None => "$env:USERPROFILE".to_string(),
        };
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $d.Description = '选择下载目录'; \
             $d.SelectedPath = {initial_expr}; \
             if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $d.SelectedPath }}"
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(err)?;
        if !out.status.success() {
            return Err(format!(
                "powershell: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if chosen.is_empty() { None } else { Some(chosen) });
    }

    #[allow(unreachable_code)]
    Ok(None)
}

/// 检查 GitHub Releases 上的新版本（官方签名清单优先，API + SHA-256 回退）。
#[tauri::command]
pub async fn check_for_updates() -> UpdateCheck {
    updater::check_for_updates().await
}

/// 下载并校验更新包，然后调用平台安装器；成功时应用会重启或退出。
#[tauri::command]
pub async fn install_update(app: AppHandle, info: UpdateInfo) -> Result<(), String> {
    updater::install_update(&app, &info).await
}

/// Window controls for the custom titlebar. Returns the maximized state so the
/// UI can keep its restore/maximize icon in sync.
#[tauri::command]
pub fn window_action(action: String, window: Window) -> Result<bool, String> {
    match action.as_str() {
        "minimize" => window.minimize().map_err(err)?,
        "toggle_maximize" => {
            if window.is_maximized().map_err(err)? {
                window.unmaximize().map_err(err)?;
            } else {
                window.maximize().map_err(err)?;
            }
        }
        "close" => window.close().map_err(err)?,
        _ => return Err(format!("unknown window action: {action}")),
    }
    Ok(window.is_maximized().unwrap_or(false))
}
