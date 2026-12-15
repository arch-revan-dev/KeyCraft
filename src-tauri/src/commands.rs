//! Tauri v2 IPC commands connecting the Svelte 5 Settings & Screenshotter UI to the Rust daemon.

use std::fs;
use std::path::PathBuf;

use base64::Engine as _;
use chrono::Local;
use keycraft_core_engine::{
    ActiveAppState, EngineAction, EngineInput, KeyCraftConfig, Language, ScreenshotFormat,
    WordSource,
};
use keycraft_platform::{RunningAppInfo, ScreenRect};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{pins, store, tray, windows_mgr, AppState};

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeStatus {
    pub enabled: bool,
    pub layout: Language,
    pub ru_dict_size: usize,
    pub en_dict_size: usize,
    pub autostart: bool,
    pub os_snipping_prtsc_enabled: bool,
    pub elevated_mismatch: bool,
    pub version: String,
    pub config_path: String,
    pub default_screenshots_dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureMetadata {
    pub capture_id: u64,
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub mode: String,
    pub active_window_rect: Option<ScreenRect>,
    pub visible_windows: Vec<ScreenRect>,
    pub show_magnifier: bool,
    pub default_color: String,
    pub default_stroke_width: u8,
    pub image_format: ScreenshotFormat,
    pub edit_pin_id: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SandboxInputDto {
    Char { ch: String, layout: Language },
    Space { layout: Language },
    Tab { layout: Language },
    Enter { layout: Language },
    Backspace,
    Reset,
    Undo,
    SwapSymbol { layout: Language },
    ManualConvert,
    CycleCase,
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> Result<KeyCraftConfig, String> {
    let eng = state.engine.lock().map_err(|_| "engine lock poisoned")?;
    Ok(eng.config().clone())
}

#[tauri::command]
pub fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: KeyCraftConfig,
) -> Result<KeyCraftConfig, String> {
    let autostart = config.system.autostart;
    let enabled = config.enabled;

    store::save_config(&config)?;
    let _ = state.platform.set_autostart(autostart);
    crate::sync_platform_screenshot_hotkeys(state.platform.as_ref(), &config);

    {
        let mut eng = state.engine.lock().map_err(|_| "engine lock poisoned")?;
        eng.update_config(config.clone());
    }
    if let Ok(mut sb) = state.sandbox_engine.lock() {
        sb.update_config(config.clone());
    }

    let layout = state.platform.current_layout();
    tray::refresh_tray_visuals(&app, layout, enabled, config.screenshot.enabled);
    if !config.screenshot.enabled {
        windows_mgr::destroy_screenshot_overlay(&app);
    }
    Ok(config)
}

#[tauri::command]
pub fn reset_config(app: AppHandle, state: State<'_, AppState>) -> Result<KeyCraftConfig, String> {
    let fresh = KeyCraftConfig::default();
    save_config(app, state, fresh)
}

#[tauri::command]
pub fn export_config_json(state: State<'_, AppState>) -> Result<String, String> {
    let eng = state.engine.lock().map_err(|_| "engine lock poisoned")?;
    serde_json::to_string_pretty(eng.config()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_config_json(
    app: AppHandle,
    state: State<'_, AppState>,
    json: String,
) -> Result<KeyCraftConfig, String> {
    let parsed: KeyCraftConfig =
        serde_json::from_str(&json).map_err(|e| format!("Некорректный JSON настроек: {e}"))?;
    save_config(app, state, parsed)
}

#[tauri::command]
pub fn toggle_enabled(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let (new_enabled, cfg) = {
        let mut eng = state.engine.lock().map_err(|_| "engine lock poisoned")?;
        let mut cfg = eng.config().clone();
        cfg.enabled = !cfg.enabled;
        let flag = cfg.enabled;
        eng.update_config(cfg.clone());
        (flag, cfg)
    };
    let _ = store::save_config(&cfg);
    let layout = state.platform.current_layout();
    tray::refresh_tray_visuals(&app, layout, new_enabled, cfg.screenshot.enabled);
    Ok(new_enabled)
}

#[tauri::command]
pub fn get_runtime_status(state: State<'_, AppState>) -> Result<RuntimeStatus, String> {
    let eng = state.engine.lock().map_err(|_| "engine lock poisoned")?;
    Ok(RuntimeStatus {
        enabled: eng.config().enabled,
        layout: state.platform.current_layout(),
        ru_dict_size: eng.dictionary().ru_word_count(),
        en_dict_size: eng.dictionary().en_word_count(),
        autostart: state.platform.is_autostart_enabled(),
        os_snipping_prtsc_enabled: state.platform.is_os_snipping_prtsc_enabled(),
        elevated_mismatch: keycraft_platform::is_lower_integrity_than_shell(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        config_path: store::config_path().display().to_string(),
        default_screenshots_dir: store::default_screenshots_dir().display().to_string(),
    })
}

#[tauri::command]
pub fn relaunch_elevated(app: AppHandle) -> Result<(), String> {
    keycraft_platform::relaunch_elevated().map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn get_update_status(state: State<'_, AppState>) -> Result<crate::updater::UpdateInfo, String> {
    let info = state.update_info.lock().map_err(|_| "update lock poisoned")?;
    Ok(info.clone())
}

#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<crate::updater::UpdateInfo, String> {
    let res = tauri::async_runtime::spawn_blocking(crate::updater::check_for_update)
        .await
        .map_err(|e| format!("ошибка фоновой задачи: {e}"))?;
    match res {
        Ok(info) => {
            if let Ok(mut guard) = app.state::<AppState>().update_info.lock() {
                *guard = info.clone();
            }
            let _ = app.emit("update-status", &info);
            Ok(info)
        }
        Err(e) => {
            let mut info = crate::updater::UpdateInfo::idle();
            info.status = "error".to_string();
            info.message = Some(e.clone());
            if let Ok(mut guard) = app.state::<AppState>().update_info.lock() {
                *guard = info.clone();
            }
            let _ = app.emit("update-status", &info);
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let info = crate::updater::check_for_update()?;
        if !info.update_available {
            return Err("обновление не требуется — установлена последняя версия".to_string());
        }
        crate::updater::download_and_install_update(&app_clone, &info, false)
    })
    .await
    .map_err(|e| format!("ошибка фоновой задачи: {e}"))?
}

#[tauri::command]
pub fn set_os_snipping_prtsc_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    state
        .platform
        .set_os_snipping_prtsc_enabled(enabled)
        .map_err(|e| e.to_string())?;
    crate::logger::log_line(
        "INFO",
        &format!("Windows PrintScreenKeyForSnippingEnabled set to {enabled}"),
    );
    if let Ok(eng) = state.engine.lock() {
        crate::sync_platform_screenshot_hotkeys(state.platform.as_ref(), eng.config());
    }
    Ok(state.platform.is_os_snipping_prtsc_enabled())
}

#[tauri::command]
pub fn open_windows_keyboard_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg("ms-settings:easeofaccess-keyboard")
            .spawn()
            .map_err(|e| format!("failed to open Windows Settings: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub fn add_dictionary_word(
    state: State<'_, AppState>,
    word: String,
) -> Result<KeyCraftConfig, String> {
    let cfg = {
        let mut eng = state.engine.lock().map_err(|_| "engine lock poisoned")?;
        eng.add_user_word(&word, WordSource::Manual);
        eng.config().clone()
    };
    store::save_config(&cfg)?;
    if let Ok(mut sb) = state.sandbox_engine.lock() {
        sb.update_config(cfg.clone());
    }
    Ok(cfg)
}

#[tauri::command]
pub fn list_running_apps(state: State<'_, AppState>) -> Vec<RunningAppInfo> {
    state.platform.list_running_apps()
}

#[tauri::command]
pub fn sandbox_process_event(
    state: State<'_, AppState>,
    event: SandboxInputDto,
) -> Result<EngineAction, String> {
    let mut sb = state
        .sandbox_engine
        .lock()
        .map_err(|_| "sandbox lock poisoned")?;
    let app_ctx = ActiveAppState {
        process_name: "keycraft-sandbox".to_string(),
        is_password_field: false,
    };

    let input = match event {
        SandboxInputDto::Char { ch, layout } => {
            let Some(c) = ch.chars().next() else {
                return Ok(EngineAction::NoOp);
            };
            EngineInput::Char { ch: c, layout }
        }
        SandboxInputDto::Space { layout } => EngineInput::Space { layout },
        SandboxInputDto::Tab { layout } => EngineInput::Tab { layout },
        SandboxInputDto::Enter { layout } => EngineInput::Enter { layout },
        SandboxInputDto::Backspace => EngineInput::Backspace,
        SandboxInputDto::Reset => EngineInput::ResetContext,
        SandboxInputDto::Undo => EngineInput::UndoLast,
        SandboxInputDto::SwapSymbol { layout } => EngineInput::SwapLastSymbol { layout },
        SandboxInputDto::ManualConvert => EngineInput::ManualConvertLastWord,
        SandboxInputDto::CycleCase => EngineInput::ManualCycleCaseLastWord,
    };

    Ok(sb.process(input, &app_ctx))
}

#[tauri::command]
pub fn sandbox_reset(state: State<'_, AppState>) -> Result<(), String> {
    let mut sb = state
        .sandbox_engine
        .lock()
        .map_err(|_| "sandbox lock poisoned")?;
    sb.reset_buffer();
    Ok(())
}

#[tauri::command]
pub async fn trigger_screenshot(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
    delay_ms: Option<u64>,
) -> Result<(), String> {
    let enabled = state
        .engine
        .lock()
        .map(|e| e.config().screenshot.enabled)
        .unwrap_or(true);
    if !enabled {
        return Ok(());
    }
    let delay = delay_ms.unwrap_or(0).min(15_000);
    if delay > 0 {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            windows_mgr::open_screenshot_overlay_async(app, mode);
        });
    } else {
        windows_mgr::open_screenshot_overlay_async(app, mode);
    }
    Ok(())
}

#[tauri::command]
pub fn get_capture_image_data_url(state: State<'_, AppState>) -> Result<String, String> {
    let pending = state
        .pending_capture
        .lock()
        .map_err(|_| "capture lock poisoned")?;
    let Some(cap) = pending.as_ref() else {
        return Err("no active capture frame".to_string());
    };
    let mime = if cap.frame.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else {
        "image/bmp"
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(&cap.frame.png_bytes);
    Ok(format!("data:{mime};base64,{encoded}"))
}

#[tauri::command]
pub fn get_capture_metadata(state: State<'_, AppState>) -> Result<CaptureMetadata, String> {
    let pending = state
        .pending_capture
        .lock()
        .map_err(|_| "capture lock poisoned")?;
    let Some(cap) = pending.as_ref() else {
        return Err("no active capture frame".to_string());
    };
    let shot_cfg = state
        .engine
        .lock()
        .map(|e| e.config().screenshot.clone())
        .unwrap_or_default();

    Ok(windows_mgr::build_capture_metadata(cap, &shot_cfg))
}

#[tauri::command]
pub fn screenshot_overlay_ready(state: State<'_, AppState>) -> Option<CaptureMetadata> {
    state
        .overlay_ready
        .store(true, std::sync::atomic::Ordering::Release);
    let pending = state.pending_capture.lock().ok()?;
    let cap = pending.as_ref()?;
    let shot_cfg = state
        .engine
        .lock()
        .map(|e| e.config().screenshot.clone())
        .unwrap_or_default();
    Some(windows_mgr::build_capture_metadata(cap, &shot_cfg))
}

#[tauri::command]
pub fn screenshot_reveal(app: AppHandle, capture_id: u64) {
    crate::logger::log_line("INFO", &format!("overlay painted frame #{capture_id}"));
    windows_mgr::reveal_screenshot_overlay(&app, capture_id);
}

fn decode_image_data_url(data_url: &str) -> Result<Vec<u8>, String> {
    let clean = data_url
        .split_once(";base64,")
        .map(|(_, b64)| b64)
        .unwrap_or(data_url);
    base64::engine::general_purpose::STANDARD
        .decode(clean)
        .map_err(|e| format!("invalid base64 image: {e}"))
}

#[tauri::command]
pub fn screenshot_copy_png(
    app: AppHandle,
    state: State<'_, AppState>,
    png_base64: String,
) -> Result<(), String> {
    let bytes = decode_image_data_url(&png_base64)?;
    // Hide overlay immediately for instant visual feedback before OS clipboard write completes.
    windows_mgr::close_screenshot_overlay(&app);
    state
        .platform
        .copy_png_to_clipboard(&bytes)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn screenshot_save_png(
    app: AppHandle,
    state: State<'_, AppState>,
    png_base64: String,
    file_base64: Option<String>,
) -> Result<String, String> {
    let png_bytes = decode_image_data_url(&png_base64)?;
    let shot_cfg = state
        .engine
        .lock()
        .map(|e| e.config().screenshot.clone())
        .unwrap_or_default();

    let (ext, file_bytes) = match (shot_cfg.image_format, file_base64) {
        (ScreenshotFormat::Jpeg, Some(jpg_b64)) => ("jpg", decode_image_data_url(&jpg_b64)?),
        _ => ("png", png_bytes.clone()),
    };

    windows_mgr::close_screenshot_overlay(&app);

    let dir = if shot_cfg.save_dir.trim().is_empty() {
        store::default_screenshots_dir()
    } else {
        PathBuf::from(shot_cfg.save_dir.trim())
    };
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create screenshot dir: {e}"))?;

    let pattern = if shot_cfg.filename_pattern.trim().is_empty() {
        "KeyCraft_%Y-%m-%d_%H-%M-%S"
    } else {
        shot_cfg.filename_pattern.trim()
    };
    let stem = Local::now().format(pattern).to_string();
    let path = dir.join(format!("{stem}.{ext}"));
    fs::write(&path, &file_bytes).map_err(|e| format!("failed to save screenshot: {e}"))?;

    if shot_cfg.copy_after_save {
        let _ = state.platform.copy_png_to_clipboard(&png_bytes);
    }

    Ok(path.display().to_string())
}

#[tauri::command]
pub fn screenshot_pin_png(
    app: AppHandle,
    png_base64: String,
    screen_x: i32,
    screen_y: i32,
    stash_only: Option<bool>,
    close_overlay: Option<bool>,
) -> Result<pins::PinSummary, String> {
    let bytes = decode_image_data_url(&png_base64)?;
    let show_on_screen = !stash_only.unwrap_or(false);
    let should_close = close_overlay.unwrap_or(show_on_screen);
    // Create & pre-position pin BEFORE closing overlay so `close_screenshot_overlay`
    // atomically hides the overlay first and reveals ALL live pins together with zero race.
    let summary = pins::create_pin(&app, bytes, screen_x, screen_y, show_on_screen)?;
    if should_close {
        windows_mgr::close_screenshot_overlay(&app);
    }
    Ok(summary)
}

#[tauri::command]
pub fn list_pinned_screenshots(state: State<'_, AppState>) -> Result<Vec<pins::PinSummary>, String> {
    let store = state.pins.lock().map_err(|_| "pins lock poisoned")?;
    Ok(store.list_summaries())
}

#[tauri::command]
pub fn pin_set_visible(app: AppHandle, id: u64, visible: bool) -> Result<pins::PinSummary, String> {
    pins::set_pin_visible(&app, id, visible)
}

#[tauri::command]
pub fn pin_drop_on_screen(
    app: AppHandle,
    id: u64,
    screen_x: i32,
    screen_y: i32,
    close_overlay: Option<bool>,
) -> Result<pins::PinSummary, String> {
    let summary = pins::drop_pin_on_screen(&app, id, screen_x, screen_y)?;
    if close_overlay.unwrap_or(false) {
        windows_mgr::close_screenshot_overlay(&app);
    }
    Ok(summary)
}

#[tauri::command]
pub fn pin_open_editor(app: AppHandle, id: u64) {
    windows_mgr::open_pin_editor_overlay(app, id);
}

#[tauri::command]
pub fn pin_save_edited(
    app: AppHandle,
    id: u64,
    png_base64: String,
) -> Result<pins::PinSummary, String> {
    let bytes = decode_image_data_url(&png_base64)?;
    let summary = pins::save_edited_pin(&app, id, bytes)?;
    windows_mgr::close_screenshot_overlay(&app);
    Ok(summary)
}

#[tauri::command]
pub fn pin_copy(state: State<'_, AppState>, id: u64) -> Result<(), String> {
    let bytes = state
        .pins
        .lock()
        .map_err(|_| "pins lock poisoned")?
        .get_png_bytes(id)
        .ok_or_else(|| format!("pin #{id} not found"))?;
    state
        .platform
        .copy_png_to_clipboard(&bytes)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pin_delete(app: AppHandle, id: u64) -> Result<(), String> {
    pins::delete_pin(&app, id)
}

#[tauri::command]
pub fn pins_set_all_visible(app: AppHandle, visible: bool) -> Result<Vec<pins::PinSummary>, String> {
    pins::set_all_pins_visible(&app, visible)
}

#[tauri::command]
pub fn screenshot_close(app: AppHandle) {
    windows_mgr::close_screenshot_overlay(&app);
}
