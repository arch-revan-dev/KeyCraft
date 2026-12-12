//! Windows 11 Registry autostart manager (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

use crate::{PlatformError, PlatformResult};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "KeyCraft";
const KEYBOARD_SUBKEY: &str = "Control Panel\\Keyboard";
const PRTSC_SNIPPING_VALUE: &str = "PrintScreenKeyForSnippingEnabled";

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn set_autostart(enabled: bool) -> PlatformResult<()> {
    let subkey = to_wide(RUN_SUBKEY);
    let val_name = to_wide(VALUE_NAME);

    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status.is_err() {
            return Err(PlatformError::OsError(format!(
                "RegOpenKeyExW failed: {status:?}"
            )));
        }

        let result = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| PlatformError::OsError(e.to_string()))?;
            let cmd = format!("\"{}\" --autostart", exe.display());
            let cmd_wide = to_wide(&cmd);
            let bytes = std::slice::from_raw_parts(
                cmd_wide.as_ptr().cast::<u8>(),
                cmd_wide.len() * std::mem::size_of::<u16>(),
            );
            let st = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes));
            if st.is_err() {
                Err(PlatformError::OsError(format!("RegSetValueExW failed: {st:?}")))
            } else {
                Ok(())
            }
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        result
    }
}

pub fn is_autostart_enabled() -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let val_name = to_wide(VALUE_NAME);
    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut len = 0u32;
        let exists = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            None,
            None,
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

/// Check Windows 11 Accessibility setting `PrintScreenKeyForSnippingEnabled`.
/// On Windows 11 23H2/24H2, when this key is absent, Windows defaults it to `true` (Snipping Tool owns PrtSc).
pub fn is_windows_snipping_prtsc_enabled() -> bool {
    let subkey = to_wide(KEYBOARD_SUBKEY);
    let val_name = to_wide(PRTSC_SNIPPING_VALUE);
    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return true;
        }
        let mut data = [0u8; 4];
        let mut len = data.len() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            None,
            Some(data.as_mut_ptr()),
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok || len < 4 {
            return true;
        }
        u32::from_le_bytes(data) != 0
    }
}

/// Set Windows 11 `HKCU\Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled` (`0` = release PrtSc for KeyCraft,
/// `1` = restore Windows Snipping Tool binding) and notify Explorer via `WM_SETTINGCHANGE`.
pub fn set_windows_snipping_prtsc_enabled(enabled: bool) -> PlatformResult<()> {
    let subkey = to_wide(KEYBOARD_SUBKEY);
    let val_name = to_wide(PRTSC_SNIPPING_VALUE);
    let val: u32 = u32::from(enabled);
    let bytes = val.to_le_bytes();

    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        let st = RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), &mut hkey);
        if st.is_err() {
            return Err(PlatformError::OsError(format!(
                "RegCreateKeyW(Keyboard) failed: {st:?}"
            )));
        }

        let res = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if res.is_err() {
            return Err(PlatformError::OsError(format!(
                "RegSetValueExW(PrintScreenKeyForSnippingEnabled) failed: {res:?}"
            )));
        }

        let section = to_wide("Control Panel\\Keyboard");
        let mut _result = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(section.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            400,
            Some(&mut _result),
        );
        // Also broadcast a generic WM_SETTINGCHANGE for Shell accessibility listeners
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut _result),
        );
    }

    Ok(())
}

/// If autostart is already enabled in Registry, refresh it to point to the current `.exe` with `--autostart`
/// (prevents stale paths like older `KeyCraft-v0.1.x.exe` downloads from launching on reboot).
pub fn sync_autostart_path_if_enabled() {
    if is_autostart_enabled() {
        let _ = set_autostart(true);
    }
}

const MUTEX_NAME: &str = "Local\\KeyCraftSingleInstanceMutex";
const SHOW_EVENT_NAME: &str = "Local\\KeyCraftShowSettingsEvent";
const QUIT_EVENT_NAME: &str = "Local\\KeyCraftQuitEvent";
const HIGH_MARKER_NAME: &str = "Local\\KeyCraftHighIlMarker";

const SECURITY_MANDATORY_HIGH_RID: u32 = 0x3000;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const SYNCHRONIZE: u32 = 0x0010_0000;
const INFINITE: u32 = 0xFFFF_FFFF;

static MUTEX_HANDLE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static HIGH_MARKER_HANDLE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static SHOW_EVENT_HANDLE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static QUIT_EVENT_HANDLE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut core::ffi::c_void,
    b_inherit_handle: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attrs: *const core::ffi::c_void, initial_owner: i32, name: *const u16) -> isize;
    fn CreateEventW(
        attrs: *const SecurityAttributes,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> isize;
    fn OpenEventW(desired_access: u32, inherit_handle: i32, name: *const u16) -> isize;
    fn SetEvent(handle: isize) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const isize, wait_all: i32, ms: u32) -> u32;
    fn CloseHandle(handle: isize) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentProcess() -> isize;
    fn OpenProcess(desired_access: u32, inherit_handle: i32, pid: u32) -> isize;
    fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> i32;
    fn GetTokenInformation(
        token: isize,
        info_class: u32,
        info: *mut core::ffi::c_void,
        info_len: u32,
        ret_len: *mut u32,
    ) -> i32;
    fn GetSidSubAuthorityCount(sid: *mut core::ffi::c_void) -> *mut u8;
    fn GetSidSubAuthority(sid: *mut core::ffi::c_void, sub_authority: u32) -> *mut u32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl: *const u16,
        revision: u32,
        sd: *mut *mut core::ffi::c_void,
        sd_size: *mut u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: isize,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show_cmd: i32,
    ) -> isize;
}

fn query_process_integrity_rid(pid: Option<u32>) -> Result<u32, u32> {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_INTEGRITY_LEVEL: u32 = 25;

    unsafe {
        let (proc_handle, owned) = match pid {
            Some(id) => {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
                if h == 0 {
                    return Err(GetLastError());
                }
                (h, true)
            }
            None => (GetCurrentProcess(), false),
        };

        let mut token: isize = 0;
        let tok_ok = OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token) != 0;
        let tok_err = if tok_ok { 0 } else { GetLastError() };
        if owned {
            let _ = CloseHandle(proc_handle);
        }
        if !tok_ok {
            return Err(tok_err);
        }

        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TOKEN_INTEGRITY_LEVEL, core::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            let err = GetLastError();
            let _ = CloseHandle(token);
            return Err(err);
        }

        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TOKEN_INTEGRITY_LEVEL,
            buf.as_mut_ptr().cast::<core::ffi::c_void>(),
            needed,
            &mut needed,
        ) != 0;
        let info_err = if ok { 0 } else { GetLastError() };
        let _ = CloseHandle(token);
        if !ok {
            return Err(info_err);
        }

        // First field of TOKEN_MANDATORY_LABEL is SID_AND_ATTRIBUTES.Sid (*mut c_void)
        let sid = *(buf.as_ptr().cast::<*mut core::ffi::c_void>());
        if sid.is_null() {
            return Err(0);
        }
        let count_ptr = GetSidSubAuthorityCount(sid);
        if count_ptr.is_null() || *count_ptr == 0 {
            return Err(0);
        }
        let rid_ptr = GetSidSubAuthority(sid, u32::from(*count_ptr - 1));
        if rid_ptr.is_null() {
            return Err(0);
        }
        Ok(*rid_ptr)
    }
}

/// Returns `true` when KeyCraft is running at High (Administrator) or System integrity level.
pub fn is_process_high_integrity() -> bool {
    query_process_integrity_rid(None).unwrap_or(0x2000) >= SECURITY_MANDATORY_HIGH_RID
}

/// Returns `true` when `explorer.exe` (`Shell_TrayWnd`) runs at High integrity level while KeyCraft
/// runs at a lower integrity level (e.g., launched directly from a sandboxed browser Downloads popup).
/// Under this mismatch, Windows UIPI blocks `Shell_NotifyIconW`, `WH_KEYBOARD_LL`, and `SendInput`
/// against elevated windows.
pub fn is_lower_integrity_than_shell() -> bool {
    const ERROR_ACCESS_DENIED: u32 = 5;
    let self_rid = query_process_integrity_rid(None).unwrap_or(0x2000);
    if self_rid >= SECURITY_MANDATORY_HIGH_RID {
        return false;
    }
    let class_name = to_wide("Shell_TrayWnd");
    unsafe {
        let tray_hwnd = FindWindowW(class_name.as_ptr(), core::ptr::null());
        if tray_hwnd == 0 {
            return false;
        }
        let mut shell_pid: u32 = 0;
        let _ = GetWindowThreadProcessId(tray_hwnd, &mut shell_pid);
        if shell_pid == 0 {
            return false;
        }
        match query_process_integrity_rid(Some(shell_pid)) {
            Ok(shell_rid) => shell_rid >= SECURITY_MANDATORY_HIGH_RID && self_rid < shell_rid,
            Err(ERROR_ACCESS_DENIED) => true,
            Err(_) => false,
        }
    }
}

/// Re-launch the current executable using the documented Win32 `runas` verb with `--no-relaunch`.
pub fn relaunch_elevated() -> PlatformResult<()> {
    let exe = std::env::current_exe().map_err(|e| PlatformError::OsError(e.to_string()))?;
    let exe_w = to_wide(&exe.display().to_string());
    let verb_w = to_wide("runas");
    let params_w = to_wide("--no-relaunch");
    unsafe {
        let res = ShellExecuteW(
            0,
            verb_w.as_ptr(),
            exe_w.as_ptr(),
            params_w.as_ptr(),
            core::ptr::null(),
            1, // SW_SHOWNORMAL
        );
        if res > 32 {
            Ok(())
        } else {
            Err(PlatformError::OsError(format!(
                "ShellExecuteW(runas) failed with code {res}"
            )))
        }
    }
}

fn create_event_with_optional_medium_signal(name: &str, manual_reset: bool, allow_medium_signal: bool) -> isize {
    let name_w = to_wide(name);
    unsafe {
        if allow_medium_signal {
            // Allow same-user Medium-IL launches to signal ShowSettings on a High-IL instance
            let sddl = to_wide("D:(A;;GA;;;OW)(A;;0x00100002;;;AU)S:(ML;;NW;;;ME)");
            let mut sd: *mut core::ffi::c_void = core::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut sd,
                core::ptr::null_mut(),
            ) != 0
                && !sd.is_null()
            {
                let sa = SecurityAttributes {
                    n_length: std::mem::size_of::<SecurityAttributes>() as u32,
                    lp_security_descriptor: sd,
                    b_inherit_handle: 0,
                };
                let h = CreateEventW(&sa, i32::from(manual_reset), 0, name_w.as_ptr());
                let _ = LocalFree(sd);
                if h != 0 {
                    return h;
                }
            }
        }
        CreateEventW(core::ptr::null(), i32::from(manual_reset), 0, name_w.as_ptr())
    }
}

/// Acquire a process-wide named Win32 mutex so only one KeyCraft daemon runs per desktop session.
///
/// - If another healthy instance is already running, signals `Local\KeyCraftShowSettingsEvent` so
///   the active instance opens and focuses **KeyCraft — Настройки**, then returns `SignaledExisting`.
/// - If this process is High-IL and the existing instance is lower-IL (e.g., previously launched from
///   a browser), signals `Local\KeyCraftQuitEvent` so the lower-IL instance exits cleanly and this
///   High-IL instance seamlessly takes over as `Primary`.
pub fn acquire_single_instance() -> crate::SingleInstanceStatus {
    const ERROR_ALREADY_EXISTS: u32 = 183;
    let mutex_name = to_wide(MUTEX_NAME);
    let show_name = to_wide(SHOW_EVENT_NAME);
    let quit_name = to_wide(QUIT_EVENT_NAME);
    let high_name = to_wide(HIGH_MARKER_NAME);

    unsafe {
        let mut handle = CreateMutexW(core::ptr::null(), 0, mutex_name.as_ptr());
        if handle != 0 && GetLastError() == ERROR_ALREADY_EXISTS {
            let we_are_high = is_process_high_integrity();
            let existing_is_high = {
                let h = OpenEventW(SYNCHRONIZE, 0, high_name.as_ptr());
                if h != 0 {
                    let _ = CloseHandle(h);
                    true
                } else {
                    false
                }
            };

            if we_are_high && !existing_is_high {
                // Ask the lower-IL instance to exit cleanly so we can take over with full UIPI access.
                let quit_ev = OpenEventW(EVENT_MODIFY_STATE, 0, quit_name.as_ptr());
                if quit_ev != 0 {
                    let _ = SetEvent(quit_ev);
                    let _ = CloseHandle(quit_ev);
                    let _ = CloseHandle(handle);
                    handle = 0;
                    for _ in 0..20 {
                        std::thread::sleep(std::time::Duration::from_millis(80));
                        let retry = CreateMutexW(core::ptr::null(), 0, mutex_name.as_ptr());
                        if retry != 0 && GetLastError() != ERROR_ALREADY_EXISTS {
                            handle = retry;
                            break;
                        }
                        if retry != 0 {
                            let _ = CloseHandle(retry);
                        }
                    }
                }
            }

            if handle == 0 || GetLastError() == ERROR_ALREADY_EXISTS {
                let show_ev = OpenEventW(EVENT_MODIFY_STATE, 0, show_name.as_ptr());
                if show_ev != 0 {
                    let _ = SetEvent(show_ev);
                    let _ = CloseHandle(show_ev);
                }
                if handle != 0 {
                    let _ = CloseHandle(handle);
                }
                return crate::SingleInstanceStatus::SignaledExisting;
            }
        }

        // We are Primary: keep mutex handle open for process lifetime; register control events.
        MUTEX_HANDLE.store(handle, std::sync::atomic::Ordering::SeqCst);
        if is_process_high_integrity() {
            let high_ev = create_event_with_optional_medium_signal(HIGH_MARKER_NAME, true, true);
            HIGH_MARKER_HANDLE.store(high_ev, std::sync::atomic::Ordering::SeqCst);
        }
        let show_ev = create_event_with_optional_medium_signal(SHOW_EVENT_NAME, false, true);
        let quit_ev = create_event_with_optional_medium_signal(QUIT_EVENT_NAME, true, false);
        SHOW_EVENT_HANDLE.store(show_ev, std::sync::atomic::Ordering::SeqCst);
        QUIT_EVENT_HANDLE.store(quit_ev, std::sync::atomic::Ordering::SeqCst);
        crate::SingleInstanceStatus::Primary
    }
}

/// Release the single-instance mutex and control event handles right before spawning an updated binary.
pub fn release_single_instance() {
    unsafe {
        for slot in [
            &MUTEX_HANDLE,
            &HIGH_MARKER_HANDLE,
            &SHOW_EVENT_HANDLE,
            &QUIT_EVENT_HANDLE,
        ] {
            let h = slot.swap(0, std::sync::atomic::Ordering::SeqCst);
            if h != 0 {
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Spawn a zero-CPU background listener waiting for secondary launches (`ShowSettings`) or
/// higher-integrity takeover (`Quit`).
pub fn spawn_single_instance_listener<F>(on_signal: F)
where
    F: Fn(crate::SingleInstanceSignal) + Send + 'static,
{
    let show_ev = SHOW_EVENT_HANDLE.load(std::sync::atomic::Ordering::SeqCst);
    let quit_ev = QUIT_EVENT_HANDLE.load(std::sync::atomic::Ordering::SeqCst);
    if show_ev == 0 && quit_ev == 0 {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("keycraft-instance-events".to_string())
        .spawn(move || unsafe {
            let mut handles = [0isize; 2];
            let mut map = [crate::SingleInstanceSignal::ShowSettings; 2];
            let mut count = 0u32;
            if show_ev != 0 {
                handles[count as usize] = show_ev;
                map[count as usize] = crate::SingleInstanceSignal::ShowSettings;
                count += 1;
            }
            if quit_ev != 0 {
                handles[count as usize] = quit_ev;
                map[count as usize] = crate::SingleInstanceSignal::Quit;
                count += 1;
            }
            if count == 0 {
                return;
            }
            loop {
                let res = WaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE);
                if res < count {
                    let sig = map[res as usize];
                    on_signal(sig);
                    if matches!(sig, crate::SingleInstanceSignal::Quit) {
                        break;
                    }
                } else {
                    break;
                }
            }
        });
}
