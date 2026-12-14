//! Unified deterministic event processing pipeline for KeyCraft (`< 2 ms` per event).
//! Consumed identically by the Windows 11 background daemon and the Settings UI Sandbox.

use std::time::Instant;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::buffer::InputBuffer;
use crate::config::{KeyCraftConfig, Language, SnippetActivation, UserWordEntry, WordSource};
use crate::dictionary::Dictionary;
use crate::history::{CorrectionHistory, CorrectionKind, UndoRecord};
use crate::keymap::{convert_layout_auto, swap_special_symbol};
use crate::lists_case::{cycle_case, evaluate_smart_list_enter, SmartListAction};
use crate::snippets::SnippetMatcher;
use crate::switcher::{
    capitalize_first, evaluate_layout_switch, try_convert_prefix_token, SwitchKind,
};
use crate::typo::fix_typo;

const MAX_PENDING_PREFIX_TOKENS: usize = 4;
const MAX_PENDING_PREFIX_CHARS: usize = 24;
const DOUBLE_SPACE_PERIOD_WINDOW_MS: u128 = 1_500;

struct PendingPrefixToken {
    text: String,
    delimiter: char,
}

impl Drop for PendingPrefixToken {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// Logical input events fed into the cross-platform engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineInput {
    /// Printable character typed by the user.
    Char { ch: char, layout: Language },
    /// Space key pressed.
    Space { layout: Language },
    /// Tab key pressed.
    Tab { layout: Language },
    /// Enter / Return key pressed.
    Enter { layout: Language },
    /// Backspace key pressed.
    Backspace,
    /// Focus change or explicit new-field reset (arms `always_capitalize_first`).
    ResetContext,
    /// Mid-sentence editing reset (mouse click, arrow keys, Delete, Escape, Ctrl/Alt/Win shortcuts):
    /// clears word buffers without falsely arming capitalization mid-sentence.
    EditReset,
    /// User pressed Undo hotkey (e.g. `Escape` or single-tap `LAlt`).
    UndoLast,
    /// User pressed single special-symbol swap key (e.g. single-tap `RAlt`).
    SwapLastSymbol { layout: Language },
    /// User pressed manual convert hotkey on the last typed word (when nothing is selected).
    ManualConvertLastWord,
    /// User pressed cycle-case hotkey on the last typed word (when nothing is selected).
    ManualCycleCaseLastWord,
}

/// Active application context evaluated per event.
#[derive(Debug, Clone, Default)]
pub struct ActiveAppState {
    pub process_name: String,
    pub is_password_field: bool,
}

/// Deterministic output actions for the platform injector or UI sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineAction {
    NoOp,
    /// Delete `backspace_count` characters and type `text` (optionally switching OS layout).
    ReplaceText {
        backspace_count: usize,
        text: String,
        switch_layout: Option<Language>,
        reason: String,
        elapsed_us: u64,
        auto_learned_word: Option<String>,
        /// Number of leading identical characters shared between replaced and replacement text
        /// so the OS injector can skip them for flicker-free minimal-diff injection.
        #[serde(skip)]
        prefix_skip_chars: usize,
    },
    /// Insert text without deleting prior characters (e.g. smart list continuation after Enter).
    InsertText {
        text: String,
        reason: String,
        elapsed_us: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackspaceUndoStage {
    Idle,
    /// Caret sits right after the trailing delimiter of a replaced word (`привет |`).
    AfterDelimiter,
    /// Caret sits flush at the end of a replaced word (`привет|`); next Backspace cancels the replacement.
    FlushAtWordEnd,
}

pub struct KeyCraftEngine {
    config: KeyCraftConfig,
    dict: Dictionary,
    snippets: SnippetMatcher,
    buffer: InputBuffer,
    history: CorrectionHistory,
    current_layout: Language,
    just_replaced_last_word: bool,
    backspace_undo_stage: BackspaceUndoStage,
    /// Word just restored by Backspace-undo; suppresses immediate re-correction on the following delimiter.
    skip_next_auto_for_word: Option<String>,
    /// Ephemeral RAM-only queue of immediately preceding unconverted tokens on the same line
    /// (e.g. `F`, `r`, `Z`, `d`) eligible for retroactive conversion when the next word switches layout.
    pending_prefix: Vec<PendingPrefixToken>,
    /// Timestamp of the single trailing space just committed after a non-empty token,
    /// armed for fast double-space → `. ` conversion.
    last_single_space_at: Option<Instant>,
}

impl KeyCraftEngine {
    #[must_use]
    pub fn new(config: KeyCraftConfig) -> Self {
        let dict = Dictionary::load_embedded(&config.dictionary);
        let snippets = SnippetMatcher::compile(&config.snippets);
        let mut buffer = InputBuffer::new();
        if config.lists_case.always_capitalize_first {
            buffer.set_sentence_start(true);
        }
        Self {
            config,
            dict,
            snippets,
            buffer,
            history: CorrectionHistory::new(),
            current_layout: Language::En,
            just_replaced_last_word: false,
            backspace_undo_stage: BackspaceUndoStage::Idle,
            skip_next_auto_for_word: None,
            pending_prefix: Vec::with_capacity(MAX_PENDING_PREFIX_TOKENS),
            last_single_space_at: None,
        }
    }

    fn clear_pending_prefix(&mut self) {
        for tok in &mut self.pending_prefix {
            tok.text.zeroize();
        }
        self.pending_prefix.clear();
    }

    fn push_pending_prefix(&mut self, text: String, delimiter: char) {
        if delimiter != ' '
            || text.is_empty()
            || text.chars().count() > MAX_PENDING_PREFIX_CHARS
            || crate::guards::check_word_guards(&text) != crate::guards::GuardVerdict::Allow
        {
            self.clear_pending_prefix();
            return;
        }
        if self.pending_prefix.len() >= MAX_PENDING_PREFIX_TOKENS {
            let mut evicted = self.pending_prefix.remove(0);
            evicted.text.zeroize();
        }
        self.pending_prefix.push(PendingPrefixToken { text, delimiter });
    }

    #[must_use]
    pub fn config(&self) -> &KeyCraftConfig {
        &self.config
    }

    #[must_use]
    pub fn dictionary(&self) -> &Dictionary {
        &self.dict
    }

    pub fn update_config(&mut self, config: KeyCraftConfig) {
        self.dict.sync_user_words(&config.dictionary);
        self.snippets = SnippetMatcher::compile(&config.snippets);
        if config.lists_case.always_capitalize_first
            && self.buffer.current_line().is_empty()
            && self.buffer.current_word().is_empty()
        {
            self.buffer.set_sentence_start(true);
        }
        self.config = config;
    }

    pub fn add_user_word(&mut self, word: &str, source: WordSource) -> bool {
        let norm = word
            .trim()
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'')
            .to_lowercase();
        if norm.is_empty() {
            return false;
        }
        if self.dict.add_user_word(&norm) {
            self.config.dictionary.push(UserWordEntry { word: norm, source });
            return true;
        }
        false
    }

    pub fn reset_buffer(&mut self) {
        self.buffer.clear_all();
        if self.config.lists_case.always_capitalize_first {
            self.buffer.set_sentence_start(true);
        }
        self.history.clear_last();
        self.clear_pending_prefix();
        self.just_replaced_last_word = false;
        self.backspace_undo_stage = BackspaceUndoStage::Idle;
        self.skip_next_auto_for_word = None;
        self.last_single_space_at = None;
    }

    /// Reset transient word/undo context after mid-sentence editing (mouse click, arrows,
    /// Delete, or Ctrl/Alt/Win shortcuts) without falsely capitalizing the next word.
    pub fn reset_for_edit(&mut self) {
        self.buffer.clear_for_edit();
        self.history.clear_last();
        self.clear_pending_prefix();
        self.just_replaced_last_word = false;
        self.backspace_undo_stage = BackspaceUndoStage::Idle;
        self.skip_next_auto_for_word = None;
        self.last_single_space_at = None;
    }

    /// Convert arbitrary selected text manually (preserving words/punctuation).
    #[must_use]
    pub fn convert_selected_text(&self, text: &str) -> (String, Language) {
        convert_layout_auto(text)
    }

    /// Cycle case of arbitrary selected text (`привет мир` → `Привет мир` → `ПРИВЕТ МИР` → `Привет Мир`).
    #[must_use]
    pub fn cycle_selected_case(&self, text: &str) -> String {
        cycle_case(text)
    }

    /// Process a single input event under the active app context.
    pub fn process(&mut self, input: EngineInput, app: &ActiveAppState) -> EngineAction {
        let started = Instant::now();

        // Zero-Keylogger invariant: password fields IMMEDIATELY zeroize and bypass everything.
        if app.is_password_field || !self.config.enabled {
            self.buffer.clear_all();
            self.history.clear_last();
            self.clear_pending_prefix();
            self.last_single_space_at = None;
            return EngineAction::NoOp;
        }

        // Zero-alloc per-app rule lookup (copy only 5 booleans instead of cloning String fields).
        let (disable_all, allow_layout, allow_typos, allow_snippets, allow_lists) =
            match self.config.find_app_rule(&app.process_name) {
                Some(r) => (
                    r.disable_all,
                    !r.disable_auto_switch,
                    !r.disable_typos,
                    !r.disable_snippets,
                    !r.disable_lists,
                ),
                None => (false, true, true, true, true),
            };
        if disable_all {
            self.buffer.clear_all();
            self.clear_pending_prefix();
            self.last_single_space_at = None;
            return EngineAction::NoOp;
        }

        match input {
            EngineInput::ResetContext => {
                self.reset_buffer();
                EngineAction::NoOp
            }
            EngineInput::EditReset => {
                self.reset_for_edit();
                EngineAction::NoOp
            }
            EngineInput::Backspace => self.handle_backspace(started),
            EngineInput::UndoLast => {
                self.clear_pending_prefix();
                self.backspace_undo_stage = BackspaceUndoStage::Idle;
                self.skip_next_auto_for_word = None;
                self.last_single_space_at = None;
                self.handle_undo(started)
            }
            EngineInput::SwapLastSymbol { layout } => {
                self.current_layout = layout;
                self.clear_pending_prefix();
                self.backspace_undo_stage = BackspaceUndoStage::Idle;
                self.skip_next_auto_for_word = None;
                self.last_single_space_at = None;
                self.handle_symbol_swap(layout, started)
            }
            EngineInput::ManualConvertLastWord => {
                self.clear_pending_prefix();
                self.backspace_undo_stage = BackspaceUndoStage::Idle;
                self.skip_next_auto_for_word = None;
                self.last_single_space_at = None;
                self.handle_manual_convert_last_word(started)
            }
            EngineInput::ManualCycleCaseLastWord => {
                self.clear_pending_prefix();
                self.backspace_undo_stage = BackspaceUndoStage::Idle;
                self.skip_next_auto_for_word = None;
                self.last_single_space_at = None;
                self.handle_manual_cycle_case(started)
            }
            EngineInput::Char { ch, layout } => {
                self.current_layout = layout;
                self.just_replaced_last_word = false;
                self.backspace_undo_stage = BackspaceUndoStage::Idle;
                self.last_single_space_at = None;
                if !is_trailing_punctuation(ch) {
                    self.skip_next_auto_for_word = None;
                }
                self.history.clear_last();

                // Instant removal of space(s) immediately before unambiguous punctuation marks
                // (e.g. `привет ,` -> `привет,`, `как дела ?` -> `как дела?`, `привет (мир )` -> `привет (мир)`).
                // Layout-ambiguous keys in EN (`,`, `.`, `;`, `:`, `]`) and emoticon starters (`:`, `;`)
                // are handled on delimiter so EN->RU words (`,sk` -> `был`) and `:)` / `;)` are never broken.
                if allow_lists
                    && self.config.lists_case.remove_space_before_punctuation
                    && self.buffer.current_word().is_empty()
                    && is_instant_trim_punctuation(ch, layout)
                {
                    let spaces_before = self.buffer.trailing_spaces_after_text();
                    if spaces_before > 0 {
                        self.buffer.trim_line_trailing_spaces(spaces_before);
                        self.buffer.push_line_char(ch);
                        self.buffer.set_last_char(Some(ch));
                        self.clear_pending_prefix();
                        if matches!(ch, '.' | '!' | '?')
                            && self.config.lists_case.auto_capitalize_sentences
                        {
                            self.buffer.set_sentence_start(true);
                        }
                        let mut orig = " ".repeat(spaces_before);
                        orig.push(ch);
                        let repl = ch.to_string();
                        self.history.record(UndoRecord {
                            original_word: orig,
                            replaced_word: repl.clone(),
                            trailing_delimiter: None,
                            restore_layout: None,
                            kind: CorrectionKind::PunctuationSpacing,
                        });
                        return EngineAction::ReplaceText {
                            backspace_count: spaces_before + 1,
                            text: repl,
                            switch_layout: None,
                            reason: "удаление пробела перед знаком препинания".to_string(),
                            elapsed_us: started.elapsed().as_micros() as u64,
                            auto_learned_word: None,
                            prefix_skip_chars: 0,
                        };
                    }
                }

                self.buffer.push_word_char(ch);

                // Check Instant snippets on suffix of current word buffer.
                if allow_snippets {
                    if let Some(m) = self.snippets.match_instant(self.buffer.current_word()) {
                        let repl = m.replacement.clone();
                        let prefix_skip = common_prefix_chars(&m.trigger, &repl);
                        self.buffer.clear_word_only();
                        self.buffer.replace_line_suffix(m.trigger_char_len, &repl);
                        self.clear_pending_prefix();
                        self.buffer.set_last_char(repl.chars().last());
                        self.history.record(UndoRecord {
                            original_word: m.trigger,
                            replaced_word: repl.clone(),
                            trailing_delimiter: None,
                            restore_layout: None,
                            kind: CorrectionKind::Snippet,
                        });
                        self.backspace_undo_stage = BackspaceUndoStage::FlushAtWordEnd;
                        return EngineAction::ReplaceText {
                            backspace_count: m.trigger_char_len,
                            text: repl,
                            switch_layout: None,
                            reason: format!("сниппет ({})", m.snippet_id),
                            elapsed_us: started.elapsed().as_micros() as u64,
                            auto_learned_word: None,
                            prefix_skip_chars: prefix_skip,
                        };
                    }
                }

                EngineAction::NoOp
            }
            EngineInput::Space { layout } => {
                self.current_layout = layout;
                self.handle_delimiter(
                    ' ',
                    SnippetActivation::Space,
                    layout,
                    allow_layout,
                    allow_typos,
                    allow_snippets,
                    allow_lists,
                    started,
                )
            }
            EngineInput::Tab { layout } => {
                self.current_layout = layout;
                self.handle_delimiter(
                    '\t',
                    SnippetActivation::Tab,
                    layout,
                    allow_layout,
                    allow_typos,
                    allow_snippets,
                    allow_lists,
                    started,
                )
            }
            EngineInput::Enter { layout } => {
                self.current_layout = layout;
                self.last_single_space_at = None;
                let line_snapshot = self.buffer.current_line().to_string();

                // 1. Smart list continuation / exit on Enter (takes priority when line is a list item and word is empty or normal).
                if allow_lists && self.config.lists_case.smart_lists {
                    if let Some(list_action) = evaluate_smart_list_enter(&line_snapshot) {
                        self.buffer.clear_word_only();
                        self.buffer.clear_line();
                        self.clear_pending_prefix();
                        self.buffer.set_sentence_start(true);
                        match list_action {
                            SmartListAction::ExitEmptyItem { erase_chars } => {
                                // Erase the newline that Enter just inserted (+1) AND the empty marker.
                                return EngineAction::ReplaceText {
                                    backspace_count: erase_chars + 1,
                                    text: String::new(),
                                    switch_layout: None,
                                    reason: "выход из списка".to_string(),
                                    elapsed_us: started.elapsed().as_micros() as u64,
                                    auto_learned_word: None,
                                    prefix_skip_chars: 0,
                                };
                            }
                            SmartListAction::InsertNextMarker(marker) => {
                                for c in marker.chars() {
                                    self.buffer.push_line_char(c);
                                }
                                return EngineAction::InsertText {
                                    text: marker,
                                    reason: "продолжение списка".to_string(),
                                    elapsed_us: started.elapsed().as_micros() as u64,
                                };
                            }
                        }
                    }
                }

                let action = self.handle_delimiter(
                    '\n',
                    SnippetActivation::Space,
                    layout,
                    allow_layout,
                    allow_typos,
                    false,
                    allow_lists,
                    started,
                );
                self.buffer.clear_line();
                self.clear_pending_prefix();
                self.buffer.set_sentence_start(true);
                action
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_delimiter(
        &mut self,
        delimiter: char,
        snippet_activation: SnippetActivation,
        layout: Language,
        allow_layout: bool,
        allow_typos: bool,
        allow_snippets: bool,
        allow_lists: bool,
        started: Instant,
    ) -> EngineAction {
        let spaces_before_word = self.buffer.trailing_spaces_before_current_word();
        let word = self.buffer.commit_word();
        self.buffer.push_line_char(delimiter);
        self.buffer.set_last_char(Some(delimiter));
        self.backspace_undo_stage = BackspaceUndoStage::Idle;
        let skip_word = self.skip_next_auto_for_word.take();

        if word.is_empty() {
            let prev_space_at = self.last_single_space_at.take();
            if delimiter != ' ' {
                self.clear_pending_prefix();
                return EngineAction::NoOp;
            }

            // Fast double-space after a word -> `. ` (e.g. `привет  ` -> `привет. `)
            if allow_lists
                && self.config.lists_case.double_space_period
                && prev_space_at.is_some_and(|t| {
                    started.saturating_duration_since(t).as_millis()
                        <= DOUBLE_SPACE_PERIOD_WINDOW_MS
                })
            {
                let eligible = self
                    .buffer
                    .current_line()
                    .strip_suffix("  ")
                    .is_some_and(is_double_space_period_eligible);
                if eligible {
                    self.buffer.replace_line_suffix(2, ". ");
                    self.clear_pending_prefix();
                    self.buffer
                        .set_sentence_start(self.config.lists_case.auto_capitalize_sentences);
                    self.just_replaced_last_word = false;
                    self.history.record(UndoRecord {
                        original_word: " ".to_string(),
                        replaced_word: ".".to_string(),
                        trailing_delimiter: Some(' '),
                        restore_layout: None,
                        kind: CorrectionKind::DoubleSpacePeriod,
                    });
                    return EngineAction::ReplaceText {
                        backspace_count: 2,
                        text: ". ".to_string(),
                        switch_layout: None,
                        reason: "двойной пробел → точка".to_string(),
                        elapsed_us: started.elapsed().as_micros() as u64,
                        auto_learned_word: None,
                        prefix_skip_chars: 0,
                    };
                }
            }

            return EngineAction::NoOp;
        }

        self.last_single_space_at = if delimiter == ' ' { Some(started) } else { None };

        let was_sentence_start = self.buffer.is_sentence_start();
        let should_capitalize_here = was_sentence_start
            && (self.config.lists_case.auto_capitalize_sentences
                || self.config.lists_case.always_capitalize_first);
        let ends_sentence = word.ends_with('.') || word.ends_with('!') || word.ends_with('?');
        self.buffer
            .set_sentence_start(ends_sentence && self.config.lists_case.auto_capitalize_sentences);

        // If the user just cancelled a correction via double-Backspace and now presses Space/Tab/Enter
        // (optionally after trailing punctuation like `,` or `.`), keep the restored word as-is.
        if let Some(ref suppressed) = skip_word {
            let trimmed = word.trim_end_matches(is_trailing_punctuation);
            if word == *suppressed || (!trimmed.is_empty() && trimmed == suppressed.as_str()) {
                self.clear_pending_prefix();
                let _ = layout;
                return EngineAction::NoOp;
            }
        }

        // 0. Remove space(s) before standalone punctuation tokens (`hello , `, `пример : `, `один ; `, `hello ... `)
        if allow_lists
            && self.config.lists_case.remove_space_before_punctuation
            && spaces_before_word > 0
            && is_delimiter_trim_punctuation_token(&word)
        {
            self.buffer
                .trim_line_spaces_before_tail(word.len() + delimiter.len_utf8(), spaces_before_word);
            if delimiter == ' ' && spaces_before_word == 1 {
                if let Some(last_tok) = self.pending_prefix.last_mut() {
                    last_tok.text.push_str(&word);
                }
            } else {
                self.clear_pending_prefix();
            }

            let mut orig = " ".repeat(spaces_before_word);
            orig.push_str(&word);
            let mut out_text = word.clone();
            out_text.push(delimiter);

            self.buffer.update_last_completed_word(&word);
            self.just_replaced_last_word = true;
            self.history.record(UndoRecord {
                original_word: orig,
                replaced_word: word.clone(),
                trailing_delimiter: Some(delimiter),
                restore_layout: None,
                kind: CorrectionKind::PunctuationSpacing,
            });

            return EngineAction::ReplaceText {
                backspace_count: spaces_before_word + word.chars().count() + 1,
                text: out_text,
                switch_layout: None,
                reason: "удаление пробела перед знаком препинания".to_string(),
                elapsed_us: started.elapsed().as_micros() as u64,
                auto_learned_word: None,
                prefix_skip_chars: 0,
            };
        }

        // 1. Snippets on Space / Tab
        if allow_snippets {
            if let Some(m) = self.snippets.match_on_delimiter(&word, snippet_activation) {
                self.clear_pending_prefix();
                let mut replacement = m.replacement.clone();
                let trailing_delim = if delimiter == ' ' {
                    replacement.push(' ');
                    Some(' ')
                } else {
                    None
                };
                let erase = m.trigger_char_len + 1;
                let prefix_skip = common_prefix_chars(&word, &replacement);
                self.buffer.replace_line_suffix(erase, &replacement);
                self.buffer.update_last_completed_word(&m.replacement);
                self.just_replaced_last_word = true;
                self.history.record(UndoRecord {
                    original_word: word,
                    replaced_word: m.replacement,
                    trailing_delimiter: trailing_delim,
                    restore_layout: None,
                    kind: CorrectionKind::Snippet,
                });
                self.backspace_undo_stage = if trailing_delim.is_some() {
                    BackspaceUndoStage::AfterDelimiter
                } else {
                    BackspaceUndoStage::FlushAtWordEnd
                };
                return EngineAction::ReplaceText {
                    backspace_count: erase,
                    text: replacement,
                    switch_layout: None,
                    reason: format!("сниппет ({})", m.snippet_id),
                    elapsed_us: started.elapsed().as_micros() as u64,
                    auto_learned_word: None,
                    prefix_skip_chars: prefix_skip,
                };
            }
        }

        // 2. Auto Layout Switch & Accidental CapsLock
        if allow_layout {
            if let Some(decision) = evaluate_layout_switch(&word, &self.dict, &self.config.layout) {
                let (target_layout, kind, reason) = match decision.kind {
                    SwitchKind::LayoutSwitch { target_layout } => (
                        Some(target_layout),
                        CorrectionKind::LayoutSwitch,
                        format!("раскладка → {}", target_layout.label()),
                    ),
                    SwitchKind::CapsLockFix => (
                        None,
                        CorrectionKind::CapsLockFix,
                        "исправление CapsLock".to_string(),
                    ),
                    SwitchKind::LayoutAndCapsLockFix { target_layout } => (
                        Some(target_layout),
                        CorrectionKind::LayoutSwitch,
                        format!("раскладка → {} + CapsLock", target_layout.label()),
                    ),
                };

                // Retroactively convert immediately preceding short/ambiguous tokens on the same line
                // (e.g. `F ns` -> `А ты`, `F r 'njve` -> `А к этому`, `Z d 'njv` -> `Я в этом`).
                let mut retro_pairs: Vec<(String, String, char)> = Vec::new();
                if let Some(target_lang) = target_layout {
                    for tok in self.pending_prefix.iter().rev() {
                        if let Some(conv) = try_convert_prefix_token(
                            &tok.text,
                            target_lang,
                            &self.dict,
                            &self.config.layout,
                        ) {
                            retro_pairs.push((tok.text.clone(), conv, tok.delimiter));
                        } else {
                            break;
                        }
                    }
                    retro_pairs.reverse();
                }
                self.clear_pending_prefix();

                let mut final_word = decision.replacement;
                if retro_pairs.is_empty()
                    && should_capitalize_here
                    && final_word.chars().next().is_some_and(char::is_lowercase)
                {
                    final_word = capitalize_first(&final_word);
                }

                let (orig_combined, repl_combined) = if retro_pairs.is_empty() {
                    (word.clone(), final_word.clone())
                } else {
                    let mut orig_acc = String::new();
                    let mut repl_acc = String::new();
                    for (orig_tok, repl_tok, tok_delim) in &retro_pairs {
                        orig_acc.push_str(orig_tok);
                        orig_acc.push(*tok_delim);
                        repl_acc.push_str(repl_tok);
                        repl_acc.push(*tok_delim);
                    }
                    orig_acc.push_str(&word);
                    repl_acc.push_str(&final_word);
                    (orig_acc, repl_acc)
                };

                let switch_os = if self.config.layout.switch_system_layout {
                    target_layout
                } else {
                    None
                };

                let mut out_text = repl_combined.clone();
                out_text.push(delimiter);
                let erase = orig_combined.chars().count() + 1;
                let prefix_skip = common_prefix_chars(&orig_combined, &repl_combined);
                self.buffer.replace_line_suffix(erase, &out_text);

                self.buffer.update_last_completed_word(&final_word);
                self.just_replaced_last_word = true;
                self.history.record(UndoRecord {
                    original_word: orig_combined,
                    replaced_word: repl_combined,
                    trailing_delimiter: Some(delimiter),
                    restore_layout: target_layout.map(Language::opposite),
                    kind,
                });
                self.backspace_undo_stage = BackspaceUndoStage::AfterDelimiter;

                return EngineAction::ReplaceText {
                    backspace_count: erase,
                    text: out_text,
                    switch_layout: switch_os,
                    reason,
                    elapsed_us: started.elapsed().as_micros() as u64,
                    auto_learned_word: None,
                    prefix_skip_chars: prefix_skip,
                };
            }
        }

        // 3. Offline Deterministic Typo Correction (DL = 1)
        if allow_typos {
            if let Some(mut fixed) = fix_typo(&word, &self.dict, &self.config.typos) {
                self.clear_pending_prefix();
                if should_capitalize_here && fixed.chars().next().is_some_and(char::is_lowercase) {
                    fixed = capitalize_first(&fixed);
                }
                let mut out_text = fixed.clone();
                out_text.push(delimiter);
                let erase = word.chars().count() + 1;
                let prefix_skip = common_prefix_chars(&word, &fixed);
                self.buffer.replace_line_suffix(erase, &out_text);

                self.buffer.update_last_completed_word(&fixed);
                self.just_replaced_last_word = true;
                self.history.record(UndoRecord {
                    original_word: word,
                    replaced_word: fixed,
                    trailing_delimiter: Some(delimiter),
                    restore_layout: None,
                    kind: CorrectionKind::TypoFix,
                });
                self.backspace_undo_stage = BackspaceUndoStage::AfterDelimiter;

                return EngineAction::ReplaceText {
                    backspace_count: erase,
                    text: out_text,
                    switch_layout: None,
                    reason: "исправление опечатки".to_string(),
                    elapsed_us: started.elapsed().as_micros() as u64,
                    auto_learned_word: None,
                    prefix_skip_chars: prefix_skip,
                };
            }
        }

        // 4. Optional Sentence / First-Word Auto-Capitalization
        if should_capitalize_here
            && word.chars().next().is_some_and(char::is_lowercase)
            && crate::guards::check_word_guards(&word) == crate::guards::GuardVerdict::Allow
        {
            let cap = capitalize_first(&word);
            if cap != word {
                let mut out_text = cap.clone();
                out_text.push(delimiter);
                let erase = word.chars().count() + 1;
                self.buffer.replace_line_suffix(erase, &out_text);
                self.buffer.update_last_completed_word(&cap);
                self.just_replaced_last_word = true;
                self.push_pending_prefix(cap.clone(), delimiter);
                self.history.record(UndoRecord {
                    original_word: word,
                    replaced_word: cap,
                    trailing_delimiter: Some(delimiter),
                    restore_layout: None,
                    kind: CorrectionKind::AutoCapitalize,
                });
                self.backspace_undo_stage = BackspaceUndoStage::AfterDelimiter;
                return EngineAction::ReplaceText {
                    backspace_count: erase,
                    text: out_text,
                    switch_layout: None,
                    reason: "автокапитализация".to_string(),
                    elapsed_us: started.elapsed().as_micros() as u64,
                    auto_learned_word: None,
                    prefix_skip_chars: 0,
                };
            }
        }

        self.push_pending_prefix(word, delimiter);
        let _ = layout;
        EngineAction::NoOp
    }

    fn handle_backspace(&mut self, started: Instant) -> EngineAction {
        self.last_single_space_at = None;
        let crossed_word_boundary = self.buffer.current_word().is_empty();
        let line_was_non_empty = !self.buffer.current_line().is_empty();
        self.buffer.pop_char();
        if crossed_word_boundary {
            self.clear_pending_prefix();
        }
        // Only re-arm first-letter capitalization when the user genuinely erased back to column 0
        // of an untruncated line (never when pressing Backspace after a mid-sentence click/arrow/wrap).
        if line_was_non_empty
            && !self.buffer.was_line_truncated()
            && self.buffer.current_line().is_empty()
        {
            self.buffer.mark_at_line_start();
            if self.config.lists_case.always_capitalize_first {
                self.buffer.set_sentence_start(true);
            }
        }
        self.just_replaced_last_word = false;
        self.skip_next_auto_for_word = None;

        if !self.config.layout.undo_on_backspace || self.history.peek_last().is_none() {
            self.backspace_undo_stage = BackspaceUndoStage::Idle;
            return EngineAction::NoOp;
        }

        match self.backspace_undo_stage {
            BackspaceUndoStage::Idle => EngineAction::NoOp,
            BackspaceUndoStage::AfterDelimiter => {
                // First Backspace erased the trailing space/delimiter; caret is now flush against the replaced word.
                self.backspace_undo_stage = BackspaceUndoStage::FlushAtWordEnd;
                EngineAction::NoOp
            }
            BackspaceUndoStage::FlushAtWordEnd => {
                // Second Backspace (while flush against the replaced word) cancels the replacement instead of
                // deleting the last character. Because the OS/editor already removed 1 char for this Backspace,
                // erase the remaining `replaced_word.len() - 1` chars and restore `original_word`.
                self.backspace_undo_stage = BackspaceUndoStage::Idle;
                let Some((rec, learned)) = self.history.pop_undo(
                    self.config.layout.auto_learn_enabled,
                    self.config.layout.auto_learn_threshold,
                ) else {
                    return EngineAction::NoOp;
                };

                let mut learned_added = None;
                if let Some(word_to_learn) = learned {
                    if self.add_user_word(&word_to_learn, WordSource::AutoLearned) {
                        learned_added = Some(word_to_learn);
                    }
                }

                let remaining_to_erase = rec.replaced_word.chars().count().saturating_sub(1);
                let remaining_prefix_str: String = rec
                    .replaced_word
                    .chars()
                    .take(remaining_to_erase)
                    .collect();
                let prefix_skip = common_prefix_chars(&remaining_prefix_str, &rec.original_word);
                let restored_tail = rec
                    .original_word
                    .split_whitespace()
                    .last()
                    .unwrap_or(&rec.original_word)
                    .to_string();
                self.buffer
                    .replace_line_suffix(remaining_to_erase, &rec.original_word);
                self.buffer.set_word_only(&restored_tail);
                self.skip_next_auto_for_word = Some(restored_tail);

                EngineAction::ReplaceText {
                    backspace_count: remaining_to_erase,
                    text: rec.original_word,
                    switch_layout: rec.restore_layout,
                    reason: if learned_added.is_some() {
                        "отмена по Backspace (добавлено в белый список)".to_string()
                    } else {
                        "отмена замены по Backspace".to_string()
                    },
                    elapsed_us: started.elapsed().as_micros() as u64,
                    auto_learned_word: learned_added,
                    prefix_skip_chars: prefix_skip,
                }
            }
        }
    }

    fn handle_undo(&mut self, started: Instant) -> EngineAction {
        let Some((rec, learned)) = self.history.pop_undo(
            self.config.layout.auto_learn_enabled,
            self.config.layout.auto_learn_threshold,
        ) else {
            return EngineAction::NoOp;
        };

        let mut learned_added = None;
        if let Some(word_to_learn) = learned {
            if self.add_user_word(&word_to_learn, WordSource::AutoLearned) {
                learned_added = Some(word_to_learn);
            }
        }

        let delim_len = usize::from(rec.trailing_delimiter.is_some());
        let erase = rec.replaced_word.chars().count() + delim_len;
        let mut restored = rec.original_word.clone();
        if let Some(d) = rec.trailing_delimiter {
            restored.push(d);
        }
        let prefix_skip = common_prefix_chars(&rec.replaced_word, &rec.original_word);

        self.buffer.replace_line_suffix(erase, &restored);
        if rec.kind == CorrectionKind::DoubleSpacePeriod {
            self.buffer.set_sentence_start(false);
        } else {
            self.buffer.update_last_completed_word(&rec.original_word);
        }
        self.just_replaced_last_word = false;

        EngineAction::ReplaceText {
            backspace_count: erase,
            text: restored,
            switch_layout: rec.restore_layout,
            reason: if learned_added.is_some() {
                "отмена (слово добавлено в белый список)".to_string()
            } else {
                "отмена последнего действия".to_string()
            },
            elapsed_us: started.elapsed().as_micros() as u64,
            auto_learned_word: learned_added,
            prefix_skip_chars: prefix_skip,
        }
    }

    fn handle_symbol_swap(&mut self, layout: Language, started: Instant) -> EngineAction {
        if !self.config.layout.single_symbol_swap {
            return EngineAction::NoOp;
        }
        let Some(last) = self.buffer.last_char() else {
            return EngineAction::NoOp;
        };
        let Some(swapped) = swap_special_symbol(last, layout) else {
            return EngineAction::NoOp;
        };

        self.buffer.pop_char();
        self.buffer.push_word_char(swapped);

        EngineAction::ReplaceText {
            backspace_count: 1,
            text: swapped.to_string(),
            switch_layout: None,
            reason: format!("спецсимвол {last} → {swapped}"),
            elapsed_us: started.elapsed().as_micros() as u64,
            auto_learned_word: None,
            prefix_skip_chars: 0,
        }
    }

    fn handle_manual_convert_last_word(&mut self, started: Instant) -> EngineAction {
        let (target, had_trailing_space) = if !self.buffer.current_word().is_empty() {
            (self.buffer.current_word().to_string(), false)
        } else if !self.buffer.last_completed_word().is_empty() {
            (self.buffer.last_completed_word().to_string(), true)
        } else {
            return EngineAction::NoOp;
        };

        let (converted, target_lang) = convert_layout_auto(&target);
        if converted == target {
            return EngineAction::NoOp;
        }

        let erase = target.chars().count() + usize::from(had_trailing_space);
        let prefix_skip = common_prefix_chars(&target, &converted);
        let mut text = converted.clone();
        if had_trailing_space {
            text.push(' ');
        }

        self.buffer.replace_line_suffix(erase, &text);
        if had_trailing_space {
            self.buffer.update_last_completed_word(&converted);
        } else {
            self.buffer.set_word_only(&converted);
        }

        EngineAction::ReplaceText {
            backspace_count: erase,
            text,
            switch_layout: Some(target_lang),
            reason: format!("ручная смена → {}", target_lang.label()),
            elapsed_us: started.elapsed().as_micros() as u64,
            auto_learned_word: None,
            prefix_skip_chars: prefix_skip,
        }
    }

    fn handle_manual_cycle_case(&mut self, started: Instant) -> EngineAction {
        let (target, had_trailing_space) = if !self.buffer.current_word().is_empty() {
            (self.buffer.current_word().to_string(), false)
        } else if !self.buffer.last_completed_word().is_empty() {
            (self.buffer.last_completed_word().to_string(), true)
        } else {
            return EngineAction::NoOp;
        };

        let cycled = cycle_case(&target);
        if cycled == target {
            return EngineAction::NoOp;
        }

        let erase = target.chars().count() + usize::from(had_trailing_space);
        let prefix_skip = common_prefix_chars(&target, &cycled);
        let mut text = cycled.clone();
        if had_trailing_space {
            text.push(' ');
        }

        self.buffer.replace_line_suffix(erase, &text);
        if had_trailing_space {
            self.buffer.update_last_completed_word(&cycled);
        } else {
            self.buffer.set_word_only(&cycled);
        }

        EngineAction::ReplaceText {
            backspace_count: erase,
            text,
            switch_layout: None,
            reason: "смена регистра".to_string(),
            elapsed_us: started.elapsed().as_micros() as u64,
            auto_learned_word: None,
            prefix_skip_chars: prefix_skip,
        }
    }
}

impl EngineAction {
    /// Compute minimal `(backspace_count, text_slice)` for OS `SendInput` by skipping
    /// any unchanged leading characters shared between the original and replacement text.
    #[must_use]
    pub fn minimal_replace_slice(
        backspace_count: usize,
        text: &str,
        prefix_skip_chars: usize,
    ) -> (usize, &str) {
        if prefix_skip_chars == 0 || prefix_skip_chars >= backspace_count {
            return (backspace_count, text);
        }
        let byte_offset = text
            .char_indices()
            .nth(prefix_skip_chars)
            .map_or(text.len(), |(idx, _)| idx);
        (backspace_count - prefix_skip_chars, &text[byte_offset..])
    }
}

fn common_prefix_chars(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(ca, cb)| ca == cb)
        .count()
}

fn is_trailing_punctuation(ch: char) -> bool {
    matches!(ch, '.' | ',' | '!' | '?' | ';' | ':' | ')' | ']' | '»' | '"')
}

/// Punctuation marks safe to trim immediately on keystroke (without colliding with EN->RU word
/// starts like `,sk` / `;bpyb` or emoticons like `:)` / `;)`).
fn is_instant_trim_punctuation(ch: char, layout: Language) -> bool {
    match ch {
        '!' | '?' | ')' | '»' | '…' => true,
        ',' | '.' => layout == Language::Ru,
        _ => false,
    }
}

/// Standalone punctuation tokens whose preceding spaces are removed on delimiter (`Space`/`Enter`/`Tab`).
fn is_delimiter_trim_punctuation_token(word: &str) -> bool {
    let char_count = word.chars().count();
    if char_count == 0 || char_count > 4 {
        return false;
    }
    if word == ".." || word.starts_with(":)") || word.starts_with(";)") {
        return false;
    }
    if char_count == 1 {
        return matches!(
            word.chars().next(),
            Some(',' | '.' | '!' | '?' | ';' | ':' | ')' | ']' | '»' | '…')
        );
    }
    word == "..."
        || word.chars().all(|c| matches!(c, '!' | '?' | '…'))
        || (matches!(word.chars().next(), Some(')' | ']' | '»'))
            && word
                .chars()
                .skip(1)
                .all(|c| matches!(c, ',' | '.' | '!' | '?' | ';' | ':')))
}

/// Checks whether the text immediately preceding `"  "` should receive a period (`". "`)
/// on a fast double-space tap (protects indentation, punctuation, emoticons, and list markers).
fn is_double_space_period_eligible(prefix: &str) -> bool {
    let Some(prev_ch) = prefix.chars().last() else {
        return false;
    };
    if prev_ch.is_alphanumeric() || matches!(prev_ch, '%' | '₽' | '$' | '€') {
        return true;
    }
    if prev_ch == ')' {
        let token = prefix.split_whitespace().last().unwrap_or("");
        if token.starts_with('(') {
            return token.chars().any(char::is_alphanumeric);
        }
        // Protect numbered/lettered list markers (`1)`, `12)`, `a)`) and emoticons (`:)`, `))`),
        // while allowing multi-word parenthetical endings like `(привет мир)`.
        return token.chars().any(char::is_alphabetic)
            && (token.chars().count() > 2 || prefix.contains('('));
    }
    if matches!(prev_ch, ']' | '»' | '"' | '\'' | '”' | '’') {
        let token = prefix.split_whitespace().last().unwrap_or("");
        return token.chars().any(char::is_alphanumeric);
    }
    false
}
