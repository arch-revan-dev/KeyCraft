//! Native Win32 translucent left-edge Folder Drop Zone shown automatically while dragging
//! any floating pinned screenshot on the desktop. Dropping a pin on the left edge tucks it
//! straight into the Pin Folder with zero clicks.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::mpsc;
use std::sync::OnceLock;

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, PostMessageW, RegisterClassW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, GWLP_USERDATA, HWND_TOPMOST, MSG, SM_CYSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_NCDESTROY, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const DZ_W: u32 = 64;
const DZ_H: u32 = 152;
const DROP_TRIGGER_PX: i32 = 48;
const DROP_EDGE_FORCE_PX: i32 = 14;

const WM_DZ_SHOW: u32 = WM_APP + 20;
const WM_DZ_HIDE: u32 = WM_APP + 21;

struct DropZoneState {
    normal_bgra: Vec<u8>,
    armed_bgra: Vec<u8>,
    pos_x: i32,
    pos_y: i32,
}

static DROP_ZONE_HWND: OnceLock<isize> = OnceLock::new();

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Returns true only when dragging a pin intentionally into the left-edge folder strip.
/// Protects pins already parked near the left edge from being accidentally swallowed on small nudges.
pub fn is_in_drop_zone(cursor_x: i32, drag_start_x: i32) -> bool {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    if cursor_x <= left + DROP_EDGE_FORCE_PX {
        return true;
    }
    drag_start_x > left + DROP_TRIGGER_PX + 8 && cursor_x <= left + DROP_TRIGGER_PX
}

fn render_dropzone_bgra(armed: bool) -> Vec<u8> {
    let mut pix = Pixmap::new(DZ_W, DZ_H).expect("dropzone pixmap");
    let w = DZ_W as f32;
    let h = DZ_H as f32;
    let pill_w = if armed { w - 4.0 } else { w - 16.0 };
    let r = 16.0_f32;

    // Right-rounded vertical pill flush against x = 0
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 2.0);
    pb.line_to(pill_w - r, 2.0);
    pb.quad_to(pill_w, 2.0, pill_w, 2.0 + r);
    pb.line_to(pill_w, h - 2.0 - r);
    pb.quad_to(pill_w, h - 2.0, pill_w - r, h - 2.0);
    pb.line_to(0.0, h - 2.0);
    pb.close();

    if let Some(path) = pb.finish() {
        let mut fill = Paint {
            anti_alias: true,
            ..Default::default()
        };
        if armed {
            fill.set_color(Color::from_rgba8(37, 99, 235, 232));
        } else {
            fill.set_color(Color::from_rgba8(20, 22, 30, 214));
        }
        pix.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);

        let mut border = Paint {
            anti_alias: true,
            ..Default::default()
        };
        if armed {
            border.set_color(Color::from_rgba8(147, 197, 253, 240));
        } else {
            border.set_color(Color::from_rgba8(96, 165, 250, 145));
        }
        let stroke = Stroke {
            width: if armed { 2.0 } else { 1.4 },
            ..Default::default()
        };
        pix.stroke_path(&path, &border, &stroke, Transform::identity(), None);
    }

    // Crisp vector folder icon centered inside pill
    let cx = pill_w * 0.5;
    let cy = h * 0.5;
    let fw = if armed { 26.0 } else { 22.0 };
    let fh = if armed { 20.0 } else { 17.0 };
    let fx = cx - fw * 0.5;
    let fy = cy - fh * 0.5;

    let mut fp = PathBuilder::new();
    fp.move_to(fx, fy + 3.0);
    fp.line_to(fx + fw * 0.38, fy + 3.0);
    fp.line_to(fx + fw * 0.48, fy + 6.5);
    fp.line_to(fx + fw, fy + 6.5);
    fp.line_to(fx + fw, fy + fh);
    fp.line_to(fx, fy + fh);
    fp.close();

    if let Some(folder_path) = fp.finish() {
        let mut fpaint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        if armed {
            fpaint.set_color(Color::from_rgba8(255, 255, 255, 245));
        } else {
            fpaint.set_color(Color::from_rgba8(96, 165, 250, 235));
        }
        let fstroke = Stroke {
            width: 2.0,
            ..Default::default()
        };
        pix.stroke_path(
            &folder_path,
            &fpaint,
            &fstroke,
            Transform::identity(),
            None,
        );
    }

    // Small inward arrow indicator inside the folder when armed
    if armed {
        let mut ap = PathBuilder::new();
        ap.move_to(cx + 6.0, cy + 2.0);
        ap.line_to(cx - 5.0, cy + 2.0);
        ap.move_to(cx - 1.0, cy - 2.0);
        ap.line_to(cx - 5.0, cy + 2.0);
        ap.line_to(cx - 1.0, cy + 6.0);
        if let Some(arrow) = ap.finish() {
            let mut apaint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            apaint.set_color(Color::from_rgba8(255, 255, 255, 250));
            let astroke = Stroke {
                width: 2.0,
                ..Default::default()
            };
            pix.stroke_path(&arrow, &apaint, &astroke, Transform::identity(), None);
        }
    }

    // Convert premultiplied RGBA -> BGRA for Win32 UpdateLayeredWindow
    let src = pix.data();
    let mut bgra = vec![0u8; src.len()];
    for (i, px) in src.as_chunks::<4>().0.iter().enumerate() {
        let o = i * 4;
        bgra[o] = px[2];
        bgra[o + 1] = px[1];
        bgra[o + 2] = px[0];
        bgra[o + 3] = px[3];
    }
    bgra
}

unsafe fn paint_layered(hwnd: HWND, state: &DropZoneState, armed: bool) {
    let bgra = if armed {
        &state.armed_bgra
    } else {
        &state.normal_bgra
    };
    let hdc_screen = GetDC(HWND::default());
    let hdc_mem = CreateCompatibleDC(hdc_screen);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: DZ_W as i32,
            biHeight: -(DZ_H as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    if let Ok(hbm) = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());
        }
        let old = SelectObject(hdc_mem, hbm);
        let dst_pt = POINT {
            x: state.pos_x,
            y: state.pos_y,
        };
        let size = SIZE {
            cx: DZ_W as i32,
            cy: DZ_H as i32,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            hdc_screen,
            Some(&dst_pt),
            Some(&size),
            hdc_mem,
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbm);
    }
    let _ = DeleteDC(hdc_mem);
    ReleaseDC(HWND::default(), hdc_screen);
}

unsafe extern "system" fn dz_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DropZoneState;
    match msg {
        WM_DZ_SHOW => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
                let screen_h = GetSystemMetrics(SM_CYSCREEN).max(400);
                state.pos_x = left;
                state.pos_y = top + (screen_h - DZ_H as i32) / 2;
                paint_layered(hwnd, state, wparam.0 != 0);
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
            LRESULT(0)
        }
        WM_DZ_HIDE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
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

fn ensure_drop_zone_hwnd() -> Option<HWND> {
    let raw = *DROP_ZONE_HWND.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<isize>(1);
        let spawned = std::thread::Builder::new()
            .name("keycraft-pin-dropzone".to_string())
            .spawn(move || {
                let class_name = to_wide("KeyCraftPinDropZoneClass");
                unsafe {
                    let hinstance = GetModuleHandleW(None).unwrap_or_default();
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(dz_wnd_proc),
                        hInstance: hinstance.into(),
                        lpszClassName: PCWSTR(class_name.as_ptr()),
                        ..Default::default()
                    };
                    let _ = RegisterClassW(&wc);

                    let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
                    let screen_h = GetSystemMetrics(SM_CYSCREEN).max(400);
                    let pos_y = (screen_h - DZ_H as i32) / 2;

                    let Ok(hwnd) = CreateWindowExW(
                        WS_EX_LAYERED
                            | WS_EX_TRANSPARENT
                            | WS_EX_TOPMOST
                            | WS_EX_NOACTIVATE
                            | WS_EX_TOOLWINDOW,
                        PCWSTR(class_name.as_ptr()),
                        PCWSTR::null(),
                        WS_POPUP,
                        left,
                        pos_y,
                        DZ_W as i32,
                        DZ_H as i32,
                        None,
                        None,
                        hinstance,
                        None,
                    ) else {
                        let _ = tx.send(0);
                        return;
                    };

                    let state = Box::new(DropZoneState {
                        normal_bgra: render_dropzone_bgra(false),
                        armed_bgra: render_dropzone_bgra(true),
                        pos_x: left,
                        pos_y,
                    });
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
                    let _ = tx.send(hwnd.0 as isize);

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            });
        if spawned.is_err() {
            return 0;
        }
        rx.recv().unwrap_or(0)
    });
    if raw == 0 {
        None
    } else {
        Some(HWND(raw as *mut core::ffi::c_void))
    }
}

pub fn show_drop_zone(armed: bool) {
    if let Some(hwnd) = ensure_drop_zone_hwnd() {
        let _ = unsafe { PostMessageW(hwnd, WM_DZ_SHOW, WPARAM(usize::from(armed)), LPARAM(0)) };
    }
}

pub fn hide_drop_zone() {
    if let Some(&raw) = DROP_ZONE_HWND.get() {
        if raw != 0 {
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            let _ = unsafe { PostMessageW(hwnd, WM_DZ_HIDE, WPARAM(0), LPARAM(0)) };
        }
    }
}
