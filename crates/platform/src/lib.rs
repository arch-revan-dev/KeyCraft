//! Clean cross-platform OS abstraction layer (`PlatformBackend`) for KeyCraft.
//!
//! Primary production implementation: Windows 11 (`src/windows/`).
//! Typed, non-panicking architectural modules prepared for macOS 14+ (`src/macos/`)
//! and Linux X11/Wayland (`src/linux/`).

use crossbeam_channel::Receiver;
use keycraft_core_engine::Language;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "linux")]
pub mod linux;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("platform operation is not supported on this OS yet: {0}")]
    UnsupportedPlatform(&'static str),
    #[error("OS API error: {0}")]
    OsError(String),
    #[error("capture failed: {0}")]
    CaptureError(String),
    #[error("clipboard error: {0}")]
    ClipboardError(String),
}

pub type PlatformResult<T> = Result<T, PlatformError>;

/// Screen-space rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Active window & security context snapshot cached by the focus monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusContext {
    pub process_name: String,
    pub window_title: String,
    pub is_password_field: bool,
    pub layout: Language,
    pub caret_pos: Option<(i32, i32)>,
}

impl Default for FocusContext {
    fn default() -> Self {
        Self {
            process_name: String::new(),
            window_title: String::new(),
            is_password_field: false,
            layout: Language::En,
            caret_pos: None,
        }
    }
}

/// Summary of a running desktop application for the App Rules picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningAppInfo {
    pub process_name: String,
    pub window_title: String,
}

/// Raw low-level events pushed from the OS hook thread into the daemon channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformEvent {
    KeyDown {
        vk_code: u32,
        scan_code: u32,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
        caps_lock: bool,
    },
    KeyUp {
        vk_code: u32,
        was_lone_tap: bool,
    },
    MouseClick,
    FocusChanged(FocusContext),
    LayoutChanged(Language),
    ScreenshotHotkey(String),
}

/// Captured RGBA image buffer plus virtual screen origin and window rects for snap capture.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub png_bytes: Vec<u8>,
    pub active_window_rect: Option<ScreenRect>,
    pub visible_windows: Vec<ScreenRect>,
}

/// Callback type used to transform selected text in-place via clipboard.
pub type SelectionTransform<'a> = &'a dyn Fn(&str) -> Option<(String, Option<Language>)>;

/// Opaque handle to a managed native pinned screenshot window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PinWindowHandle(pub isize);

/// User interaction events emitted from an ironclad floating pinned screenshot window.
#[derive(Debug, Clone)]
pub enum PinWindowEvent {
    EditRequested(u64),
    CopyRequested(u64),
    TuckToFolder(u64),
    DeleteRequested(u64),
    GeometryChanged {
        id: u64,
        screen_x: i32,
        screen_y: i32,
        scale: f32,
    },
}

pub type PinEventCallback = std::sync::Arc<dyn Fn(PinWindowEvent) + Send + Sync>;

/// Unified platform trait implemented by Windows 11 (and future macOS / Linux backends).
pub trait PlatformBackend: Send + Sync {
    /// Start low-level keyboard/mouse hooks and focus monitoring, returning an event receiver.
    fn start_hooks(&self) -> PlatformResult<Receiver<PlatformEvent>>;

    /// Stop background hooks cleanly.
    fn stop_hooks(&self);

    /// Read latest cached focus & password-field state (lock-free / sub-microsecond).
    fn current_focus(&self) -> FocusContext;

    /// Query current active input language of the foreground thread.
    fn current_layout(&self) -> Language;

    /// Translate a virtual key + scan code into a Unicode character and active layout OFF the hook thread.
    fn resolve_key(
        &self,
        _vk_code: u32,
        _scan_code: u32,
        _shift: bool,
        _caps_lock: bool,
    ) -> (Option<char>, Language) {
        (None, self.current_layout())
    }

    /// Switch the foreground window's keyboard layout (`RU` / `EN`).
    fn set_layout(&self, layout: Language) -> PlatformResult<()>;

    /// Atomically erase `backspace_count` characters and inject UTF-8 `text`
    /// using synthetic markers so the hook never recurses.
    fn replace_text(
        &self,
        backspace_count: usize,
        text: &str,
        switch_layout: Option<Language>,
    ) -> PlatformResult<()>;

    /// Insert text without backspacing (used for smart list continuation).
    fn insert_text(&self, text: &str) -> PlatformResult<()>;

    /// Copy current selection via synthetic `Ctrl+C`, transform it with `transform`,
    /// paste back via `Ctrl+V`, and restore prior clipboard text. Returns `Ok(true)` if selection existed.
    fn transform_selection(&self, transform: SelectionTransform<'_>) -> PlatformResult<bool>;

    /// Read current text selection via synthetic `Ctrl+C` (restoring prior clipboard) for "Add to dictionary".
    fn read_selection_text(&self) -> PlatformResult<Option<String>>;

    /// Show lightweight native layout badge (`RU` / `EN`) near caret/cursor for `duration_ms`.
    fn show_caret_badge(&self, layout: Language, duration_ms: u32);

    /// Capture entire virtual desktop (multi-monitor, DPI-aware) as PNG + window geometry.
    fn capture_virtual_screen(&self) -> PlatformResult<CapturedFrame>;

    /// Copy PNG image bytes to the OS clipboard as lossless bitmap/PNG.
    fn copy_png_to_clipboard(&self, png_bytes: &[u8]) -> PlatformResult<()>;

    /// Open a lightweight native always-on-top floating window displaying a pinned PNG screenshot.
    fn pin_screenshot(&self, png_bytes: Vec<u8>, screen_x: i32, screen_y: i32) -> PlatformResult<()>;

    /// Spawn a managed ironclad always-on-top pinned screenshot window with resize, zoom, menu & edit hooks.
    #[allow(clippy::too_many_arguments)]
    fn spawn_managed_pin(
        &self,
        _pin_id: u64,
        _png_bytes: Vec<u8>,
        _screen_x: i32,
        _screen_y: i32,
        _scale: f32,
        _initially_visible: bool,
        _on_event: PinEventCallback,
    ) -> PlatformResult<PinWindowHandle> {
        Err(PlatformError::UnsupportedPlatform("managed pin window"))
    }

    /// Replace the live image displayed inside an existing managed pinned screenshot window.
    fn update_managed_pin(
        &self,
        _handle: PinWindowHandle,
        _png_bytes: Vec<u8>,
    ) -> PlatformResult<()> {
        Ok(())
    }

    /// Show (always-on-top) or hide (tuck to folder) an existing managed pinned screenshot window.
    fn set_managed_pin_visible(&self, _handle: PinWindowHandle, _visible: bool) {}

    /// Synchronously show or hide an existing managed pinned screenshot window (waits for WndProc).
    fn set_managed_pin_visible_sync(&self, handle: PinWindowHandle, visible: bool) {
        self.set_managed_pin_visible(handle, visible);
    }

    /// Check whether a managed pinned screenshot window handle is still alive.
    fn is_managed_pin_alive(&self, _handle: PinWindowHandle) -> bool {
        true
    }

    /// Move an existing managed pinned screenshot window to `(screen_x, screen_y)` and show it on top.
    fn move_and_show_managed_pin(
        &self,
        _handle: PinWindowHandle,
        _screen_x: i32,
        _screen_y: i32,
    ) {
    }

    /// Suppress periodic topmost re-assertion on floating pins while the screenshot overlay is open.
    fn set_pins_suppressed_for_overlay(&self, _suppressed: bool) {}

    /// Permanently destroy an existing managed pinned screenshot window.
    fn destroy_managed_pin(&self, _handle: PinWindowHandle) {}

    /// Enumerate visible desktop windows for the App Rules picker.
    fn list_running_apps(&self) -> Vec<RunningAppInfo>;

    /// Enable or disable OS autostart for the current executable.
    fn set_autostart(&self, enabled: bool) -> PlatformResult<()>;

    /// Check whether OS autostart is currently enabled.
    fn is_autostart_enabled(&self) -> bool;

    /// Register or unregister global OS screenshot hotkeys (`RegisterHotKey` on Windows).
    /// Returns a list of any registration warnings (empty if all succeeded).
    fn sync_screenshot_hotkeys(
        &self,
        enabled: bool,
        region: &str,
        window: &str,
        fullscreen: &str,
    ) -> Vec<String>;

    /// Check whether Windows 11's built-in Snipping Tool is currently hijacking `PrintScreen`.
    fn is_os_snipping_prtsc_enabled(&self) -> bool;

    /// Toggle Windows 11's `PrintScreenKeyForSnippingEnabled` setting so `PrintScreen` is freed for KeyCraft.
    fn set_os_snipping_prtsc_enabled(&self, enabled: bool) -> PlatformResult<()>;

    /// Report whether low-level `(keyboard_hook_active, mouse_hook_active)` succeeded.
    fn hooks_active(&self) -> (bool, bool) {
        (true, true)
    }
}

/// Control signals delivered from a secondary launch to the primary KeyCraft daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleInstanceSignal {
    ShowSettings,
    Quit,
}

/// Result of acquiring the per-session single-instance mutex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleInstanceStatus {
    Primary,
    SignaledExisting,
}

/// Ensure only a single KeyCraft daemon instance runs per user session.
/// Secondary launches automatically signal the primary instance to open its Settings window.
pub fn acquire_single_instance_guard() -> SingleInstanceStatus {
    #[cfg(target_os = "windows")]
    {
        windows::autostart::acquire_single_instance()
    }
    #[cfg(not(target_os = "windows"))]
    {
        SingleInstanceStatus::Primary
    }
}

/// Listen for `ShowSettings` / `Quit` signals from secondary launches (0-CPU wait thread).
pub fn spawn_single_instance_listener<F>(on_signal: F)
where
    F: Fn(SingleInstanceSignal) + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        windows::autostart::spawn_single_instance_listener(on_signal);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = on_signal;
    }
}

/// Release the single-instance mutex before spawning an updated binary.
pub fn release_single_instance_guard() {
    #[cfg(target_os = "windows")]
    {
        windows::autostart::release_single_instance();
    }
}

/// Perform an HTTPS GET request using the native OS HTTP stack (WinHTTP on Windows).
pub fn https_get_bytes(
    url: &str,
    max_bytes: usize,
    accept_header: Option<&str>,
    user_agent: &str,
) -> PlatformResult<Vec<u8>> {
    #[cfg(target_os = "windows")]
    {
        windows::http::https_get_bytes(url, max_bytes, accept_header, user_agent)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (url, max_bytes, accept_header, user_agent);
        Err(PlatformError::UnsupportedPlatform("https_get_bytes"))
    }
}

/// Atomically replace the running executable with verified bytes and spawn the new binary.
pub fn replace_current_exe_and_spawn(
    new_exe_bytes: &[u8],
    silent_restart: bool,
) -> PlatformResult<()> {
    #[cfg(target_os = "windows")]
    {
        windows::http::replace_current_exe_and_spawn(new_exe_bytes, silent_restart)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (new_exe_bytes, silent_restart);
        Err(PlatformError::UnsupportedPlatform("replace_current_exe_and_spawn"))
    }
}

/// Remove leftover `.old`/`.new` update files from a previous self-update.
pub fn cleanup_old_update_files() {
    #[cfg(target_os = "windows")]
    {
        windows::http::cleanup_old_update_files();
    }
}

/// Refresh the OS autostart path to the current executable (with `--autostart`) if autostart is enabled.
pub fn sync_autostart_path_if_enabled() {
    #[cfg(target_os = "windows")]
    {
        windows::autostart::sync_autostart_path_if_enabled();
    }
}

/// Returns `true` when the desktop shell (`explorer.exe`) runs at a higher integrity level than KeyCraft.
pub fn is_lower_integrity_than_shell() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::autostart::is_lower_integrity_than_shell()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Re-launch the current executable via the documented OS elevation prompt (`runas` on Windows).
pub fn relaunch_elevated() -> PlatformResult<()> {
    #[cfg(target_os = "windows")]
    {
        windows::autostart::relaunch_elevated()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err(PlatformError::UnsupportedPlatform("relaunch_elevated"))
    }
}

/// Construct the native backend for the current target OS.
pub fn create_platform_backend() -> PlatformResult<Box<dyn PlatformBackend>> {
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WindowsBackend::new()?))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::MacOsBackend::new()))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(linux::LinuxBackend::new()))
    }
}
