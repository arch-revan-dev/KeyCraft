//! KeyCraft Tauri v2 host library: background daemon, tray, in-memory capture URI protocol,
//! and lazy WebView2 window lifecycle.

mod commands;
mod daemon;
mod logger;
mod pins;
mod store;
mod tray;
mod updater;
mod windows_mgr;

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use keycraft_core_engine::KeyCraftEngine;
use keycraft_platform::{create_platform_backend, CapturedFrame, PlatformBackend};
use tauri::{AppHandle, Manager, RunEvent};

pub struct PendingCapture {
    pub frame: CapturedFrame,
    pub mode: String,
    pub capture_id: u64,
    pub edit_pin_id: Option<u64>,
}

pub struct AppState {
    pub engine: Arc<Mutex<KeyCraftEngine>>,
    pub sandbox_engine: Arc<Mutex<KeyCraftEngine>>,
    pub platform: Arc<dyn PlatformBackend>,
    pub pending_capture: Arc<Mutex<Option<PendingCapture>>>,
    pub pins: Arc<Mutex<pins::PinStore>>,
    pub capture_seq: AtomicU64,
    pub overlay_ready: AtomicBool,
    pub overlay_active: AtomicBool,
    pub update_info: Arc<Mutex<updater::UpdateInfo>>,
}

pub fn toggle_enabled_from_backend(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (new_enabled, cfg) = {
        let Ok(mut eng) = state.engine.lock() else {
            return;
        };
        let mut cfg = eng.config().clone();
        cfg.enabled = !cfg.enabled;
        let flag = cfg.enabled;
        eng.update_config(cfg.clone());
        (flag, cfg)
    };
    let _ = store::save_config(&cfg);
    let layout = state.platform.current_layout();
    tray::refresh_tray_visuals(app, layout, new_enabled, cfg.screenshot.enabled);
}

pub fn sync_platform_screenshot_hotkeys(
    platform: &dyn PlatformBackend,
    cfg: &keycraft_core_engine::KeyCraftConfig,
) {
    let warns = platform.sync_screenshot_hotkeys(
        cfg.screenshot.enabled,
        &cfg.hotkeys.screenshot_region,
        &cfg.hotkeys.screenshot_window,
        &cfg.hotkeys.screenshot_fullscreen,
    );
    if !cfg.screenshot.enabled {
        logger::log_line("INFO", "screenshot hotkeys unregistered (disabled)");
    } else if warns.is_empty() {
        logger::log_line(
            "INFO",
            &format!(
                "RegisterHotKey OK: region={}, window={}, fullscreen={}",
                cfg.hotkeys.screenshot_region,
                cfg.hotkeys.screenshot_window,
                cfg.hotkeys.screenshot_fullscreen
            ),
        );
    } else {
        logger::log_line(
            "WARN",
            &format!("RegisterHotKey warnings: {}", warns.join("; ")),
        );
    }
}

pub fn run() {
    logger::install_panic_hook();

    let launched_via_autostart = std::env::args().any(|a| a == "--autostart" || a == "--minimized");
    let no_relaunch = std::env::args().any(|a| a == "--no-relaunch");
    let after_update = std::env::args().any(|a| a == "--after-update");

    // Clean up any leftover `.old`/`.new` binary from a completed self-update in the background.
    keycraft_platform::cleanup_old_update_files();

    // If Explorer runs elevated (e.g. EnableLUA=0) and KeyCraft was launched from a sandboxed browser
    // at Medium IL, attempt a one-shot documented `runas` relaunch so tray & hooks match the shell IL.
    if !launched_via_autostart && !no_relaunch && keycraft_platform::is_lower_integrity_than_shell() {
        logger::log_line(
            "WARN",
            "launched at lower integrity level than explorer.exe — requesting elevated relaunch",
        );
        if keycraft_platform::relaunch_elevated().is_ok() {
            return;
        }
    }

    // When restarting right after self-update, briefly wait if the exiting previous instance is still shutting down.
    let mut instance_status = keycraft_platform::acquire_single_instance_guard();
    if after_update
        && matches!(
            instance_status,
            keycraft_platform::SingleInstanceStatus::SignaledExisting
        )
    {
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            instance_status = keycraft_platform::acquire_single_instance_guard();
            if matches!(
                instance_status,
                keycraft_platform::SingleInstanceStatus::Primary
            ) {
                break;
            }
        }
    }

    if matches!(
        instance_status,
        keycraft_platform::SingleInstanceStatus::SignaledExisting
    ) {
        logger::log_line(
            "INFO",
            "KeyCraft already running — signaled primary instance to open Settings",
        );
        return;
    }
    logger::log_line("INFO", concat!("KeyCraft v", env!("CARGO_PKG_VERSION"), " starting"));

    if keycraft_platform::is_lower_integrity_than_shell() {
        logger::log_line(
            "WARN",
            "running at lower integrity level than explorer.exe — Windows UIPI may block tray and hooks",
        );
    }

    // Keep autostart pointing to the current executable with `--autostart` if user has autostart enabled
    keycraft_platform::sync_autostart_path_if_enabled();

    let mut initial_cfg = store::load_config();
    let platform_box = create_platform_backend().expect("initialize platform backend");
    initial_cfg.system.autostart = platform_box.is_autostart_enabled();

    let platform: Arc<dyn PlatformBackend> = Arc::from(platform_box);
    let initial_layout = platform.current_layout();
    let initial_enabled = initial_cfg.enabled;
    let initial_screenshot_enabled = initial_cfg.screenshot.enabled;

    let engine = Arc::new(Mutex::new(KeyCraftEngine::new(initial_cfg.clone())));
    let sandbox_engine = Arc::new(Mutex::new(KeyCraftEngine::new(initial_cfg)));
    let pending_capture: Arc<Mutex<Option<PendingCapture>>> = Arc::new(Mutex::new(None));
    let pins_store = Arc::new(Mutex::new(pins::PinStore::load_from_disk()));
    let update_info: Arc<Mutex<updater::UpdateInfo>> =
        Arc::new(Mutex::new(updater::UpdateInfo::idle()));

    let capture_for_proto = Arc::clone(&pending_capture);
    let pins_for_proto = Arc::clone(&pins_store);

    let app = tauri::Builder::default()
        .manage(AppState {
            engine,
            sandbox_engine,
            platform: Arc::clone(&platform),
            pending_capture,
            pins: pins_store,
            capture_seq: AtomicU64::new(1),
            overlay_ready: AtomicBool::new(false),
            overlay_active: AtomicBool::new(false),
            update_info,
        })
        // Zero-disk, zero-network custom URI protocol streaming in-memory captures & pinned PNGs
        .register_uri_scheme_protocol("keycraft-capture", move |_ctx, req| {
            let path = req.uri().path();
            if let Some(rest) = path.strip_prefix("/pin/") {
                let pin_id = rest.trim_matches('/').parse::<u64>().ok();
                let bytes = pin_id
                    .and_then(|id| pins_for_proto.lock().ok().and_then(|p| p.get_png_bytes(id)))
                    .unwrap_or_default();
                return tauri::http::Response::builder()
                    .status(if bytes.is_empty() { 404 } else { 200 })
                    .header("Content-Type", "image/png")
                    .header("Access-Control-Allow-Origin", "*")
                    .header("Cache-Control", "no-store")
                    .body(bytes)
                    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()));
            }

            let bytes = capture_for_proto
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|c| c.frame.png_bytes.clone()))
                .unwrap_or_default();

            let content_type = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                "image/png"
            } else {
                "image/bmp"
            };

            if bytes.is_empty() {
                logger::log_line("WARN", "keycraft-capture protocol requested with empty frame");
            } else {
                logger::log_line(
                    "INFO",
                    &format!("keycraft-capture served {} KB", bytes.len() / 1024),
                );
            }

            tauri::http::Response::builder()
                .status(if bytes.is_empty() { 404 } else { 200 })
                .header("Content-Type", content_type)
                .header("Access-Control-Allow-Origin", "*")
                .header("Cache-Control", "no-store")
                .body(bytes)
                .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::save_config,
            commands::reset_config,
            commands::export_config_json,
            commands::import_config_json,
            commands::toggle_enabled,
            commands::get_runtime_status,
            commands::relaunch_elevated,
            commands::get_update_status,
            commands::check_for_update,
            commands::install_update,
            commands::set_os_snipping_prtsc_enabled,
            commands::open_windows_keyboard_settings,
            commands::add_dictionary_word,
            commands::list_running_apps,
            commands::sandbox_process_event,
            commands::sandbox_reset,
            commands::trigger_screenshot,
            commands::get_capture_metadata,
            commands::get_capture_image_data_url,
            commands::screenshot_overlay_ready,
            commands::screenshot_reveal,
            commands::screenshot_copy_png,
            commands::screenshot_save_png,
            commands::screenshot_pin_png,
            commands::screenshot_close,
            commands::list_pinned_screenshots,
            commands::pin_set_visible,
            commands::pin_drop_on_screen,
            commands::pin_open_editor,
            commands::pin_save_edited,
            commands::pin_copy,
            commands::pin_delete,
            commands::pins_set_all_visible,
        ])
        .setup(move |app| {
            tray::setup_tray(
                app.handle(),
                initial_layout,
                initial_enabled,
                initial_screenshot_enabled,
            )?;
            logger::log_line("INFO", "tray icon created");
            daemon::start_daemon(app.handle().clone());
            updater::spawn_background_updater(app.handle().clone());

            // Listen for secondary launches (always open Settings) or higher-IL takeover (graceful quit)
            let app_for_signals = app.handle().clone();
            keycraft_platform::spawn_single_instance_listener(move |sig| {
                let app_ui = app_for_signals.clone();
                match sig {
                    keycraft_platform::SingleInstanceSignal::ShowSettings => {
                        let _ = app_for_signals.run_on_main_thread(move || {
                            let _ = windows_mgr::open_settings_window(&app_ui);
                        });
                    }
                    keycraft_platform::SingleInstanceSignal::Quit => {
                        logger::log_line(
                            "INFO",
                            "higher-integrity KeyCraft instance requested takeover — exiting cleanly",
                        );
                        app_for_signals.exit(0);
                    }
                }
            });

            // Manual launch ALWAYS opens the Settings window; Windows boot (`--autostart`) stays silent in tray.
            if !launched_via_autostart {
                let _ = windows_mgr::open_settings_window(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building KeyCraft");

    // Keep the pure Rust daemon alive in the tray when all WebView2 windows are destroyed!
    let platform_exit = Arc::clone(&platform);
    app.run(move |_app_handle, event| match event {
        RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none() {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            platform_exit.stop_hooks();
        }
        _ => {}
    });
}
