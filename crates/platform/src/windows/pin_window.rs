//! Ironclad native Win32 always-on-top floating window for pinned screenshots.
//!
//! Features:
//! - Periodic `HWND_TOPMOST` reinforcement so windows never slip behind other apps
//! - Drag anywhere inside to move (`HTCAPTION`)
//! - Smooth corner & edge drag resizing with automatic aspect-ratio lock (`WM_SIZING`)
//! - Smooth mouse-wheel & `+`/`-`/`0` zoom (20%–400%)
//! - Double-click or `E` / `F2` to edit in KeyCraft's full annotation editor
//! - Right-click native context menu (Edit, Copy, Zoom, 100%, Tuck to Folder, Delete)
//! - `Esc` / `H` tucks safely into the Pin Folder instead of losing the screenshot
//! - Live hot-swap image updates, show/hide toggling, and zero WebView2 overhead (< 1 MB RAM)

use std::ffi::OsStr;
use std::io::Cursor;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FrameRect, InvalidateRect, SelectObject, SetBrushOrgEx,
    SetStretchBltMode, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    HALFTONE, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ADD, VK_CONTROL, VK_ESCAPE, VK_F2, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowLongW, GetWindowRect, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageTimeoutW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, GWL_EXSTYLE, GWLP_USERDATA,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, MF_SEPARATOR, MF_STRING, MSG,
    SMTO_ABORTIFHUNG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CLOSE, WM_DESTROY, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_MOUSEWHEEL, WM_MOVING, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_PAINT, WM_RBUTTONUP, WM_SIZING, WM_TIMER, WMSZ_BOTTOM,
    WMSZ_BOTTOMLEFT, WMSZ_LEFT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::windows::pin_dropzone;
use crate::{PinEventCallback, PinWindowEvent, PinWindowHandle, PlatformError, PlatformResult};

static OVERLAY_SUPPRESS_PINS: AtomicBool = AtomicBool::new(false);

pub fn set_overlay_suppress_pins(suppressed: bool) {
    OVERLAY_SUPPRESS_PINS.store(suppressed, Ordering::Release);
    if suppressed {
        pin_dropzone::hide_drop_zone();
    }
}

const FRAME_PAD: i32 = 2;
const RESIZE_GRAB_PX: i32 = 10;
const MIN_CONTENT_PX: i32 = 72;
const MAX_CONTENT_PX: i32 = 2400;
const MIN_SCALE: f32 = 0.2;
const MAX_SCALE: f32 = 4.0;
const DRAG_ACTIVATION_PX: i32 = 12;

const TOPMOST_TIMER_ID: usize = 1;
const TOPMOST_INTERVAL_MS: u32 = 1500;
const GEOMETRY_SAVE_TIMER_ID: usize = 2;
const GEOMETRY_SAVE_DEBOUNCE_MS: u32 = 300;

const WM_KC_PIN_UPDATE_IMAGE: u32 = WM_APP + 1;
const WM_KC_PIN_SET_VISIBLE: u32 = WM_APP + 2;
const WM_KC_PIN_DESTROY: u32 = WM_APP + 3;
const WM_KC_PIN_MOVE_AND_SHOW: u32 = WM_APP + 4;

const CMD_EDIT: usize = 1001;
const CMD_COPY: usize = 1002;
const CMD_ZOOM_IN: usize = 1003;
const CMD_ZOOM_OUT: usize = 1004;
const CMD_ZOOM_100: usize = 1005;
const CMD_TUCK: usize = 1006;
const CMD_DELETE: usize = 1007;

struct DecodedImage {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

struct PinState {
    id: u64,
    width: u32,
    height: u32,
    scale: f32,
    bgra: Vec<u8>,
    is_move_drag: bool,
    drag_moved: bool,
    drag_start_cursor: POINT,
    in_drop_zone: bool,
    menu_open: bool,
    on_event: PinEventCallback,
}

/// Compute aspect-ratio-preserving `(clamped_scale, total_w, total_h)` so extreme zooms never distort.
fn compute_scaled_dimensions(width: u32, height: u32, desired_scale: f32) -> (f32, i32, i32) {
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let min_by_px = (MIN_CONTENT_PX as f32 / w.min(h)).min(1.0);
    let max_by_px = (MAX_CONTENT_PX as f32 / w.max(h)).max(1.0);
    let eff_min = MIN_SCALE.max(min_by_px).min(max_by_px);
    let eff_max = MAX_SCALE.min(max_by_px).max(eff_min);
    let scale = desired_scale.clamp(eff_min, eff_max);
    let content_w = (w * scale).round().max(1.0) as i32;
    let content_h = (h * scale).round().max(1.0) as i32;
    (scale, content_w + FRAME_PAD * 2, content_h + FRAME_PAD * 2)
}

unsafe fn clamp_to_virtual_screen(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(640);
    let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(480);
    let margin = 48_i32.min(w / 2).min(h / 2).max(16);
    let min_x = vx - w + margin;
    let max_x = vx + vw - margin;
    let min_y = vy;
    let max_y = (vy + vh - margin).max(min_y);
    (x.clamp(min_x, max_x.max(min_x)), y.clamp(min_y, max_y))
}

unsafe fn cleanup_drag_ui(hwnd: HWND, state: &mut PinState) {
    if state.drag_moved || state.in_drop_zone {
        pin_dropzone::hide_drop_zone();
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
    }
    state.is_move_drag = false;
    state.drag_moved = false;
    state.in_drop_zone = false;
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn decode_png_to_bgra(png_bytes: &[u8]) -> PlatformResult<DecodedImage> {
    let decoder = png::Decoder::new(Cursor::new(png_bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| PlatformError::CaptureError(format!("pin PNG decode failed: {e}")))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| PlatformError::CaptureError(format!("pin PNG frame failed: {e}")))?;

    let width = info.width;
    let height = info.height;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => {
            for px in buf[..info.buffer_size()].as_chunks::<4>().0 {
                bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
        png::ColorType::Rgb => {
            for px in buf[..info.buffer_size()].as_chunks::<3>().0 {
                bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        _ => {
            return Err(PlatformError::CaptureError(
                "unsupported pinned PNG format".to_string(),
            ));
        }
    }

    Ok(DecodedImage {
        width,
        height,
        bgra,
    })
}

unsafe fn emit_geometry(hwnd: HWND, state: &PinState) {
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_ok() {
        (state.on_event)(PinWindowEvent::GeometryChanged {
            id: state.id,
            screen_x: rc.left,
            screen_y: rc.top,
            scale: state.scale,
        });
    }
}

unsafe fn apply_scale(
    hwnd: HWND,
    state: &mut PinState,
    next_scale: f32,
    anchor_center: bool,
    defer_persist: bool,
) {
    let (scale, total_w, total_h) = compute_scaled_dimensions(state.width, state.height, next_scale);
    state.scale = scale;

    let mut rc = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rc);
    let (next_x, next_y) = if anchor_center {
        let cx = (rc.left + rc.right) / 2;
        let cy = (rc.top + rc.bottom) / 2;
        clamp_to_virtual_screen(cx - total_w / 2, cy - total_h / 2, total_w, total_h)
    } else {
        (rc.left, rc.top)
    };

    let flags = if anchor_center {
        SWP_NOZORDER | SWP_NOACTIVATE
    } else {
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
    };
    let _ = SetWindowPos(
        hwnd,
        HWND::default(),
        next_x,
        next_y,
        total_w,
        total_h,
        flags,
    );
    let _ = InvalidateRect(hwnd, None, false);
    if defer_persist {
        // Coalesce high-frequency Precision Touchpad wheel ticks into one disk write
        let _ = SetTimer(hwnd, GEOMETRY_SAVE_TIMER_ID, GEOMETRY_SAVE_DEBOUNCE_MS, None);
    } else {
        let _ = KillTimer(hwnd, GEOMETRY_SAVE_TIMER_ID);
        emit_geometry(hwnd, state);
    }
}

unsafe fn show_context_menu(hwnd: HWND, state: &mut PinState) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };

    let lbl_edit = to_wide("Редактировать (Двойной клик)");
    let lbl_copy = to_wide("Копировать (Ctrl+C)");
    let lbl_zoom_in = to_wide("Увеличить (+15%)");
    let lbl_zoom_out = to_wide("Уменьшить (−15%)");
    let lbl_zoom_100 = to_wide("Исходный размер (100%)");
    let lbl_tuck = to_wide("Убрать в папочку (Esc)");
    let lbl_delete = to_wide("Удалить закреп навсегда");

    let _ = AppendMenuW(menu, MF_STRING, CMD_EDIT, PCWSTR(lbl_edit.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, CMD_COPY, PCWSTR(lbl_copy.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, CMD_ZOOM_IN, PCWSTR(lbl_zoom_in.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, CMD_ZOOM_OUT, PCWSTR(lbl_zoom_out.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, CMD_ZOOM_100, PCWSTR(lbl_zoom_100.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, CMD_TUCK, PCWSTR(lbl_tuck.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, CMD_DELETE, PCWSTR(lbl_delete.as_ptr()));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    state.menu_open = true;
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    )
    .0 as usize;
    state.menu_open = false;
    let _ = DestroyMenu(menu);

    match cmd {
        CMD_EDIT => (state.on_event)(PinWindowEvent::EditRequested(state.id)),
        CMD_COPY => (state.on_event)(PinWindowEvent::CopyRequested(state.id)),
        CMD_ZOOM_IN => apply_scale(hwnd, state, state.scale * 1.15, true, false),
        CMD_ZOOM_OUT => apply_scale(hwnd, state, state.scale / 1.15, true, false),
        CMD_ZOOM_100 => apply_scale(hwnd, state, 1.0, true, false),
        CMD_TUCK => {
            cleanup_drag_ui(hwnd, state);
            let _ = ShowWindow(hwnd, SW_HIDE);
            (state.on_event)(PinWindowEvent::TuckToFolder(state.id));
        }
        CMD_DELETE => (state.on_event)(PinWindowEvent::DeleteRequested(state.id)),
        _ => {}
    }
}

unsafe fn handle_sizing(state: &mut PinState, edge: u32, rc: &mut RECT) {
    let raw_w = (rc.right - rc.left - FRAME_PAD * 2).max(1) as f32;
    let raw_h = (rc.bottom - rc.top - FRAME_PAD * 2).max(1) as f32;

    let desired_scale = match edge {
        WMSZ_TOP | WMSZ_BOTTOM => raw_h / (state.height.max(1) as f32),
        _ => raw_w / (state.width.max(1) as f32),
    };
    let (scale, total_w, total_h) = compute_scaled_dimensions(state.width, state.height, desired_scale);

    match edge {
        WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT => rc.left = rc.right - total_w,
        _ => rc.right = rc.left + total_w,
    }
    match edge {
        WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT => rc.top = rc.bottom - total_h,
        _ => rc.bottom = rc.top + total_h,
    }

    state.scale = scale;
}

unsafe extern "system" fn pin_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PinState;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => {
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let left = x < rc.left + RESIZE_GRAB_PX;
                let right = x >= rc.right - RESIZE_GRAB_PX;
                let top = y < rc.top + RESIZE_GRAB_PX;
                let bottom = y >= rc.bottom - RESIZE_GRAB_PX;

                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCAPTION,
                };
                return LRESULT(hit as isize);
            }
            LRESULT(HTCAPTION as isize)
        }
        WM_NCLBUTTONDOWN => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                state.is_move_drag = (wparam.0 as u32) == HTCAPTION;
                state.drag_moved = false;
                state.in_drop_zone = false;
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    state.drag_start_cursor = pt;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ENTERSIZEMOVE => {
            // Do NOT show the drop zone yet — wait until actual drag movement >= DRAG_ACTIVATION_PX
            // so normal clicks and double-clicks never flash the left-edge folder strip.
            LRESULT(0)
        }
        WM_MOVING => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.is_move_drag {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok() {
                        if !state.drag_moved {
                            let dx = (pt.x - state.drag_start_cursor.x).abs();
                            let dy = (pt.y - state.drag_start_cursor.y).abs();
                            if dx >= DRAG_ACTIVATION_PX || dy >= DRAG_ACTIVATION_PX {
                                state.drag_moved = true;
                                let armed = pin_dropzone::is_in_drop_zone(
                                    pt.x,
                                    state.drag_start_cursor.x,
                                );
                                state.in_drop_zone = armed;
                                pin_dropzone::show_drop_zone(armed);
                                if armed {
                                    let _ = SetLayeredWindowAttributes(
                                        hwnd,
                                        COLORREF(0),
                                        150,
                                        LWA_ALPHA,
                                    );
                                }
                            }
                        } else {
                            let armed = pin_dropzone::is_in_drop_zone(
                                pt.x,
                                state.drag_start_cursor.x,
                            );
                            if armed != state.in_drop_zone {
                                state.in_drop_zone = armed;
                                pin_dropzone::show_drop_zone(armed);
                                let alpha = if armed { 150 } else { 255 };
                                let _ = SetLayeredWindowAttributes(
                                    hwnd,
                                    COLORREF(0),
                                    alpha,
                                    LWA_ALPHA,
                                );
                            }
                        }
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZING => {
            if !ptr.is_null() && lparam.0 != 0 {
                let state = &mut *ptr;
                let rc = &mut *(lparam.0 as *mut RECT);
                handle_sizing(state, wparam.0 as u32, rc);
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let was_tuck = state.is_move_drag && state.drag_moved && state.in_drop_zone;
                cleanup_drag_ui(hwnd, state);
                if was_tuck {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    (state.on_event)(PinWindowEvent::TuckToFolder(state.id));
                    return LRESULT(0);
                }
                emit_geometry(hwnd, state);
                if !OVERLAY_SUPPRESS_PINS.load(Ordering::Acquire) {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.is_move_drag {
                    cleanup_drag_ui(hwnd, state);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            // Never destroy the window on Alt+F4 — safely tuck into the Pin Folder instead
            if !ptr.is_null() {
                let state = &mut *ptr;
                cleanup_drag_ui(hwnd, state);
                let _ = ShowWindow(hwnd, SW_HIDE);
                (state.on_event)(PinWindowEvent::TuckToFolder(state.id));
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == GEOMETRY_SAVE_TIMER_ID {
                let _ = KillTimer(hwnd, GEOMETRY_SAVE_TIMER_ID);
                if !ptr.is_null() {
                    emit_geometry(hwnd, &*ptr);
                }
                return LRESULT(0);
            }
            // Only re-assert HWND_TOPMOST if Windows actually stripped WS_EX_TOPMOST!
            // This prevents multiple simultaneous pins from fighting each other's Z-order
            // or jumping on top of open right-click context menus.
            if wparam.0 == TOPMOST_TIMER_ID
                && !OVERLAY_SUPPRESS_PINS.load(Ordering::Acquire)
                && IsWindowVisible(hwnd).as_bool()
            {
                let menu_open = !ptr.is_null() && (*ptr).menu_open;
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if !menu_open && (ex & WS_EX_TOPMOST.0) == 0 {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        // Double-click opens this pin directly in the KeyCraft Editor
        WM_LBUTTONDBLCLK | WM_NCLBUTTONDBLCLK => {
            if !ptr.is_null() {
                let state = &*ptr;
                (state.on_event)(PinWindowEvent::EditRequested(state.id));
            }
            LRESULT(0)
        }
        // Right-click opens rich Russian context menu (never accidentally deletes!)
        WM_RBUTTONUP | WM_NCRBUTTONUP => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                show_context_menu(hwnd, state);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let ctrl = GetKeyState(i32::from(VK_CONTROL.0)) < 0;
                let vk = wparam.0;
                if vk == usize::from(VK_ESCAPE.0) || (!ctrl && vk == usize::from(b'H')) {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    (state.on_event)(PinWindowEvent::TuckToFolder(state.id));
                    return LRESULT(0);
                } else if ctrl && vk == usize::from(b'C') {
                    (state.on_event)(PinWindowEvent::CopyRequested(state.id));
                    return LRESULT(0);
                } else if vk == usize::from(VK_F2.0) || (!ctrl && vk == usize::from(b'E')) {
                    (state.on_event)(PinWindowEvent::EditRequested(state.id));
                    return LRESULT(0);
                } else if vk == usize::from(VK_OEM_PLUS.0) || vk == usize::from(VK_ADD.0) {
                    apply_scale(hwnd, state, state.scale * 1.12, true, false);
                    return LRESULT(0);
                } else if vk == usize::from(VK_OEM_MINUS.0) || vk == usize::from(VK_SUBTRACT.0) {
                    apply_scale(hwnd, state, state.scale / 1.12, true, false);
                    return LRESULT(0);
                } else if vk == usize::from(b'0') {
                    apply_scale(hwnd, state, 1.0, true, false);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let is_pinch = (wparam.0 & 0x0008) != 0; // MK_CONTROL (Precision Touchpad pinch)
                let delta = (((wparam.0 >> 16) as i16) as f32 / 120.0).clamp(-2.5, 2.5);
                let base = if is_pinch { 1.25_f32 } else { 1.12_f32 };
                let factor = if delta >= 0.0 {
                    base.powf(delta)
                } else {
                    1.0 / base.powf(-delta)
                };
                apply_scale(hwnd, state, state.scale * factor, true, true);
            }
            LRESULT(0)
        }
        WM_KC_PIN_UPDATE_IMAGE => {
            if lparam.0 != 0 {
                let payload = Box::from_raw(lparam.0 as *mut DecodedImage);
                if !ptr.is_null() {
                    let state = &mut *ptr;
                    state.width = payload.width;
                    state.height = payload.height;
                    state.bgra = payload.bgra;
                    let (scale, total_w, total_h) =
                        compute_scaled_dimensions(state.width, state.height, state.scale);
                    state.scale = scale;
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        0,
                        0,
                        total_w,
                        total_h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_KC_PIN_SET_VISIBLE => {
            if wparam.0 != 0 && !OVERLAY_SUPPRESS_PINS.load(Ordering::Acquire) {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = InvalidateRect(hwnd, None, false);
            } else {
                if !ptr.is_null() {
                    cleanup_drag_ui(hwnd, &mut *ptr);
                }
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_KC_PIN_MOVE_AND_SHOW => {
            let req_x = wparam.0 as i32;
            let req_y = lparam.0 as i32;
            let mut rc = RECT::default();
            let (win_w, win_h) = if GetWindowRect(hwnd, &mut rc).is_ok() {
                ((rc.right - rc.left).max(64), (rc.bottom - rc.top).max(64))
            } else {
                (320, 200)
            };
            let (x, y) = clamp_to_virtual_screen(req_x, req_y, win_w, win_h);
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            if !OVERLAY_SUPPRESS_PINS.load(Ordering::Acquire) {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = InvalidateRect(hwnd, None, false);
            } else {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if !ptr.is_null() {
                emit_geometry(hwnd, &*ptr);
            }
            LRESULT(0)
        }
        WM_KC_PIN_DESTROY => {
            if !ptr.is_null() {
                cleanup_drag_ui(hwnd, &mut *ptr);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                let state = &*ptr;
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let full_w = (rc.right - rc.left).max(1);
                let full_h = (rc.bottom - rc.top).max(1);
                let dst_w = (full_w - FRAME_PAD * 2).max(1);
                let dst_h = (full_h - FRAME_PAD * 2).max(1);

                // Double-buffered offscreen paint for zero-flicker resizing and wheel zoom
                let mem_dc = CreateCompatibleDC(hdc);
                let mem_bm = CreateCompatibleBitmap(hdc, full_w, full_h);
                let target_dc = if !mem_dc.is_invalid() && !mem_bm.is_invalid() {
                    let old_bm = SelectObject(mem_dc, mem_bm);
                    let bmi = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: state.width as i32,
                            biHeight: -(state.height as i32),
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    SetStretchBltMode(mem_dc, HALFTONE);
                    let _ = SetBrushOrgEx(mem_dc, 0, 0, None);
                    StretchDIBits(
                        mem_dc,
                        FRAME_PAD,
                        FRAME_PAD,
                        dst_w,
                        dst_h,
                        0,
                        0,
                        state.width as i32,
                        state.height as i32,
                        Some(state.bgra.as_ptr().cast()),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );

                    // Crisp 2px studio blue + dark inner hairline frame
                    let outer_brush = CreateSolidBrush(COLORREF(0x00FF_8B4F));
                    let _ = FrameRect(mem_dc, &rc, outer_brush);
                    let _ = DeleteObject(outer_brush);

                    let inner_rc = RECT {
                        left: rc.left + 1,
                        top: rc.top + 1,
                        right: (rc.right - 1).max(rc.left + 1),
                        bottom: (rc.bottom - 1).max(rc.top + 1),
                    };
                    let inner_brush = CreateSolidBrush(COLORREF(0x001E_1916));
                    let _ = FrameRect(mem_dc, &inner_rc, inner_brush);
                    let _ = DeleteObject(inner_brush);

                    let _ = BitBlt(hdc, 0, 0, full_w, full_h, mem_dc, 0, 0, SRCCOPY);
                    let _ = SelectObject(mem_dc, old_bm);
                    true
                } else {
                    false
                };
                if !mem_bm.is_invalid() {
                    let _ = DeleteObject(mem_bm);
                }
                if !mem_dc.is_invalid() {
                    let _ = DeleteDC(mem_dc);
                }
                if !target_dc {
                    let bmi = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: state.width as i32,
                            biHeight: -(state.height as i32),
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    SetStretchBltMode(hdc, HALFTONE);
                    let _ = SetBrushOrgEx(hdc, 0, 0, None);
                    StretchDIBits(
                        hdc,
                        FRAME_PAD,
                        FRAME_PAD,
                        dst_w,
                        dst_h,
                        0,
                        0,
                        state.width as i32,
                        state.height as i32,
                        Some(state.bgra.as_ptr().cast()),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                cleanup_drag_ui(hwnd, &mut *ptr);
            }
            let _ = KillTimer(hwnd, TOPMOST_TIMER_ID);
            let _ = KillTimer(hwnd, GEOMETRY_SAVE_TIMER_ID);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn spawn_managed_pin(
    pin_id: u64,
    png_bytes: Vec<u8>,
    screen_x: i32,
    screen_y: i32,
    scale: f32,
    initially_visible: bool,
    on_event: PinEventCallback,
) -> PlatformResult<PinWindowHandle> {
    let decoded = decode_png_to_bgra(&png_bytes)?;
    let (init_scale, init_w, init_h) = compute_scaled_dimensions(decoded.width, decoded.height, scale);

    let (tx, rx) = mpsc::sync_channel::<Result<isize, String>>(1);

    std::thread::Builder::new()
        .name(format!("keycraft-pin-{pin_id}"))
        .spawn(move || {
            let class_name = to_wide("KeyCraftManagedPinClass");
            let title = to_wide(&format!("KeyCraft Закреп #{pin_id}"));

            unsafe {
                let (clamped_x, clamped_y) = clamp_to_virtual_screen(
                    screen_x - FRAME_PAD,
                    screen_y - FRAME_PAD,
                    init_w,
                    init_h,
                );
                let hinstance = GetModuleHandleW(None).unwrap_or_default();
                let wc = WNDCLASSW {
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(pin_wnd_proc),
                    hInstance: hinstance.into(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: PCWSTR(class_name.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);

                let Ok(hwnd) = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP,
                    clamped_x,
                    clamped_y,
                    init_w,
                    init_h,
                    None,
                    None,
                    hinstance,
                    None,
                ) else {
                    let _ = tx.send(Err("CreateWindowExW failed for pin window".to_string()));
                    return;
                };

                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                let state = Box::new(PinState {
                    id: pin_id,
                    width: decoded.width,
                    height: decoded.height,
                    scale: init_scale,
                    bgra: decoded.bgra,
                    is_move_drag: false,
                    drag_moved: false,
                    drag_start_cursor: POINT::default(),
                    in_drop_zone: false,
                    menu_open: false,
                    on_event,
                });
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
                let _ = SetTimer(hwnd, TOPMOST_TIMER_ID, TOPMOST_INTERVAL_MS, None);

                if initially_visible && !OVERLAY_SUPPRESS_PINS.load(Ordering::Acquire) {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }

                let _ = tx.send(Ok(hwnd.0 as isize));

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        })
        .map_err(|e| PlatformError::OsError(e.to_string()))?;

    let hwnd_raw = rx
        .recv()
        .map_err(|_| PlatformError::OsError("pin window thread terminated early".to_string()))?
        .map_err(PlatformError::OsError)?;

    Ok(PinWindowHandle(hwnd_raw))
}

pub fn update_managed_pin(handle: PinWindowHandle, png_bytes: Vec<u8>) -> PlatformResult<()> {
    let decoded = decode_png_to_bgra(&png_bytes)?;
    let raw_ptr = Box::into_raw(Box::new(decoded));
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let sent = unsafe {
        PostMessageW(
            hwnd,
            WM_KC_PIN_UPDATE_IMAGE,
            WPARAM(0),
            LPARAM(raw_ptr as isize),
        )
    };
    if sent.is_err() {
        unsafe {
            drop(Box::from_raw(raw_ptr));
        }
    }
    Ok(())
}

pub fn set_managed_pin_visible(handle: PinWindowHandle, visible: bool) {
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let _ = unsafe {
        PostMessageW(
            hwnd,
            WM_KC_PIN_SET_VISIBLE,
            WPARAM(usize::from(visible)),
            LPARAM(0),
        )
    };
}

pub fn set_managed_pin_visible_sync(handle: PinWindowHandle, visible: bool) {
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let mut _res = 0usize;
    let _ = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_KC_PIN_SET_VISIBLE,
            WPARAM(usize::from(visible)),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            120,
            Some(&mut _res),
        )
    };
}

pub fn is_managed_pin_alive(handle: PinWindowHandle) -> bool {
    if handle.0 == 0 {
        return false;
    }
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    unsafe { IsWindow(hwnd).as_bool() }
}

pub fn move_and_show_managed_pin(handle: PinWindowHandle, screen_x: i32, screen_y: i32) {
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let _ = unsafe {
        PostMessageW(
            hwnd,
            WM_KC_PIN_MOVE_AND_SHOW,
            WPARAM(screen_x as usize),
            LPARAM(screen_y as isize),
        )
    };
}

pub fn destroy_managed_pin(handle: PinWindowHandle) {
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let _ = unsafe { PostMessageW(hwnd, WM_KC_PIN_DESTROY, WPARAM(0), LPARAM(0)) };
}

pub fn spawn_pinned_screenshot(
    png_bytes: Vec<u8>,
    screen_x: i32,
    screen_y: i32,
) -> PlatformResult<()> {
    let _ = spawn_managed_pin(0, png_bytes, screen_x, screen_y, 1.0, true, Arc::new(|_| {}))?;
    Ok(())
}
