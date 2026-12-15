//! Background Rust daemon loop connecting `PlatformBackend` events to `KeyCraftEngine`.

use std::sync::Arc;

use keycraft_core_engine::{
    ActiveAppState, EngineAction, EngineInput, HotkeyConfig, Language, PinnedLayout, WordSource,
};
use keycraft_platform::PlatformEvent;
use tauri::{AppHandle, Emitter, Manager};

use crate::{store, tray, windows_mgr, AppState};

// Windows virtual key codes
const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_PAUSE: u32 = 0x13;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_SNAPSHOT: u32 = 0x2C; // PrintScreen
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
const VK_HOME: u32 = 0x24;
const VK_END: u32 = 0x23;
const VK_PRIOR: u32 = 0x21;
const VK_NEXT: u32 = 0x22;
const VK_DELETE: u32 = 0x2E;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedHotkey {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    vk: u32,
    lone_modifier: bool,
}

fn parse_hotkey(spec: &str) -> Option<ParsedHotkey> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("RAlt") {
        return Some(ParsedHotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            vk: VK_RMENU,
            lone_modifier: true,
        });
    }
    if trimmed.eq_ignore_ascii_case("LAlt") {
        return Some(ParsedHotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            vk: VK_LMENU,
            lone_modifier: true,
        });
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut key_part: Option<&str> = None;

    for part in trimmed.split('+').map(str::trim) {
        if part.eq_ignore_ascii_case("Ctrl") || part.eq_ignore_ascii_case("Control") {
            ctrl = true;
        } else if part.eq_ignore_ascii_case("Alt") {
            alt = true;
        } else if part.eq_ignore_ascii_case("Shift") {
            shift = true;
        } else if part.eq_ignore_ascii_case("Win") || part.eq_ignore_ascii_case("Super") {
            win = true;
        } else {
            key_part = Some(part);
        }
    }

    let key = key_part?;
    let vk = match key.to_ascii_lowercase().as_str() {
        "pause" | "break" => VK_PAUSE,
        "escape" | "esc" => VK_ESCAPE,
        "space" => VK_SPACE,
        "printscreen" | "prtsc" | "snapshot" => VK_SNAPSHOT,
        "tab" => VK_TAB,
        "enter" | "return" => VK_RETURN,
        "f1" => 0x70,
        "f2" => 0x71,
        "f3" => 0x72,
        "f4" => 0x73,
        "f5" => 0x74,
        "f6" => 0x75,
        "f7" => 0x76,
        "f8" => 0x77,
        "f9" => 0x78,
        "f10" => 0x79,
        "f11" => 0x7A,
        "f12" => 0x7B,
        s if s.len() == 1 => {
            let b = s.as_bytes()[0].to_ascii_uppercase();
            if b.is_ascii_alphanumeric() {
                u32::from(b)
            } else {
                return None;
            }
        }
        _ => return None,
    };

    Some(ParsedHotkey {
        ctrl,
        alt,
        shift,
        win,
        vk,
        lone_modifier: false,
    })
}

#[derive(Debug, Clone, Default)]
struct CachedHotkeys {
    raw: HotkeyConfig,
    undo: Option<ParsedHotkey>,
    swap_symbol: Option<ParsedHotkey>,
    convert: Option<ParsedHotkey>,
    cycle_case: Option<ParsedHotkey>,
    add_dict: Option<ParsedHotkey>,
}

impl CachedHotkeys {
    fn sync(&mut self, cfg: &HotkeyConfig) {
        if self.raw != *cfg {
            self.raw = cfg.clone();
            self.undo = parse_hotkey(&cfg.undo_last_action);
            self.swap_symbol = parse_hotkey(&cfg.swap_last_symbol);
            self.convert = parse_hotkey(&cfg.convert_selection_or_word);
            self.cycle_case = parse_hotkey(&cfg.cycle_case);
            self.add_dict = parse_hotkey(&cfg.add_to_dictionary);
        }
    }
}

fn matches_parsed_keydown(
    hk: &Option<ParsedHotkey>,
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
) -> bool {
    let Some(hk) = hk else {
        return false;
    };
    !hk.lone_modifier
        && hk.vk == vk
        && hk.ctrl == ctrl
        && hk.alt == alt
        && hk.shift == shift
        && hk.win == win
}

fn matches_parsed_lone_tap(hk: &Option<ParsedHotkey>, vk: u32, was_lone_tap: bool) -> bool {
    if !was_lone_tap {
        return false;
    }
    let Some(hk) = hk else {
        return false;
    };
    hk.lone_modifier && hk.vk == vk
}

pub fn start_daemon(app: AppHandle) {
    let rx = {
        let state = app.state::<AppState>();
        let rx = match state.platform.start_hooks() {
            Ok(rx) => rx,
            Err(e) => {
                crate::logger::log_line("ERROR", &format!("start_hooks failed: {e}"));
                return;
            }
        };
        let (kb_ok, ms_ok) = state.platform.hooks_active();
        crate::logger::log_line(
            if kb_ok && ms_ok { "INFO" } else { "ERROR" },
            &format!("low-level hooks status: keyboard={kb_ok}, mouse={ms_ok}"),
        );
        if let Ok(eng) = state.engine.lock() {
            crate::sync_platform_screenshot_hotkeys(state.platform.as_ref(), eng.config());
        }
        rx
    };

    std::thread::Builder::new()
        .name("keycraft-daemon-loop".to_string())
        .spawn(move || {
            let self_exe_name = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "keycraft.exe".to_string());
            let mut last_process = String::new();
            let mut last_layout = Language::En;
            let mut last_screenshot_at: Option<std::time::Instant> = None;
            let mut cached_hotkeys = CachedHotkeys::default();
            if let Ok(eng) = app.state::<AppState>().engine.lock() {
                cached_hotkeys.sync(&eng.config().hotkeys);
            }

            while let Ok(evt) = rx.recv() {
                let state = app.state::<AppState>();
                match evt {
                    PlatformEvent::MouseClick => {
                        if let Ok(mut eng) = state.engine.lock() {
                            eng.reset_for_edit();
                        }
                    }
                    PlatformEvent::FocusChanged(focus) => {
                        if let Ok(mut eng) = state.engine.lock() {
                            eng.reset_buffer();
                            // Apply per-app pinned starting layout when switching into a different process
                            if !focus.process_name.is_empty()
                                && focus.process_name != last_process
                                && eng.config().enabled
                            {
                                if let Some(rule) = eng.config().find_app_rule(&focus.process_name) {
                                    let desired = match rule.pinned_layout {
                                        PinnedLayout::Keep => None,
                                        PinnedLayout::En => Some(Language::En),
                                        PinnedLayout::Ru => Some(Language::Ru),
                                    };
                                    if let Some(target_lang) = desired {
                                        if target_lang != focus.layout {
                                            let _ = state.platform.set_layout(target_lang);
                                        }
                                    }
                                }
                            }
                        }
                        last_process = focus.process_name;
                    }
                    PlatformEvent::LayoutChanged(layout) => {
                        if layout != last_layout {
                            last_layout = layout;
                            let (enabled, show_badge, duration_ms) = state
                                .engine
                                .lock()
                                .map(|e| {
                                    (
                                        e.config().enabled,
                                        e.config().system.show_caret_badge,
                                        e.config().system.caret_badge_duration_ms,
                                    )
                                })
                                .unwrap_or((true, true, 700));

                            tray::refresh_tray_icon(&app, layout, enabled);
                            if enabled && show_badge {
                                state.platform.show_caret_badge(layout, duration_ms);
                            }
                        }
                    }
                    PlatformEvent::ScreenshotHotkey(mode) => {
                        let now = std::time::Instant::now();
                        let debounced = last_screenshot_at
                            .is_some_and(|prev| now.duration_since(prev).as_millis() < 350);
                        if debounced {
                            continue;
                        }
                        let shot_enabled = state
                            .engine
                            .lock()
                            .map(|e| e.config().screenshot.enabled)
                            .unwrap_or(true);
                        if shot_enabled {
                            last_screenshot_at = Some(now);
                            windows_mgr::open_screenshot_overlay_async(app.clone(), mode);
                        }
                    }
                    PlatformEvent::KeyUp {
                        vk_code,
                        was_lone_tap,
                    } => {
                        if let Ok(eng) = state.engine.lock() {
                            cached_hotkeys.sync(&eng.config().hotkeys);
                        }
                        let is_swap = matches_parsed_lone_tap(
                            &cached_hotkeys.swap_symbol,
                            vk_code,
                            was_lone_tap,
                        );
                        let is_undo =
                            matches_parsed_lone_tap(&cached_hotkeys.undo, vk_code, was_lone_tap);
                        if !is_swap && !is_undo {
                            continue;
                        }
                        let focus = state.platform.current_focus();
                        let app_ctx = ActiveAppState {
                            process_name: focus.process_name,
                            is_password_field: focus.is_password_field,
                        };

                        if is_swap {
                            let layout = state.platform.current_layout();
                            run_engine_input(
                                &app,
                                &state,
                                EngineInput::SwapLastSymbol { layout },
                                &app_ctx,
                                0,
                            );
                        } else if is_undo {
                            run_engine_input(&app, &state, EngineInput::UndoLast, &app_ctx, 0);
                        }
                    }
                    PlatformEvent::KeyDown {
                        vk_code,
                        scan_code,
                        ctrl,
                        alt,
                        shift,
                        win,
                        caps_lock,
                    } => {
                        let enabled = state
                            .engine
                            .lock()
                            .map(|e| {
                                cached_hotkeys.sync(&e.config().hotkeys);
                                e.config().enabled
                            })
                            .unwrap_or(true);

                        if !enabled {
                            continue;
                        }

                        let focus = state.platform.current_focus();
                        let app_ctx = ActiveAppState {
                            process_name: focus.process_name,
                            is_password_field: focus.is_password_field,
                        };

                        // Never touch password fields or KeyCraft's own Settings/Sandbox window (regardless of exe filename)
                        if app_ctx.is_password_field
                            || app_ctx.process_name.eq_ignore_ascii_case("keycraft.exe")
                            || app_ctx.process_name.eq_ignore_ascii_case(&self_exe_name)
                        {
                            if let Ok(mut eng) = state.engine.lock() {
                                eng.reset_buffer();
                            }
                            continue;
                        }

                        // Check cached parsed action hotkeys (zero heap allocations per keystroke)
                        if matches_parsed_keydown(
                            &cached_hotkeys.undo,
                            vk_code,
                            ctrl,
                            alt,
                            shift,
                            win,
                        ) {
                            run_engine_input(&app, &state, EngineInput::UndoLast, &app_ctx, 0);
                            continue;
                        }

                        if matches_parsed_keydown(
                            &cached_hotkeys.swap_symbol,
                            vk_code,
                            ctrl,
                            alt,
                            shift,
                            win,
                        ) {
                            let layout = state.platform.current_layout();
                            run_engine_input(
                                &app,
                                &state,
                                EngineInput::SwapLastSymbol { layout },
                                &app_ctx,
                                0,
                            );
                            continue;
                        }

                        if matches_parsed_keydown(
                            &cached_hotkeys.convert,
                            vk_code,
                            ctrl,
                            alt,
                            shift,
                            win,
                        ) {
                            handle_convert_hotkey(&app, &state, &app_ctx);
                            continue;
                        }

                        if matches_parsed_keydown(
                            &cached_hotkeys.cycle_case,
                            vk_code,
                            ctrl,
                            alt,
                            shift,
                            win,
                        ) {
                            handle_cycle_case_hotkey(&app, &state, &app_ctx);
                            continue;
                        }

                        if matches_parsed_keydown(
                            &cached_hotkeys.add_dict,
                            vk_code,
                            ctrl,
                            alt,
                            shift,
                            win,
                        ) {
                            handle_add_to_dictionary_hotkey(&state);
                            continue;
                        }

                        // Any other Ctrl/Alt/Win shortcut resets transient word buffer without
                        // falsely arming sentence capitalization mid-sentence (e.g. Win+Space, Ctrl+Z, Ctrl+Backspace).
                        if ctrl || alt || win {
                            if let Ok(mut eng) = state.engine.lock() {
                                eng.reset_for_edit();
                            }
                            continue;
                        }

                        // Map standard editing/navigation keys without calling ToUnicodeEx
                        let input = match vk_code {
                            VK_BACK => EngineInput::Backspace,
                            VK_SPACE => EngineInput::Space {
                                layout: state.platform.current_layout(),
                            },
                            VK_TAB => EngineInput::Tab {
                                layout: state.platform.current_layout(),
                            },
                            VK_RETURN => EngineInput::Enter {
                                layout: state.platform.current_layout(),
                            },
                            VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN | VK_HOME | VK_END | VK_PRIOR
                            | VK_NEXT | VK_DELETE | VK_ESCAPE => EngineInput::EditReset,
                            _ => {
                                let (ch, layout) = state
                                    .platform
                                    .resolve_key(vk_code, scan_code, shift, caps_lock);
                                match ch {
                                    Some(c) => EngineInput::Char { ch: c, layout },
                                    None => continue,
                                }
                            }
                        };

                        run_engine_input(&app, &state, input, &app_ctx, 1);
                    }
                }
            }
        })
        .expect("spawn KeyCraft daemon loop");
}

fn run_engine_input(
    app: &AppHandle,
    state: &AppState,
    input: EngineInput,
    app_ctx: &ActiveAppState,
    settle_ms: u64,
) {
    let (action, config_to_save) = {
        let Ok(mut eng) = state.engine.lock() else {
            return;
        };
        let act = eng.process(input, app_ctx);
        let save_cfg = match &act {
            EngineAction::ReplaceText {
                auto_learned_word: Some(_),
                ..
            } => Some(eng.config().clone()),
            _ => None,
        };
        (act, save_cfg)
    };

    // Execute text injection FIRST before any disk I/O or IPC emit so auto-learning never stutters typing.
    match action {
        EngineAction::NoOp => {}
        EngineAction::ReplaceText {
            backspace_count,
            text,
            switch_layout,
            prefix_skip_chars,
            ..
        } => {
            let (send_bs, send_text) =
                EngineAction::minimal_replace_slice(backspace_count, &text, prefix_skip_chars);
            if settle_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(settle_ms));
            }
            let _ = state
                .platform
                .replace_text(send_bs, send_text, switch_layout);
        }
        EngineAction::InsertText { text, .. } => {
            if settle_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(settle_ms));
            }
            let _ = state.platform.insert_text(&text);
        }
    }

    if let Some(cfg) = config_to_save {
        if let Ok(mut sb) = state.sandbox_engine.lock() {
            sb.update_config(cfg.clone());
        }
        let app_clone = app.clone();
        std::thread::spawn(move || {
            let _ = store::save_config(&cfg);
            let _ = app_clone.emit("config-updated", &cfg);
            crate::logger::log_line("INFO", "auto-learned word saved to user dictionary");
        });
    }
}

fn handle_convert_hotkey(app: &AppHandle, state: &AppState, app_ctx: &ActiveAppState) {
    let engine_arc = Arc::clone(&state.engine);
    let converted_selection = state
        .platform
        .transform_selection(&|selected| {
            let eng = engine_arc.lock().ok()?;
            let (out, lang) = eng.convert_selected_text(selected);
            if out == selected {
                None
            } else {
                Some((out, Some(lang)))
            }
        })
        .unwrap_or(false);

    if !converted_selection {
        run_engine_input(app, state, EngineInput::ManualConvertLastWord, app_ctx, 0);
    }
}

fn handle_cycle_case_hotkey(app: &AppHandle, state: &AppState, app_ctx: &ActiveAppState) {
    let engine_arc = Arc::clone(&state.engine);
    let cycled_selection = state
        .platform
        .transform_selection(&|selected| {
            let eng = engine_arc.lock().ok()?;
            let out = eng.cycle_selected_case(selected);
            if out == selected {
                None
            } else {
                Some((out, None))
            }
        })
        .unwrap_or(false);

    if !cycled_selection {
        run_engine_input(app, state, EngineInput::ManualCycleCaseLastWord, app_ctx, 0);
    }
}

fn handle_add_to_dictionary_hotkey(state: &AppState) {
    let Ok(Some(selected)) = state.platform.read_selection_text() else {
        return;
    };
    let word = selected
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphabetic() && c != '-' && c != '\'');
    if word.is_empty() {
        return;
    }
    let cfg_to_save = {
        let Ok(mut eng) = state.engine.lock() else {
            return;
        };
        if eng.add_user_word(word, WordSource::Manual) {
            Some(eng.config().clone())
        } else {
            None
        }
    };
    if let Some(cfg) = cfg_to_save {
        let _ = store::save_config(&cfg);
    }
}
