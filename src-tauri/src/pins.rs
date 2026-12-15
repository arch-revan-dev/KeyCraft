//! Persistent registry and lifecycle manager for ironclad pinned screenshots.
//!
//! Each pinned screenshot is stored in `%APPDATA%\KeyCraft\KeyCraft\config\pins\`
//! so it survives tucking into the Pin Folder and even app restarts until explicitly deleted.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use keycraft_platform::{PinEventCallback, PinWindowEvent, PinWindowHandle};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::{logger, store, windows_mgr, AppState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinSummary {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub screen_x: i32,
    pub screen_y: i32,
    pub scale: f32,
    pub pinned_on_screen: bool,
    pub revision: u64,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedPinRecord {
    id: u64,
    width: u32,
    height: u32,
    screen_x: i32,
    screen_y: i32,
    scale: f32,
    created_at: u64,
}

pub struct PinEntry {
    pub summary: PinSummary,
    pub png_bytes: Vec<u8>,
    pub handle: Option<PinWindowHandle>,
}

pub struct PinStore {
    next_id: u64,
    items: Vec<PinEntry>,
}

fn pins_dir() -> PathBuf {
    store::config_dir().join("pins")
}

fn pins_index_path() -> PathBuf {
    pins_dir().join("pins.json")
}

fn pin_image_path(id: u64) -> PathBuf {
    pins_dir().join(format!("pin_{id}.png"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Read `(width, height)` directly from a PNG's IHDR chunk in O(1) without decoding pixels.
pub fn parse_png_dimensions(png_bytes: &[u8]) -> Result<(u32, u32), String> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if png_bytes.len() < 24 || &png_bytes[0..8] != PNG_SIG || &png_bytes[12..16] != b"IHDR" {
        return Err("invalid PNG header".to_string());
    }
    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width == 0 || height == 0 {
        return Err("PNG has zero dimensions".to_string());
    }
    Ok((width, height))
}

impl PinStore {
    pub fn load_from_disk() -> Self {
        let mut store = Self {
            next_id: 1,
            items: Vec::new(),
        };
        let Ok(raw) = fs::read_to_string(pins_index_path()) else {
            return store;
        };
        let Ok(records) = serde_json::from_str::<Vec<PersistedPinRecord>>(&raw) else {
            return store;
        };

        for rec in records {
            let Ok(png_bytes) = fs::read(pin_image_path(rec.id)) else {
                continue;
            };
            let (width, height) = parse_png_dimensions(&png_bytes).unwrap_or((rec.width, rec.height));
            store.next_id = store.next_id.max(rec.id.saturating_add(1));
            store.items.push(PinEntry {
                summary: PinSummary {
                    id: rec.id,
                    width,
                    height,
                    screen_x: rec.screen_x,
                    screen_y: rec.screen_y,
                    scale: rec.scale.clamp(0.2, 4.0),
                    // Start safely tucked inside the Pin Folder on app boot so desktop stays clean
                    pinned_on_screen: false,
                    revision: 1,
                    created_at: rec.created_at,
                },
                png_bytes,
                handle: None,
            });
        }
        store
    }

    fn persist_index(&self) {
        let dir = pins_dir();
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let records: Vec<PersistedPinRecord> = self
            .items
            .iter()
            .map(|e| PersistedPinRecord {
                id: e.summary.id,
                width: e.summary.width,
                height: e.summary.height,
                screen_x: e.summary.screen_x,
                screen_y: e.summary.screen_y,
                scale: e.summary.scale,
                created_at: e.summary.created_at,
            })
            .collect();
        if let Ok(json) = serde_json::to_string_pretty(&records) {
            let tmp = dir.join("pins.json.tmp");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, pins_index_path());
            }
        }
    }

    pub fn list_summaries(&self) -> Vec<PinSummary> {
        self.items.iter().rev().map(|e| e.summary.clone()).collect()
    }

    pub fn get_png_bytes(&self, id: u64) -> Option<Vec<u8>> {
        self.items
            .iter()
            .find(|e| e.summary.id == id)
            .map(|e| e.png_bytes.clone())
    }

    pub fn get_entry_snapshot(&self, id: u64) -> Option<(PinSummary, Vec<u8>, Option<PinWindowHandle>)> {
        self.items
            .iter()
            .find(|e| e.summary.id == id)
            .map(|e| (e.summary.clone(), e.png_bytes.clone(), e.handle))
    }

    pub fn insert_pin(
        &mut self,
        png_bytes: Vec<u8>,
        screen_x: i32,
        screen_y: i32,
        pinned_on_screen: bool,
    ) -> Result<(PinSummary, bool), String> {
        let now = now_ms();
        // Deduplicate rapid accidental double-clicks (< 800ms) of the exact same selection PNG
        if let Some(last) = self.items.last_mut() {
            if now.saturating_sub(last.summary.created_at) < 800 && last.png_bytes == png_bytes {
                last.summary.screen_x = screen_x;
                last.summary.screen_y = screen_y;
                if pinned_on_screen {
                    last.summary.pinned_on_screen = true;
                }
                let summary = last.summary.clone();
                self.persist_index();
                return Ok((summary, false));
            }
        }

        let (width, height) = parse_png_dimensions(&png_bytes)?;
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        let dir = pins_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("failed to create pins dir: {e}"))?;
        fs::write(pin_image_path(id), &png_bytes)
            .map_err(|e| format!("failed to persist pin PNG: {e}"))?;

        let summary = PinSummary {
            id,
            width,
            height,
            screen_x,
            screen_y,
            scale: 1.0,
            pinned_on_screen,
            revision: 1,
            created_at: now,
        };
        self.items.push(PinEntry {
            summary: summary.clone(),
            png_bytes,
            handle: None,
        });
        self.persist_index();
        Ok((summary, true))
    }

    pub fn visible_handles(&self) -> Vec<PinWindowHandle> {
        self.items
            .iter()
            .filter(|e| e.summary.pinned_on_screen)
            .filter_map(|e| e.handle)
            .collect()
    }

    pub fn visible_snapshots(&self) -> Vec<(PinSummary, Vec<u8>, Option<PinWindowHandle>)> {
        self.items
            .iter()
            .filter(|e| e.summary.pinned_on_screen)
            .map(|e| (e.summary.clone(), e.png_bytes.clone(), e.handle))
            .collect()
    }

    pub fn set_handle(&mut self, id: u64, handle: PinWindowHandle, visible: bool) {
        if let Some(entry) = self.items.iter_mut().find(|e| e.summary.id == id) {
            entry.handle = Some(handle);
            entry.summary.pinned_on_screen = visible;
        }
    }

    pub fn set_visible_flag(&mut self, id: u64, visible: bool) -> Option<PinWindowHandle> {
        let entry = self.items.iter_mut().find(|e| e.summary.id == id)?;
        entry.summary.pinned_on_screen = visible;
        entry.handle
    }

    pub fn update_geometry(&mut self, id: u64, screen_x: i32, screen_y: i32, scale: f32) {
        if let Some(entry) = self.items.iter_mut().find(|e| e.summary.id == id) {
            let next_scale = scale.clamp(0.2, 4.0);
            if entry.summary.screen_x == screen_x
                && entry.summary.screen_y == screen_y
                && (entry.summary.scale - next_scale).abs() < 0.002
            {
                return;
            }
            entry.summary.screen_x = screen_x;
            entry.summary.screen_y = screen_y;
            entry.summary.scale = next_scale;
            self.persist_index();
        }
    }

    pub fn update_image(
        &mut self,
        id: u64,
        png_bytes: Vec<u8>,
    ) -> Result<(PinSummary, Option<PinWindowHandle>), String> {
        let (width, height) = parse_png_dimensions(&png_bytes)?;
        let dir = pins_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("failed to create pins dir: {e}"))?;
        fs::write(pin_image_path(id), &png_bytes)
            .map_err(|e| format!("failed to update pin PNG: {e}"))?;

        let entry = self
            .items
            .iter_mut()
            .find(|e| e.summary.id == id)
            .ok_or_else(|| format!("pin #{id} not found"))?;
        entry.png_bytes = png_bytes;
        entry.summary.width = width;
        entry.summary.height = height;
        entry.summary.revision = entry.summary.revision.saturating_add(1);
        let summary = entry.summary.clone();
        let handle = entry.handle;
        self.persist_index();
        Ok((summary, handle))
    }

    pub fn remove_pin(&mut self, id: u64) -> Option<PinWindowHandle> {
        let idx = self.items.iter().position(|e| e.summary.id == id)?;
        let removed = self.items.remove(idx);
        let _ = fs::remove_file(pin_image_path(id));
        self.persist_index();
        removed.handle
    }

    pub fn all_ids(&self) -> Vec<u64> {
        self.items.iter().map(|e| e.summary.id).collect()
    }
}

pub fn notify_pins_changed(app: &AppHandle) {
    let summaries = {
        let state = app.state::<AppState>();
        state
            .pins
            .lock()
            .map(|p| p.list_summaries())
            .unwrap_or_default()
    };
    let _ = app.emit("pins-changed", &summaries);
}

pub fn make_pin_callback(app: AppHandle) -> PinEventCallback {
    Arc::new(move |ev: PinWindowEvent| match ev {
        PinWindowEvent::EditRequested(id) => {
            logger::log_line("INFO", &format!("pin #{id} edit requested"));
            windows_mgr::open_pin_editor_overlay(app.clone(), id);
        }
        PinWindowEvent::CopyRequested(id) => {
            let state = app.state::<AppState>();
            let bytes = state.pins.lock().ok().and_then(|p| p.get_png_bytes(id));
            if let Some(png) = bytes {
                let _ = state.platform.copy_png_to_clipboard(&png);
            }
        }
        PinWindowEvent::TuckToFolder(id) => {
            let state = app.state::<AppState>();
            if let Ok(mut pins) = state.pins.lock() {
                pins.set_visible_flag(id, false);
            }
            notify_pins_changed(&app);
        }
        PinWindowEvent::DeleteRequested(id) => {
            let _ = delete_pin(&app, id);
        }
        PinWindowEvent::GeometryChanged {
            id,
            screen_x,
            screen_y,
            scale,
        } => {
            let state = app.state::<AppState>();
            if let Ok(mut pins) = state.pins.lock() {
                pins.update_geometry(id, screen_x, screen_y, scale);
            };
        }
    })
}

pub fn suspend_visible_pins_for_overlay(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    state.platform.set_pins_suppressed_for_overlay(true);
    let handles = state
        .pins
        .lock()
        .map(|p| p.visible_handles())
        .unwrap_or_default();
    let mut had_any = false;
    for h in handles {
        if state.platform.is_managed_pin_alive(h) {
            had_any = true;
            state.platform.set_managed_pin_visible_sync(h, false);
        }
    }
    had_any
}

pub fn restore_visible_pins_after_overlay(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.platform.set_pins_suppressed_for_overlay(false);
    let visible = state
        .pins
        .lock()
        .map(|p| p.visible_snapshots())
        .unwrap_or_default();
    for (summary, png_bytes, handle) in visible {
        if let Some(h) = handle.filter(|h| state.platform.is_managed_pin_alive(*h)) {
            state.platform.set_managed_pin_visible(h, true);
        } else if let Ok(h) = state.platform.spawn_managed_pin(
            summary.id,
            png_bytes,
            summary.screen_x,
            summary.screen_y,
            summary.scale,
            true,
            make_pin_callback(app.clone()),
        ) {
            if let Ok(mut pins) = state.pins.lock() {
                pins.set_handle(summary.id, h, true);
            }
        }
    }
}

pub fn create_pin(
    app: &AppHandle,
    png_bytes: Vec<u8>,
    screen_x: i32,
    screen_y: i32,
    show_on_screen: bool,
) -> Result<PinSummary, String> {
    let state = app.state::<AppState>();
    let (summary, is_new) = {
        let mut pins = state.pins.lock().map_err(|_| "pins lock poisoned")?;
        pins.insert_pin(png_bytes.clone(), screen_x, screen_y, show_on_screen)?
    };

    if show_on_screen {
        if !is_new {
            return drop_pin_on_screen(app, summary.id, screen_x, screen_y);
        }
        let handle = state
            .platform
            .spawn_managed_pin(
                summary.id,
                png_bytes,
                screen_x,
                screen_y,
                1.0,
                true,
                make_pin_callback(app.clone()),
            )
            .map_err(|e| e.to_string())?;
        if let Ok(mut pins) = state.pins.lock() {
            pins.set_handle(summary.id, handle, true);
        }
    }

    notify_pins_changed(app);
    Ok(summary)
}

pub fn drop_pin_on_screen(
    app: &AppHandle,
    id: u64,
    screen_x: i32,
    screen_y: i32,
) -> Result<PinSummary, String> {
    let state = app.state::<AppState>();
    let snapshot = {
        let mut pins = state.pins.lock().map_err(|_| "pins lock poisoned")?;
        let found = if let Some(entry) = pins.items.iter_mut().find(|e| e.summary.id == id) {
            entry.summary.screen_x = screen_x;
            entry.summary.screen_y = screen_y;
            entry.summary.pinned_on_screen = true;
            Some((entry.summary.clone(), entry.png_bytes.clone(), entry.handle))
        } else {
            None
        };
        if found.is_some() {
            pins.persist_index();
        }
        found
    }
    .ok_or_else(|| format!("pin #{id} not found"))?;

    let (summary, png_bytes, existing_handle) = snapshot;
    if let Some(handle) = existing_handle.filter(|h| state.platform.is_managed_pin_alive(*h)) {
        state
            .platform
            .move_and_show_managed_pin(handle, screen_x, screen_y);
    } else {
        let handle = state
            .platform
            .spawn_managed_pin(
                summary.id,
                png_bytes,
                screen_x,
                screen_y,
                summary.scale,
                true,
                make_pin_callback(app.clone()),
            )
            .map_err(|e| e.to_string())?;
        if let Ok(mut pins) = state.pins.lock() {
            pins.set_handle(id, handle, true);
        }
    }

    notify_pins_changed(app);
    Ok(summary)
}

pub fn set_pin_visible(app: &AppHandle, id: u64, visible: bool) -> Result<PinSummary, String> {
    let state = app.state::<AppState>();
    let snapshot = {
        let pins = state.pins.lock().map_err(|_| "pins lock poisoned")?;
        pins.get_entry_snapshot(id)
    }
    .ok_or_else(|| format!("pin #{id} not found"))?;

    let (mut summary, png_bytes, existing_handle) = snapshot;
    let alive_handle = existing_handle.filter(|h| state.platform.is_managed_pin_alive(*h));
    if let Some(handle) = alive_handle {
        state.platform.set_managed_pin_visible(handle, visible);
        if let Ok(mut pins) = state.pins.lock() {
            pins.set_visible_flag(id, visible);
        }
        summary.pinned_on_screen = visible;
    } else if visible {
        let handle = state
            .platform
            .spawn_managed_pin(
                summary.id,
                png_bytes,
                summary.screen_x,
                summary.screen_y,
                summary.scale,
                true,
                make_pin_callback(app.clone()),
            )
            .map_err(|e| e.to_string())?;
        if let Ok(mut pins) = state.pins.lock() {
            pins.set_handle(id, handle, true);
        }
        summary.pinned_on_screen = true;
    } else if let Ok(mut pins) = state.pins.lock() {
        pins.set_visible_flag(id, false);
        summary.pinned_on_screen = false;
    }

    notify_pins_changed(app);
    Ok(summary)
}

pub fn save_edited_pin(app: &AppHandle, id: u64, png_bytes: Vec<u8>) -> Result<PinSummary, String> {
    let state = app.state::<AppState>();
    let (summary, handle) = {
        let mut pins = state.pins.lock().map_err(|_| "pins lock poisoned")?;
        pins.update_image(id, png_bytes.clone())?
    };

    let alive_handle = handle.filter(|h| state.platform.is_managed_pin_alive(*h));
    match alive_handle {
        Some(h) => {
            let _ = state.platform.update_managed_pin(h, png_bytes);
            if summary.pinned_on_screen {
                state.platform.set_managed_pin_visible(h, true);
            }
        }
        None if summary.pinned_on_screen => {
            if let Ok(h) = state.platform.spawn_managed_pin(
                summary.id,
                png_bytes,
                summary.screen_x,
                summary.screen_y,
                summary.scale,
                true,
                make_pin_callback(app.clone()),
            ) {
                if let Ok(mut pins) = state.pins.lock() {
                    pins.set_handle(id, h, true);
                }
            }
        }
        None => {}
    }

    notify_pins_changed(app);
    Ok(summary)
}

pub fn delete_pin(app: &AppHandle, id: u64) -> Result<(), String> {
    let state = app.state::<AppState>();
    let handle = {
        let mut pins = state.pins.lock().map_err(|_| "pins lock poisoned")?;
        pins.remove_pin(id)
    };
    if let Some(h) = handle {
        state.platform.destroy_managed_pin(h);
    }
    notify_pins_changed(app);
    Ok(())
}

pub fn set_all_pins_visible(app: &AppHandle, visible: bool) -> Result<Vec<PinSummary>, String> {
    let state = app.state::<AppState>();
    let ids = {
        let pins = state.pins.lock().map_err(|_| "pins lock poisoned")?;
        pins.all_ids()
    };
    for id in ids {
        let _ = set_pin_visible(app, id, visible);
    }
    let summaries = state
        .pins
        .lock()
        .map(|p| p.list_summaries())
        .unwrap_or_default();
    Ok(summaries)
}
