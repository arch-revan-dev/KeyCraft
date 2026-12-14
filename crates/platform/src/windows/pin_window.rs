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
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FrameRect, InvalidateRect,
    SetBrushOrgEx, SetStretchBltMode, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ADD, VK_CONTROL, VK_ESCAPE, VK_F2, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, GWLP_USERDATA, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_DESTROY, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_MOUSEWHEEL, WM_MOVING, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
    WM_NCRBUTTONUP, WM_PAINT, WM_RBUTTONUP, WM_SIZING, WM_TIMER, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT,
    WMSZ_LEFT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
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
const RESIZE_GRAB_PX: i32 = 8;
const MIN_CONTENT_PX: i32 = 72;
const MAX_CONTENT_PX: i32 = 2400;
const MIN_SCALE: f32 = 0.2;
const MAX_SCALE: f32 = 4.0;

const TOPMOST_TIMER_ID: usize = 1;
const TOPMOST_INTERVAL_MS: u32 = 1500;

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
    in_drop_zone: bool,
    on_event: PinEventCallback,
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
            for px in buf[..info.buffer_size()].chunks_exact(4) {
                bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
        png::ColorType::Rgb => {
            for px in buf[..info.buffer_size()].chunks_exact(3) {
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

unsafe fn apply_scale(hwnd: HWND, state: &mut PinState, next_scale: f32) {
    state.scale = next_scale.clamp(MIN_SCALE, MAX_SCALE);
    let content_w = ((state.width as f32) * state.scale)
        .round()
        .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32) as i32;
    let content_h = ((state.height as f32) * state.scale)
        .round()
        .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32) as i32;
    let total_w = content_w + FRAME_PAD * 2;
    let total_h = content_h + FRAME_PAD * 2;

    let mut rc = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rc);
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        rc.left,
        rc.top,
        total_w,
        total_h,
        SWP_NOMOVE | SWP_NOACTIVATE,
    );
    let _ = InvalidateRect(hwnd, None, false);
    emit_geometry(hwnd, state);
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
    let _ = DestroyMenu(menu);

    match cmd {
        CMD_EDIT => (state.on_event)(PinWindowEvent::EditRequested(state.id)),
        CMD_COPY => (state.on_event)(PinWindowEvent::CopyRequested(state.id)),
        CMD_ZOOM_IN => apply_scale(hwnd, state, state.scale * 1.15),
        CMD_ZOOM_OUT => apply_scale(hwnd, state, state.scale / 1.15),
        CMD_ZOOM_100 => apply_scale(hwnd, state, 1.0),
        CMD_TUCK => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            (state.on_event)(PinWindowEvent::TuckToFolder(state.id));
        }
        CMD_DELETE => (state.on_event)(PinWindowEvent::DeleteRequested(state.id)),
        _ => {}
    }
}

unsafe fn handle_sizing(state: &mut PinState, edge: u32, rc: &mut RECT) {
    let aspect = (state.width.max(1) as f32) / (state.height.max(1) as f32);
    let raw_w = (rc.right - rc.left - FRAME_PAD * 2).clamp(MIN_CONTENT_PX, MAX_CONTENT_PX);
    let raw_h = (rc.bottom - rc.top - FRAME_PAD * 2).clamp(MIN_CONTENT_PX, MAX_CONTENT_PX);

    let (target_w, target_h) = match edge {
        WMSZ_TOP | WMSZ_BOTTOM => {
            let w = ((raw_h as f32) * aspect)
                .round()
                .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32) as i32;
            (w, raw_h)
        }
        _ => {
            let h = ((raw_w as f32) / aspect)
                .round()
                .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32) as i32;
            (raw_w, h)
        }
    };

    let total_w = target_w + FRAME_PAD * 2;
    let total_h = target_h + FRAME_PAD * 2;

    match edge {
        WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT => rc.left = rc.right - total_w,
        _ => rc.right = rc.left + total_w,
    }
    match edge {
        WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT => rc.top = rc.bottom - total_h,
        _ => rc.bottom = rc.top + total_h,
    }

    state.scale = ((target_w as f32) / (state.width.max(1) as f32)).clamp(MIN_SCALE, MAX_SCALE);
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
                state.in_drop_zone = false;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ENTERSIZEMOVE => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.is_move_drag {
                    state.in_drop_zone = false;
                    pin_dropzone::show_drop_zone(false);
                }
            }
            LRESULT(0)
        }
        WM_MOVING => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if state.is_move_drag {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok() {
                        let armed = pin_dropzone::is_in_drop_zone(pt.x);
                        if armed != state.in_drop_zone {
                            state.in_drop_zone = armed;
                            pin_dropzone::show_drop_zone(armed);
                            let alpha = if armed { 150 } else { 255 };
                            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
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
                let was_move = state.is_move_drag;
                let was_armed = state.in_drop_zone;
                state.is_move_drag = false;
                state.in_drop_zone = false;
                if was_move {
                    pin_dropzone::hide_drop_zone();
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                }
                if was_move && was_armed {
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
        WM_TIMER => {
            if wparam.0 == TOPMOST_TIMER_ID
                && !OVERLAY_SUPPRESS_PINS.load(Ordering::Acquire)
                && IsWindowVisible(hwnd).as_bool()
            {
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
                    apply_scale(hwnd, state, state.scale * 1.12);
                    return LRESULT(0);
                } else if vk == usize::from(VK_OEM_MINUS.0) || vk == usize::from(VK_SUBTRACT.0) {
                    apply_scale(hwnd, state, state.scale / 1.12);
                    return LRESULT(0);
                } else if vk == usize::from(b'0') {
                    apply_scale(hwnd, state, 1.0);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                let factor = if delta >= 0.0 {
                    1.1_f32.powf(delta)
                } else {
                    1.0 / 1.1_f32.powf(-delta)
                };
                apply_scale(hwnd, state, state.scale * factor);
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
                    let content_w = ((state.width as f32) * state.scale)
                        .round()
                        .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32)
                        as i32;
                    let content_h = ((state.height as f32) * state.scale)
                        .round()
                        .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32)
                        as i32;
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        content_w + FRAME_PAD * 2,
                        content_h + FRAME_PAD * 2,
                        SWP_NOMOVE | SWP_NOACTIVATE,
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
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_KC_PIN_MOVE_AND_SHOW => {
            let x = wparam.0 as i32;
            let y = lparam.0 as i32;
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
                    HWND_TOPMOST,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_KC_PIN_DESTROY => {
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

                // Crisp 2px studio blue + dark inner hairline frame
                let outer_brush = CreateSolidBrush(COLORREF(0x00FF_8B4F));
                let _ = FrameRect(hdc, &rc, outer_brush);
                let _ = DeleteObject(outer_brush);

                let inner_rc = RECT {
                    left: rc.left + 1,
                    top: rc.top + 1,
                    right: (rc.right - 1).max(rc.left + 1),
                    bottom: (rc.bottom - 1).max(rc.top + 1),
                };
                let inner_brush = CreateSolidBrush(COLORREF(0x001E_1916));
                let _ = FrameRect(hdc, &inner_rc, inner_brush);
                let _ = DeleteObject(inner_brush);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TOPMOST_TIMER_ID);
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
    let init_scale = scale.clamp(MIN_SCALE, MAX_SCALE);
    let init_w = ((decoded.width as f32) * init_scale)
        .round()
        .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32) as i32
        + FRAME_PAD * 2;
    let init_h = ((decoded.height as f32) * init_scale)
        .round()
        .clamp(MIN_CONTENT_PX as f32, MAX_CONTENT_PX as f32) as i32
        + FRAME_PAD * 2;

    let (tx, rx) = mpsc::sync_channel::<Result<isize, String>>(1);

    std::thread::Builder::new()
        .name(format!("keycraft-pin-{pin_id}"))
        .spawn(move || {
            let class_name = to_wide("KeyCraftManagedPinClass");
            let title = to_wide(&format!("KeyCraft Закреп #{pin_id}"));

            unsafe {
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
                    screen_x,
                    screen_y,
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
                    in_drop_zone: false,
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
