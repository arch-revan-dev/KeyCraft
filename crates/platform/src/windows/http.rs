//! Native Windows WinHTTP HTTPS client (TLS 1.3 + automatic system proxy, zero extra crates)
//! and atomic running-executable replacement via `MoveFileExW` (zero `.bat` / console flash).

use std::ffi::{c_void, OsStr};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

use crate::{PlatformError, PlatformResult};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn path_to_wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn parse_https_url(url: &str) -> PlatformResult<(&str, u16, &str)> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| PlatformError::OsError("only HTTPS URLs are permitted".to_string()))?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(PlatformError::OsError("empty HTTPS host".to_string()));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => {
            let parsed = p
                .parse::<u16>()
                .map_err(|_| PlatformError::OsError(format!("invalid port in URL: {p}")))?;
            (h, parsed)
        }
        _ => (authority, 443),
    };
    Ok((host, port, path))
}

/// Perform a strictly-HTTPS GET request using Windows WinHTTP (honors Windows system proxy,
/// enforces TLS, automatically follows HTTPS-to-HTTPS redirects, and caps downloaded bytes).
pub fn https_get_bytes(
    url: &str,
    max_bytes: usize,
    accept_header: Option<&str>,
    user_agent: &str,
) -> PlatformResult<Vec<u8>> {
    let (host, port, path) = parse_https_url(url)?;
    let ua_w = to_wide(user_agent);
    let host_w = to_wide(host);
    let method_w = to_wide("GET");
    let path_w = to_wide(path);
    let headers_w = accept_header.map(|a| to_wide(&format!("Accept: {a}\r\n")));

    unsafe {
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(ua_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err(PlatformError::OsError("WinHttpOpen failed".to_string()));
        }

        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);

        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0));
        if connect.0.is_null() {
            return Err(PlatformError::OsError(format!(
                "WinHttpConnect failed for {host}"
            )));
        }

        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(method_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            core::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err(PlatformError::OsError("WinHttpOpenRequest failed".to_string()));
        }

        let send_res = if let Some(ref hdrs) = headers_w {
            WinHttpSendRequest(
                request.0,
                Some(&hdrs[..hdrs.len().saturating_sub(1)]),
                None,
                0,
                0,
                0,
            )
        } else {
            WinHttpSendRequest(request.0, None, None, 0, 0, 0)
        };
        if let Err(e) = send_res {
            return Err(PlatformError::OsError(format!("WinHttpSendRequest failed: {e}")));
        }

        WinHttpReceiveResponse(request.0, core::ptr::null_mut())
            .map_err(|e| PlatformError::OsError(format!("WinHttpReceiveResponse failed: {e}")))?;

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast::<c_void>()),
            &mut status_len,
            core::ptr::null_mut(),
        )
        .map_err(|e| PlatformError::OsError(format!("WinHttpQueryHeaders failed: {e}")))?;

        if status_code != 200 {
            return Err(PlatformError::OsError(format!(
                "HTTP {status_code} for {host}"
            )));
        }

        let mut out = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| PlatformError::OsError(format!("WinHttpQueryDataAvailable: {e}")))?;
            if avail == 0 {
                break;
            }
            let chunk_size = (avail as usize).min(64 * 1024);
            if out.len().saturating_add(chunk_size) > max_bytes {
                return Err(PlatformError::OsError(format!(
                    "response exceeded safety limit ({max_bytes} bytes)"
                )));
            }
            let mut buf = vec![0u8; chunk_size];
            let mut read: u32 = 0;
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast::<c_void>(),
                chunk_size as u32,
                &mut read,
            )
            .map_err(|e| PlatformError::OsError(format!("WinHttpReadData: {e}")))?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }

        Ok(out)
    }
}

fn sibling_with_suffix(exe: &Path, suffix: &str) -> PathBuf {
    let mut os = exe.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Atomically replace the currently running executable with `new_exe_bytes` on NTFS
/// (renaming the active image to `.old`, moving `.new` into place, rolling back on failure),
/// release the single-instance mutex, and spawn the updated executable.
pub fn replace_current_exe_and_spawn(
    new_exe_bytes: &[u8],
    silent_restart: bool,
) -> PlatformResult<()> {
    let current_exe =
        std::env::current_exe().map_err(|e| PlatformError::OsError(e.to_string()))?;
    let new_path = sibling_with_suffix(&current_exe, ".new");
    let old_path = sibling_with_suffix(&current_exe, ".old");

    // 1. Stage verified binary into the same directory (same NTFS volume => atomic MoveFileExW).
    {
        let mut f = std::fs::File::create(&new_path).map_err(|e| {
            PlatformError::OsError(format!(
                "нет прав на запись в папку с KeyCraft ({}): {e}",
                current_exe.display()
            ))
        })?;
        f.write_all(new_exe_bytes)
            .and_then(|()| f.sync_all())
            .map_err(|e| {
                let _ = std::fs::remove_file(&new_path);
                PlatformError::OsError(format!("ошибка записи обновления: {e}"))
            })?;
    }

    // 2. Remove any leftover `.old` file from an earlier update.
    let _ = std::fs::remove_file(&old_path);

    let current_w = path_to_wide(&current_exe);
    let old_w = path_to_wide(&old_path);
    let new_w = path_to_wide(&new_path);

    // 3. Rename running exe -> `.old`, then move `.new` -> current exe.
    unsafe {
        if let Err(e) = MoveFileExW(
            PCWSTR(current_w.as_ptr()),
            PCWSTR(old_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING,
        ) {
            let _ = std::fs::remove_file(&new_path);
            return Err(PlatformError::OsError(format!(
                "не удалось подготовить замену исполняемого файла: {e}"
            )));
        }

        if let Err(e) = MoveFileExW(
            PCWSTR(new_w.as_ptr()),
            PCWSTR(current_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING,
        ) {
            // Roll back immediately so the original binary remains intact.
            let _ = MoveFileExW(
                PCWSTR(old_w.as_ptr()),
                PCWSTR(current_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING,
            );
            let _ = std::fs::remove_file(&new_path);
            return Err(PlatformError::OsError(format!(
                "не удалось заменить исполняемый файл: {e}"
            )));
        }
    }

    // 4. Release the single-instance mutex BEFORE spawning the updated binary so it becomes Primary cleanly.
    crate::windows::autostart::release_single_instance();

    let mut cmd = std::process::Command::new(&current_exe);
    cmd.arg("--after-update");
    if silent_restart {
        cmd.arg("--autostart");
    }
    cmd.spawn().map_err(|e| {
        PlatformError::OsError(format!("обновление установлено, но перезапуск не удался: {e}"))
    })?;

    Ok(())
}

/// Best-effort cleanup of `<current_exe>.old` and `<current_exe>.new` left behind after an update.
pub fn cleanup_old_update_files() {
    let Ok(current_exe) = std::env::current_exe() else {
        return;
    };
    let old_path = sibling_with_suffix(&current_exe, ".old");
    let new_path = sibling_with_suffix(&current_exe, ".new");
    if !old_path.exists() && !new_path.exists() {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("keycraft-update-cleanup".to_string())
        .spawn(move || {
            for _ in 0..12 {
                let mut pending = false;
                if old_path.exists() && std::fs::remove_file(&old_path).is_err() {
                    pending = true;
                }
                if new_path.exists() && std::fs::remove_file(&new_path).is_err() {
                    pending = true;
                }
                if !pending {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_url_parser_enforces_https_and_ports() {
        assert_eq!(
            parse_https_url("https://api.github.com/repos/arch-revan-dev/KeyCraft/releases/latest")
                .unwrap(),
            ("api.github.com", 443, "/repos/arch-revan-dev/KeyCraft/releases/latest")
        );
        assert_eq!(
            parse_https_url("https://example.com:8443/path?a=1").unwrap(),
            ("example.com", 8443, "/path?a=1")
        );
        assert!(parse_https_url("http://api.github.com/").is_err());
        assert!(parse_https_url("https:///no-host").is_err());
    }
}
