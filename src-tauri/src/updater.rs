//! Secure GitHub Releases auto-updater for KeyCraft.
//!
//! Security & reliability guarantees:
//! - Strictly HTTPS-only against `api.github.com/repos/arch-revan-dev/KeyCraft` and
//!   `github.com/arch-revan-dev/KeyCraft` / `objects.githubusercontent.com`.
//! - Mandatory SHA-256 verification against the release's `SHA256SUMS.txt` + PE `MZ` header check.
//! - Atomic NTFS self-replacement (`MoveFileExW` with automatic rollback) — zero `.bat` / console flash.
//! - Single-instance mutex released synchronously before spawning the new binary (`--after-update`).
//! - Zero telemetry: sends only standard read-only `GET` requests with `User-Agent: KeyCraft/<version>`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::{logger, AppState};

const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/arch-revan-dev/KeyCraft/releases/latest";
const ALLOWED_REPO_PREFIX: &str = "https://github.com/arch-revan-dev/KeyCraft/";
const ALLOWED_OBJECTS_PREFIX: &str = "https://objects.githubusercontent.com/";

const MAX_API_BYTES: usize = 512 * 1024;
const MAX_SHA_BYTES: usize = 64 * 1024;
const MAX_EXE_BYTES: usize = 64 * 1024 * 1024;
const MIN_EXE_BYTES: usize = 512 * 1024;

static UPDATE_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

struct UpdateBusyGuard;

impl UpdateBusyGuard {
    fn try_acquire() -> Option<Self> {
        UPDATE_IN_PROGRESS
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for UpdateBusyGuard {
    fn drop(&mut self) {
        UPDATE_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub sha256_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub notes: Option<String>,
    pub status: String,
    pub message: Option<String>,
}

impl UpdateInfo {
    pub fn idle() -> Self {
        Self {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            latest_version: None,
            update_available: false,
            release_url: None,
            download_url: None,
            sha256_url: None,
            asset_name: None,
            asset_size: None,
            notes: None,
            status: "idle".to_string(),
            message: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    html_url: Option<String>,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

fn user_agent() -> String {
    format!("KeyCraft/{}", env!("CARGO_PKG_VERSION"))
}

pub fn parse_semver(version: &str) -> Option<(u32, u32, u32)> {
    let clean = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_allowed_github_url(url: &str) -> bool {
    url.starts_with(ALLOWED_REPO_PREFIX) || url.starts_with(ALLOWED_OBJECTS_PREFIX)
}

pub fn parse_sha256_for_asset(sha256sums: &str, asset_name: &str) -> Option<String> {
    let cleaned = sha256sums.trim_start_matches('\u{feff}');
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name.eq_ignore_ascii_case(asset_name)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn store_and_emit(app: &AppHandle, info: &UpdateInfo) {
    if let Ok(mut guard) = app.state::<AppState>().update_info.lock() {
        *guard = info.clone();
    }
    let _ = app.emit("update-status", info);
}

/// Query GitHub Releases for a newer published Windows x64 binary with matching `SHA256SUMS.txt`.
pub fn check_for_update() -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let raw = keycraft_platform::https_get_bytes(
        LATEST_RELEASE_API,
        MAX_API_BYTES,
        Some("application/vnd.github+json"),
        &user_agent(),
    )
    .map_err(|e| format!("не удалось проверить обновления на GitHub: {e}"))?;

    let release: GitHubRelease = serde_json::from_slice(&raw)
        .map_err(|e| format!("некорректный ответ GitHub API: {e}"))?;

    if release.draft || release.prerelease {
        return Ok(UpdateInfo {
            current_version: current,
            latest_version: None,
            update_available: false,
            release_url: release.html_url,
            download_url: None,
            sha256_url: None,
            asset_name: None,
            asset_size: None,
            notes: None,
            status: "up_to_date".to_string(),
            message: Some("Установлена актуальная версия".to_string()),
        });
    }

    let latest_clean = release.tag_name.trim_start_matches(['v', 'V']).to_string();
    if !is_newer_version(&current, &release.tag_name) {
        return Ok(UpdateInfo {
            current_version: current,
            latest_version: Some(latest_clean),
            update_available: false,
            release_url: release.html_url,
            download_url: None,
            sha256_url: None,
            asset_name: None,
            asset_size: None,
            notes: release.body,
            status: "up_to_date".to_string(),
            message: Some("Установлена последняя версия".to_string()),
        });
    }

    let expected_exe_name = format!("KeyCraft-{}-windows-x64.exe", release.tag_name);
    let exe_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&expected_exe_name))
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with("-windows-x64.exe"))
        });
    let sha_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    // Release tag may still be building in GitHub Actions — wait until BOTH binary & SHA256SUMS.txt exist.
    let (Some(exe), Some(sha)) = (exe_asset, sha_asset) else {
        return Ok(UpdateInfo {
            current_version: current,
            latest_version: Some(latest_clean),
            update_available: false,
            release_url: release.html_url,
            download_url: None,
            sha256_url: None,
            asset_name: None,
            asset_size: None,
            notes: None,
            status: "up_to_date".to_string(),
            message: Some("Сборка нового релиза на GitHub ещё не завершена".to_string()),
        });
    };

    if !is_allowed_github_url(&exe.browser_download_url)
        || !is_allowed_github_url(&sha.browser_download_url)
    {
        return Err("отклонён небезопасный URL загрузки релиза".to_string());
    }

    Ok(UpdateInfo {
        current_version: current,
        latest_version: Some(latest_clean.clone()),
        update_available: true,
        release_url: release.html_url,
        download_url: Some(exe.browser_download_url.clone()),
        sha256_url: Some(sha.browser_download_url.clone()),
        asset_name: Some(exe.name.clone()),
        asset_size: Some(exe.size),
        notes: release.body,
        status: "available".to_string(),
        message: Some(format!("Доступно обновление v{latest_clean}")),
    })
}

/// Download the verified release binary, check its SHA-256 against `SHA256SUMS.txt`,
/// replace the current executable atomically, and restart KeyCraft.
pub fn download_and_install_update(
    app: &AppHandle,
    info: &UpdateInfo,
    silent_restart: bool,
) -> Result<(), String> {
    let Some(_busy) = UpdateBusyGuard::try_acquire() else {
        return Err("обновление уже выполняется".to_string());
    };

    let download_url = info
        .download_url
        .as_deref()
        .ok_or_else(|| "отсутствует ссылка на обновление".to_string())?;
    let sha_url = info
        .sha256_url
        .as_deref()
        .ok_or_else(|| "отсутствует файл контрольных сумм SHA256SUMS.txt".to_string())?;
    let asset_name = info
        .asset_name
        .as_deref()
        .ok_or_else(|| "неизвестное имя файла обновления".to_string())?;

    if !is_allowed_github_url(download_url) || !is_allowed_github_url(sha_url) {
        return Err("отклонён небезопасный URL загрузки релиза".to_string());
    }

    let target_ver = info.latest_version.as_deref().unwrap_or("?");
    let mut progress = info.clone();
    progress.status = "downloading".to_string();
    progress.message = Some(format!("Загрузка v{target_ver} с GitHub…"));
    store_and_emit(app, &progress);

    logger::log_line("INFO", &format!("downloading KeyCraft v{target_ver} update from GitHub"));

    // 1. Download SHA256SUMS.txt
    let sha_bytes = keycraft_platform::https_get_bytes(sha_url, MAX_SHA_BYTES, None, &user_agent())
        .map_err(|e| format!("не удалось скачать SHA256SUMS.txt: {e}"))?;
    let sha_text = String::from_utf8_lossy(&sha_bytes);
    let expected_hash = parse_sha256_for_asset(&sha_text, asset_name)
        .ok_or_else(|| format!("SHA-256 для {asset_name} не найден в SHA256SUMS.txt"))?;

    // 2. Download binary
    let exe_bytes =
        keycraft_platform::https_get_bytes(download_url, MAX_EXE_BYTES, None, &user_agent())
            .map_err(|e| format!("не удалось скачать обновление: {e}"))?;

    if exe_bytes.len() < MIN_EXE_BYTES || !exe_bytes.starts_with(b"MZ") {
        return Err("скачанный файл повреждён (неверный формат Windows PE)".to_string());
    }

    // 3. Mandatory SHA-256 integrity check
    let actual_hash = sha256_hex(&exe_bytes);
    if actual_hash != expected_hash {
        logger::log_line(
            "ERROR",
            &format!("SHA-256 mismatch for v{target_ver}: expected {expected_hash}, got {actual_hash}"),
        );
        return Err("контрольная сумма SHA-256 не совпала — установка отменена".to_string());
    }

    progress.status = "installing".to_string();
    progress.message = Some(format!("SHA-256 подтверждён, установка v{target_ver}…"));
    store_and_emit(app, &progress);

    // 4. Stop hooks, swap executable atomically, release mutex, and spawn updated process
    app.state::<AppState>().platform.stop_hooks();
    if let Err(e) = keycraft_platform::replace_current_exe_and_spawn(&exe_bytes, silent_restart) {
        let msg = e.to_string();
        logger::log_line("ERROR", &format!("self-update replace failed: {msg}"));
        progress.status = "error".to_string();
        progress.message = Some(msg.clone());
        store_and_emit(app, &progress);
        return Err(msg);
    }

    logger::log_line(
        "INFO",
        &format!("KeyCraft v{target_ver} installed cleanly — restarting"),
    );
    app.exit(0);
    Ok(())
}

/// Spawn the background GitHub Releases checker (first check ~15s after startup, then every 6 hours).
/// When `config.system.auto_update` is enabled and a newer verified release exists, installs automatically.
pub fn spawn_background_updater(app: AppHandle) {
    let _ = std::thread::Builder::new()
        .name("keycraft-auto-updater".to_string())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(15));
            loop {
                let auto_enabled = app
                    .state::<AppState>()
                    .engine
                    .lock()
                    .map(|e| e.config().system.auto_update)
                    .unwrap_or(true);

                if auto_enabled {
                    match check_for_update() {
                        Ok(info) => {
                            store_and_emit(&app, &info);
                            if info.update_available {
                                let silent = app.get_webview_window("settings").is_none();
                                if let Err(e) = download_and_install_update(&app, &info, silent) {
                                    logger::log_line(
                                        "WARN",
                                        &format!("automatic update skipped/failed: {e}"),
                                    );
                                    let mut err_info = info;
                                    err_info.status = "error".to_string();
                                    err_info.message = Some(e);
                                    store_and_emit(&app, &err_info);
                                }
                            }
                        }
                        Err(e) => {
                            logger::log_line("INFO", &format!("background update check skipped: {e}"));
                        }
                    }
                }

                std::thread::sleep(Duration::from_secs(6 * 60 * 60));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("0.1.15", "v0.1.16"));
        assert!(is_newer_version("0.1.15", "0.2.0"));
        assert!(is_newer_version("0.1.15", "1.0.0"));
        assert!(!is_newer_version("0.1.15", "v0.1.15"));
        assert!(!is_newer_version("0.1.16", "v0.1.15"));
        assert!(!is_newer_version("0.1.15", "not-a-version"));
    }

    #[test]
    fn github_url_allowlist_enforced() {
        assert!(is_allowed_github_url(
            "https://github.com/arch-revan-dev/KeyCraft/releases/download/v0.1.16/KeyCraft-v0.1.16-windows-x64.exe"
        ));
        assert!(is_allowed_github_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        ));
        assert!(!is_allowed_github_url(
            "http://github.com/arch-revan-dev/KeyCraft/releases/download/v0.1.16/a.exe"
        ));
        assert!(!is_allowed_github_url("https://evil.example.com/KeyCraft.exe"));
    }

    #[test]
    fn sha256sums_parser_handles_bom_and_crlf() {
        let sample = "\u{feff}0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  KeyCraft-v0.1.16-windows-x64.exe\r\nffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff  KeyCraft-v0.1.16-windows-x64-portable.zip\r\n";
        assert_eq!(
            parse_sha256_for_asset(sample, "KeyCraft-v0.1.16-windows-x64.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256_for_asset(sample, "missing.exe"), None);
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        // Official NIST FIPS 180-4 test vectors for "" and "abc"
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
