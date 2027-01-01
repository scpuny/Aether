pub mod browser;
pub mod commands;
pub mod ipc;
pub mod updater;

use aether_core::Engine;
use commands::AppState;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WindowEvent};
use tracing_subscriber::EnvFilter;

#[cfg(target_os = "macos")]
fn apply_live_resize_policy(view: &objc2_app_kit::NSView) -> usize {
    use objc2_app_kit::NSViewLayerContentsRedrawPolicy;
    // AppKit's default OnSetNeedsDisplay stretches the cached layer during
    // zoom() frame animation, then WKWebView repaints a beat later — making the
    // native frame appear to grow before its content. DuringViewResize repaints
    // every resize frame so the WebView tracks the window frame together.
    view.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::DuringViewResize);
    let mut count = 1;
    for sub in view.subviews().iter() {
        count += apply_live_resize_policy(&sub);
    }
    count
}

pub fn run() -> anyhow::Result<()> {
    // WebKitGTK 2.52+ defaults to DMA-BUF/GL composition. On X11 hosts without
    // /dev/dri (llvmpipe software rendering) this leaves the WebView blank.
    #[cfg(target_os = "linux")]
    if !std::path::Path::new("/dev/dri").exists() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("aether_core=info,aether_desktop=info,warn")),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    let data_dir = dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("aether");
    std::fs::create_dir_all(&data_dir)?;

    if args.iter().any(|a| a == "--install-browser-integration") {
        let report = browser::install_browser_integration(None)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if args.iter().any(|a| a == "--ipc-info") {
        let content = std::fs::read_to_string(data_dir.join("ipc.json"))?;
        println!("{content}");
        return Ok(());
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _rt_guard = rt.enter();

    let engine = Engine::new(&data_dir)?;
    let (ipc, _ipc_handle) = rt.block_on(ipc::start_ipc(engine.clone()))?;
    let ipc_path = data_dir.join("ipc.json");
    let ipc_json = serde_json::to_vec_pretty(&ipc)?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&ipc_path)?;
        file.write_all(&ipc_json)?;
    }
    #[cfg(not(unix))]
    std::fs::write(&ipc_path, ipc_json)?;
    engine.start();

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            engine: engine.clone(),
            ipc: ipc.clone(),
            data_dir: data_dir.clone(),
        })
        .setup(move |app| {
            // macOS uses a native Overlay titlebar: this gives us AppKit's smooth
            // zoom() maximize animation and the standard rounded corners / hairline
            // border (matching native apps such as WeChat), while our custom
            // titlebar content still fills the transparent overlay area.
            // Other platforms keep the frameless custom titlebar.
            #[cfg(target_os = "macos")]
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("Aether · 全能下载")
            .inner_size(1200.0, 790.0)
            .min_inner_size(880.0, 580.0)
            .center()
            .resizable(true)
            .decorations(true)
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .transparent(false)
            .shadow(true)
            .build()?;

            // Prevent the native green traffic light from entering macOS full
            // screen (Spaces transition), which is inconsistent with double-click
            // titlebar maximization and can leave the old window frame visible
            // during the transition. Without FullScreenPrimary, AppKit's green
            // button performs the same smooth zoom() maximize/restore as
            // double-clicking the titlebar.
            #[cfg(target_os = "macos")]
            {
                use objc2_app_kit::{NSView, NSWindow, NSWindowCollectionBehavior};

                if let Some(window) = app.get_webview_window("main") {
                    if let Ok(ptr) = window.ns_window() {
                        let ns_window = unsafe { &*(ptr as *mut NSWindow) };
                        let mut behavior = ns_window.collectionBehavior();
                        behavior.remove(NSWindowCollectionBehavior::FullScreenPrimary);
                        behavior.insert(NSWindowCollectionBehavior::FullScreenNone);
                        ns_window.setCollectionBehavior(behavior);
                    }
                    if let Ok(ptr) = window.ns_view() {
                        let content_view = unsafe { &*(ptr as *mut NSView) };
                        let n = apply_live_resize_policy(content_view);
                        tracing::info!("macOS live-resize policy applied to {} views", n);
                    }
                }
                let delayed_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    if let Some(window) = delayed_handle.get_webview_window("main") {
                        if let Ok(ptr) = window.ns_view() {
                            let content_view = unsafe { &*(ptr as *mut objc2_app_kit::NSView) };
                            let n = apply_live_resize_policy(content_view);
                            tracing::info!("macOS live-resize policy re-applied to {} views", n);
                        }
                    }
                });
            }

            #[cfg(not(target_os = "macos"))]
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("Aether · 全能下载")
            .inner_size(1200.0, 790.0)
            .min_inner_size(880.0, 580.0)
            .center()
            .resizable(true)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .build()?;

            let handle = app.handle().clone();
            let auto_check_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let check = updater::check_for_updates().await;
                if let Some(info) = &check.update {
                    tracing::info!("OTA update available: {} ({})", info.version, info.channel);
                }
                let _ = auto_check_handle.emit("update-available", check);
            });
            let mut rx = engine.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(event) = rx.recv().await {
                    let _ = handle.emit("engine-event", event);
                }
            });

            let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let pause_item = MenuItem::with_id(app, "pause_all", "暂停全部任务", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 Aether", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &pause_item, &quit_item])?;

            let engine_for_tray = engine.clone();
            app.on_menu_event(move |app, event| match event.id.as_ref() {
                "show" => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                "pause_all" => {
                    let _ = engine_for_tray.pause_all();
                }
                "quit" => {
                    app.exit(0);
                }
                _ => {}
            });

            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Aether · 全能下载");
            if let Some(icon) = app.default_window_icon().cloned() {
                tray = tray.icon(icon);
            }
            tray.build(app)?;

            app.on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    let app = tray.app_handle();
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            });

            if let Some(window) = app.get_webview_window("main") {
                #[cfg(not(target_os = "macos"))]
                let _ = window.set_shadow(false);
                let win = window.clone();
                let state_handle = app.handle().clone();
                window.on_window_event(move |event| match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = win.hide();
                    }
                    WindowEvent::Resized(_) => {
                        let maximized = win.is_maximized().unwrap_or(false);
                        let _ = state_handle.emit("window-state", serde_json::json!({ "maximized": maximized }));
                    }
                    _ => {}
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_tasks,
            commands::add_task,
            commands::probe_url,
            commands::pause_task,
            commands::resume_task,
            commands::cancel_task,
            commands::retry_task,
            commands::remove_task,
            commands::pause_all,
            commands::resume_all,
            commands::clear_completed,
            commands::get_settings,
            commands::update_settings,
            commands::get_app_info,
            commands::install_browser_integration,
            commands::get_browser_integration_status,
            commands::open_browser_extensions_page,
            commands::open_file,
            commands::show_in_folder,
            commands::pick_directory,
            commands::window_action,
            commands::check_for_updates,
            commands::install_update,
        ])
        .run(tauri::generate_context!())?;
    Ok(())
}

pub fn ipc_info_path() -> std::path::PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("aether")
        .join("ipc.json")
}
