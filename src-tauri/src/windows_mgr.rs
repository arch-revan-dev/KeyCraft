//! WebView2 window lifecycle management:
//! - Settings window is created lazily and destroyed on close (zero idle RAM).
//! - Screenshot overlay window is pre-warmed once and reused via instant `hide()` / `show()`
//!   so pressing `PrintScreen` opens in ~30ms instead of cold-starting WebView2 (~900ms).
//! - Deadlock-free WebView2 teardown on Windows 11: never call `window.destroy()` synchronously
//!   inside `WindowEvent::CloseRequested`.

use std::sync::atomic::Ordering;

use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use crate::commands::CaptureMetadata;
use crate::{logger, AppState, PendingCapture};

pub const SETTINGS_LABEL: &str = "settings";
pub const OVERLAY_LABEL: &str = "screenshot-overlay";

pub fn open_settings_window(app: &AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(SETTINGS_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        // Briefly toggle always-on-top so Windows 11 brings an existing window to the foreground reliably
        let _ = existing.set_always_on_top(true);
        let _ = existing.set_focus();
        let _ = existing.set_always_on_top(false);
        return Ok(());
    }

    logger::log_line("INFO", "opening settings window");
    let win = WebviewWindowBuilder::new(app, SETTINGS_LABEL, WebviewUrl::App("index.html".into()))
        .title("KeyCraft — Настройки")
        .inner_size(860.0, 600.0)
        .min_inner_size(780.0, 540.0)
        .center()
        .resizable(true)
        .build()
        .map_err(|e| {
            let msg = format!("failed to open settings window: {e}");
            logger::log_line("ERROR", &msg);
            msg
        })?;

    let _ = win.set_focus();

    win.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            logger::log_line("INFO", "settings window destroyed (WebView2 unloaded)");
        }
    });

    Ok(())
}

pub fn build_capture_metadata(
    cap: &PendingCapture,
    shot_cfg: &keycraft_core_engine::config::ScreenshotConfig,
) -> CaptureMetadata {
    CaptureMetadata {
        capture_id: cap.capture_id,
        origin_x: cap.frame.origin_x,
        origin_y: cap.frame.origin_y,
        width: cap.frame.width,
        height: cap.frame.height,
        mode: cap.mode.clone(),
        active_window_rect: cap.frame.active_window_rect,
        visible_windows: cap.frame.visible_windows.clone(),
        show_magnifier: shot_cfg.show_magnifier,
        default_color: shot_cfg.default_color.clone(),
        default_stroke_width: shot_cfg.default_stroke_width,
        image_format: shot_cfg.image_format,
        edit_pin_id: cap.edit_pin_id,
    }
}

fn attach_overlay_handlers(app: &AppHandle, win: &WebviewWindow) {
    let app_handle = app.clone();
    let win_clone = win.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            // Keep the warm WebView2 alive; clear frame state before hiding.
            api.prevent_close();
            let state = app_handle.state::<AppState>();
            state.overlay_active.store(false, Ordering::Release);
            let _ = win_clone.emit("overlay-clear", ());
            let _ = win_clone.eval("window.__kcClearOverlay && window.__kcClearOverlay()");
            let _ = win_clone.hide();
            clear_pending_capture(&app_handle);
            crate::pins::restore_visible_pins_after_overlay(&app_handle);
        }
        WindowEvent::Destroyed => {
            let state = app_handle.state::<AppState>();
            state.overlay_ready.store(false, Ordering::Release);
            state.overlay_active.store(false, Ordering::Release);
            clear_pending_capture(&app_handle);
            crate::pins::restore_visible_pins_after_overlay(&app_handle);
            logger::log_line("INFO", "screenshot overlay destroyed");
        }
        _ => {}
    });
}

fn create_overlay_window(app: &AppHandle, url: &str) -> Result<WebviewWindow, String> {
    // Use an opaque (`transparent(false)`) WebView2 with a dark graphite background:
    // - The overlay always paints a full-screen opaque desktop capture, so alpha-blended DWM
    //   transparency is unnecessary and hurts open latency.
    // - Critically avoids the Windows WebView2 bug where `transparent(true)` drops its
    //   DirectComposition surface after `hide()` -> `show()`, causing blank/white/invisible screens.
    let win = WebviewWindowBuilder::new(app, OVERLAY_LABEL, WebviewUrl::App(url.into()))
        .title("KeyCraft Скриншот")
        .visible(true)
        .decorations(false)
        .transparent(false)
        .background_color(Color(18, 18, 22, 255))
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .zoom_hotkeys_enabled(false)
        .build()
        .map_err(|e| format!("failed to create screenshot overlay: {e}"))?;
    attach_overlay_handlers(app, &win);
    Ok(win)
}

/// Unload the cached overlay when the user disables the screenshotter in Settings.
pub fn destroy_screenshot_overlay(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.overlay_active.store(false, Ordering::Release);
    clear_pending_capture(app);
    let app_ui = app.clone();
    let _ = app.run_on_main_thread(move || {
        let state = app_ui.state::<AppState>();
        state.overlay_ready.store(false, Ordering::Release);
        if let Some(win) = app_ui.get_webview_window(OVERLAY_LABEL) {
            let _ = win.destroy();
        }
    });
}

/// Ensure the overlay stays focused and topmost once the frontend has painted the fresh frame.
pub fn reveal_screenshot_overlay(app: &AppHandle, capture_id: u64) {
    let state = app.state::<AppState>();
    let still_current = state
        .pending_capture
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|c| c.capture_id == capture_id))
        .unwrap_or(false);
    if !still_current {
        return;
    }

    let app_ui = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = app_ui.get_webview_window(OVERLAY_LABEL) {
            let _ = win.show();
            let _ = win.set_always_on_top(true);
            let _ = win.set_focus();
        }
    });
}

/// Capture screen off the UI thread, then show the frameless overlay immediately.
/// Blocks nested triggers while the overlay is already open so you never get a screenshot of a screenshot.
pub fn open_screenshot_overlay_async(app: AppHandle, mode: String) {
    let state = app.state::<AppState>();
    let already_visible = app
        .get_webview_window(OVERLAY_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if already_visible || state.overlay_active.swap(true, Ordering::AcqRel) {
        logger::log_line("INFO", "screenshot request ignored — overlay already open");
        let app_focus = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = app_focus.get_webview_window(OVERLAY_LABEL) {
                let _ = w.set_always_on_top(true);
                let _ = w.set_focus();
            }
        });
        return;
    }

    logger::log_line("INFO", &format!("screenshot requested (mode={mode})"));
    let app_worker = app.clone();
    let spawn_res = std::thread::Builder::new()
        .name("keycraft-capture-worker".to_string())
        .spawn(move || {
            let started = std::time::Instant::now();
            let state = app_worker.state::<AppState>();

            // Synchronously hide live floating pins before capturing and wait ~45ms for DWM flush
            // so pins never ghost/bake into new screenshots or overlap the overlay
            let had_visible_pins = crate::pins::suspend_visible_pins_for_overlay(&app_worker);
            if had_visible_pins {
                std::thread::sleep(std::time::Duration::from_millis(45));
            }

            let frame = match state.platform.capture_virtual_screen() {
                Ok(f) => f,
                Err(e) => {
                    state.overlay_active.store(false, Ordering::Release);
                    crate::pins::restore_visible_pins_after_overlay(&app_worker);
                    logger::log_line("ERROR", &format!("screen capture failed: {e}"));
                    return;
                }
            };

            let origin_x = frame.origin_x;
            let origin_y = frame.origin_y;
            let width = frame.width;
            let height = frame.height;
            let bytes_len = frame.png_bytes.len();
            let capture_id = state.capture_seq.fetch_add(1, Ordering::Relaxed);
            logger::log_line(
                "INFO",
                &format!(
                    "captured frame #{capture_id} ({width}x{height}, {} KB) in {}ms",
                    bytes_len / 1024,
                    started.elapsed().as_millis()
                ),
            );

            let shot_cfg = state
                .engine
                .lock()
                .map(|e| e.config().screenshot.clone())
                .unwrap_or_default();

            let pending_cap = PendingCapture {
                frame,
                mode: mode.clone(),
                capture_id,
                edit_pin_id: None,
            };
            let metadata = build_capture_metadata(&pending_cap, &shot_cfg);

            if let Ok(mut pending) = state.pending_capture.lock() {
                *pending = Some(pending_cap);
            };

            let app_ui = app_worker.clone();
            let _ = app_worker.run_on_main_thread(move || {
                if let Some(win) = app_ui.get_webview_window(OVERLAY_LABEL) {
                    let _ = win.set_position(PhysicalPosition::new(origin_x, origin_y));
                    let _ = win.show();
                    // Re-apply physical size AFTER show() so WebView2 immediately refreshes its swapchain.
                    let _ = win.set_size(PhysicalSize::new(width, height));
                    let _ = win.set_always_on_top(true);
                    let _ = win.set_focus();
                    // Belt-and-suspenders delivery: both Tauri event AND direct JS hook.
                    let _ = win.emit("overlay-open", &metadata);
                    let _ = win.eval("window.__kcLoadPending && window.__kcLoadPending()");
                } else {
                    let url = format!("overlay.html?mode={mode}");
                    match create_overlay_window(&app_ui, &url) {
                        Ok(win) => {
                            let _ = win.set_position(PhysicalPosition::new(origin_x, origin_y));
                            let _ = win.set_size(PhysicalSize::new(width, height));
                            let _ = win.set_always_on_top(true);
                            let _ = win.set_focus();
                        }
                        Err(e) => {
                            let st = app_ui.state::<AppState>();
                            st.overlay_active.store(false, Ordering::Release);
                            clear_pending_capture(&app_ui);
                            crate::pins::restore_visible_pins_after_overlay(&app_ui);
                            logger::log_line("ERROR", &e);
                        }
                    }
                }
            });
        });

    if spawn_res.is_err() {
        state.overlay_active.store(false, Ordering::Release);
    }
}

/// Open (or seamlessly switch) the overlay editor into dedicated Pin Edit Mode for an existing pin.
pub fn open_pin_editor_overlay(app: AppHandle, pin_id: u64) {
    let state = app.state::<AppState>();
    let snapshot = state
        .pins
        .lock()
        .ok()
        .and_then(|p| p.get_entry_snapshot(pin_id));
    let Some((summary, png_bytes, _)) = snapshot else {
        logger::log_line("WARN", &format!("pin #{pin_id} not found for editing"));
        return;
    };

    state.overlay_active.store(true, Ordering::Release);
    let _ = crate::pins::suspend_visible_pins_for_overlay(&app);

    let capture_id = state.capture_seq.fetch_add(1, Ordering::Relaxed);
    let shot_cfg = state
        .engine
        .lock()
        .map(|e| e.config().screenshot.clone())
        .unwrap_or_default();

    let pending_cap = PendingCapture {
        frame: keycraft_platform::CapturedFrame {
            origin_x: 0,
            origin_y: 0,
            width: summary.width,
            height: summary.height,
            png_bytes,
            active_window_rect: None,
            visible_windows: Vec::new(),
        },
        mode: "pin_edit".to_string(),
        capture_id,
        edit_pin_id: Some(pin_id),
    };
    let metadata = build_capture_metadata(&pending_cap, &shot_cfg);

    if let Ok(mut pending) = state.pending_capture.lock() {
        *pending = Some(pending_cap);
    }

    let app_ui = app.clone();
    let _ = app.run_on_main_thread(move || {
        let position_for_primary = |win: &WebviewWindow| {
            let (ox, oy, sw, sh) = win
                .primary_monitor()
                .ok()
                .flatten()
                .map(|m| {
                    let pos = m.position();
                    let size = m.size();
                    (pos.x, pos.y, size.width, size.height)
                })
                .unwrap_or((0, 0, 1920, 1080));
            let _ = win.set_position(PhysicalPosition::new(ox, oy));
            let _ = win.show();
            let _ = win.set_size(PhysicalSize::new(sw, sh));
            let _ = win.set_always_on_top(true);
            let _ = win.set_focus();
        };

        if let Some(win) = app_ui.get_webview_window(OVERLAY_LABEL) {
            position_for_primary(&win);
            let _ = win.emit("overlay-open", &metadata);
            let _ = win.eval("window.__kcLoadPending && window.__kcLoadPending()");
        } else {
            match create_overlay_window(&app_ui, "overlay.html?mode=pin_edit") {
                Ok(win) => {
                    position_for_primary(&win);
                }
                Err(e) => {
                    let st = app_ui.state::<AppState>();
                    st.overlay_active.store(false, Ordering::Release);
                    clear_pending_capture(&app_ui);
                    crate::pins::restore_visible_pins_after_overlay(&app_ui);
                    logger::log_line("ERROR", &e);
                }
            }
        }
    });
}

/// Instantly hide the reusable overlay and free the raw BMP frame buffer.
pub fn close_screenshot_overlay(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.overlay_active.store(false, Ordering::Release);
    clear_pending_capture(app);
    let app_ui = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = app_ui.get_webview_window(OVERLAY_LABEL) {
            let _ = win.emit("overlay-clear", ());
            let _ = win.eval("window.__kcClearOverlay && window.__kcClearOverlay()");
            let _ = win.hide();
        }
        crate::pins::restore_visible_pins_after_overlay(&app_ui);
    });
}

fn clear_pending_capture(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(mut pending) = state.pending_capture.lock() {
        *pending = None;
    };
}
