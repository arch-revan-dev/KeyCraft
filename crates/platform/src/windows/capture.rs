//! Offline DPI-aware screen capture (DXGI Desktop Duplication + seamless GDI BitBlt fallback)
//! and DWM extended window-frame enumeration for active-window / hover-snap screenshots.

use std::ptr;

use windows::core::Interface;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIResource, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    IsIconic, IsWindowVisible, GWL_EXSTYLE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_TOOLWINDOW,
};

use crate::{CapturedFrame, PlatformError, PlatformResult, ScreenRect};

/// Write a 54-byte top-down 32-bit BGRA BMP header into `header[..54]`.
fn write_bmp_header(header: &mut [u8; 54], width: u32, height: u32, pixel_bytes: u32) {
    let file_size = 54u32.saturating_add(pixel_bytes);
    // BITMAPFILEHEADER (14 bytes)
    header[0..2].copy_from_slice(b"BM");
    header[2..6].copy_from_slice(&file_size.to_le_bytes());
    header[6..10].copy_from_slice(&0u32.to_le_bytes());
    header[10..14].copy_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes, top-down negative height, BI_RGB 32-bit BGRA)
    header[14..18].copy_from_slice(&40u32.to_le_bytes());
    header[18..22].copy_from_slice(&(width as i32).to_le_bytes());
    header[22..26].copy_from_slice(&(-(height as i32)).to_le_bytes());
    header[26..28].copy_from_slice(&1u16.to_le_bytes());
    header[28..30].copy_from_slice(&32u16.to_le_bytes());
    header[30..34].copy_from_slice(&0u32.to_le_bytes());
    header[34..38].copy_from_slice(&pixel_bytes.to_le_bytes());
    header[38..42].copy_from_slice(&0i32.to_le_bytes());
    header[42..46].copy_from_slice(&0i32.to_le_bytes());
    header[46..50].copy_from_slice(&0u32.to_le_bytes());
    header[50..54].copy_from_slice(&0u32.to_le_bytes());
}

/// Wrap raw top-down 32-bit BGRA pixels in a 54-byte uncompressed BMP container (DXGI fallback).
fn encode_bgra_to_bmp(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let pixel_bytes = bgra.len() as u32;
    let mut header = [0u8; 54];
    write_bmp_header(&mut header, width, height, pixel_bytes);
    let mut out = Vec::with_capacity(54 + bgra.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(bgra);
    out
}

fn extended_window_rect(hwnd: HWND) -> Option<ScreenRect> {
    unsafe {
        let mut rect = RECT::default();
        let dwm_ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok();
        if !dwm_ok && GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w < 24 || h < 24 {
            return None;
        }
        Some(ScreenRect {
            x: rect.left,
            y: rect.top,
            width: w as u32,
            height: h as u32,
        })
    }
}

fn enumerate_visible_window_rects() -> Vec<ScreenRect> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        if let Some(r) = extended_window_rect(hwnd) {
            let list = &mut *(lparam.0 as *mut Vec<ScreenRect>);
            if list.len() < 32 {
                list.push(r);
            }
        }
        BOOL(1)
    }

    let mut rects = Vec::with_capacity(24);
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut rects as *mut Vec<ScreenRect>) as isize));
    }
    rects
}

/// Primary fast path: DXGI Desktop Duplication for single-monitor setups (zero GDI flicker).
fn try_capture_dxgi_primary(expected_w: u32, expected_h: u32) -> Option<Vec<u8>> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .ok()?;
        let device = device?;
        let context = context?;
        let dxgi_device: IDXGIDevice = device.cast().ok()?;
        let adapter = dxgi_device.GetAdapter().ok()?;
        let output = adapter.EnumOutputs(0).ok()?;
        let output1: IDXGIOutput1 = output.cast().ok()?;
        let dupl = output1.DuplicateOutput(&device).ok()?;

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // Try up to 2 short polls so DXGI delivers a fresh frame
        let mut acquired = false;
        for _ in 0..2 {
            if dupl.AcquireNextFrame(120, &mut frame_info, &mut resource).is_ok() {
                acquired = true;
                break;
            }
        }
        if !acquired {
            return None;
        }
        let res = resource?;
        let tex: ID3D11Texture2D = res.cast().ok()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        if desc.Width != expected_w || desc.Height != expected_h {
            let _ = dupl.ReleaseFrame();
            return None;
        }

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: desc.Width,
            Height: desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: desc.SampleDesc,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging)).ok()?;
        let staging = staging?;
        context.CopyResource(&staging, &tex);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;

        let w = desc.Width as usize;
        let h = desc.Height as usize;
        let pitch = mapped.RowPitch as usize;
        let mut bgra = vec![0u8; w * h * 4];
        for y in 0..h {
            let src_row = std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * pitch), w * 4);
            let dst_row = &mut bgra[y * w * 4..(y + 1) * w * 4];
            dst_row.copy_from_slice(src_row);
            for px in dst_row.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }

        context.Unmap(&staging, 0);
        let _ = dupl.ReleaseFrame();
        Some(bgra)
    }
}

/// Bulletproof zero-copy virtual-desktop GDI BitBlt directly into a single BMP buffer
/// (eliminates the redundant 8+ MB BGRA allocation + copy on 1080p/4K displays).
fn capture_gdi_virtual_bmp(x: i32, y: i32, width: u32, height: u32) -> PlatformResult<Vec<u8>> {
    unsafe {
        let hdc_screen = GetDC(HWND::default());
        if hdc_screen.is_invalid() {
            return Err(PlatformError::CaptureError("GetDC failed".to_string()));
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbm = CreateCompatibleBitmap(hdc_screen, width as i32, height as i32);
        let old = SelectObject(hdc_mem, hbm);

        let blit_ok = BitBlt(
            hdc_mem,
            0,
            0,
            width as i32,
            height as i32,
            hdc_screen,
            x,
            y,
            SRCCOPY,
        )
        .is_ok();

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let pixel_count = (width as usize) * (height as usize);
        let pixel_bytes = pixel_count * 4;
        // GDI `GetDIBits` requires a 4-byte (DWORD) aligned destination buffer on some display drivers.
        let mut pixels = vec![0u32; pixel_count];

        let lines = if blit_ok {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                height,
                Some(pixels.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbm);
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(HWND::default(), hdc_screen);

        if !blit_ok || lines <= 0 {
            return Err(PlatformError::CaptureError("GDI BitBlt/GetDIBits failed".to_string()));
        }

        // Ensure opaque alpha (0xFF in high byte of little-endian BGRA u32) in-place.
        for px in &mut pixels {
            *px |= 0xFF00_0000;
        }

        let mut header = [0u8; 54];
        write_bmp_header(&mut header, width, height, pixel_bytes as u32);
        let mut bmp = Vec::with_capacity(54 + pixel_bytes);
        bmp.extend_from_slice(&header);
        let raw_bytes =
            std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), pixel_bytes);
        bmp.extend_from_slice(raw_bytes);
        Ok(bmp)
    }
}

pub fn capture_virtual_screen() -> PlatformResult<CapturedFrame> {
    let origin_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let origin_y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;

    // Capture screen pixels FIRST at the exact instant PrtSc is pressed, using single-allocation GDI->BMP.
    let png_bytes = match capture_gdi_virtual_bmp(origin_x, origin_y, width, height) {
        Ok(buf) => buf,
        Err(gdi_err) => {
            if origin_x == 0 && origin_y == 0 {
                let bgra = try_capture_dxgi_primary(width, height).ok_or(gdi_err)?;
                encode_bgra_to_bmp(width, height, &bgra)
            } else {
                return Err(gdi_err);
            }
        }
    };

    let fg = unsafe { GetForegroundWindow() };
    let active_window_rect = if fg.0.is_null() {
        None
    } else {
        extended_window_rect(fg)
    };
    let visible_windows = enumerate_visible_window_rects();

    Ok(CapturedFrame {
        origin_x,
        origin_y,
        width,
        height,
        png_bytes,
        active_window_rect,
        visible_windows,
    })
}

#[allow(dead_code)]
fn _null_ptr() -> *const u8 {
    ptr::null()
}
