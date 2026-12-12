//! Zero-Keylogger RAM-only word and line buffer state machine.
//!
//! Security invariants:
//! - Maximum 64 characters in word buffer (and 128 in ephemeral line prefix for smart lists).
//! - All memory is explicitly overwritten with `zeroize` on reset, focus loss, click, or password field entry.
//! - Buffer contents are NEVER serialized or logged.

use zeroize::Zeroize;

pub const MAX_WORD_CHARS: usize = 64;
pub const MAX_LINE_CHARS: usize = 128;
const LINE_TRIM_CHUNK_CHARS: usize = 32;

#[derive(Default)]
pub struct InputBuffer {
    word: String,
    line: String,
    last_char: Option<char>,
    last_completed_word: String,
    sentence_start: bool,
    overflowed: bool,
    /// True once `self.line` has slid past `MAX_LINE_CHARS` on the current line.
    line_truncated: bool,
    /// True if non-whitespace text existed before the sliding `self.line` window.
    has_text_before_window: bool,
    /// True only at column 0 of a fresh line (before any non-whitespace char or mid-line edit).
    at_line_start: bool,
}

impl Drop for InputBuffer {
    fn drop(&mut self) {
        self.clear_all();
    }
}

impl InputBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            word: String::with_capacity(MAX_WORD_CHARS),
            line: String::with_capacity(MAX_LINE_CHARS),
            last_char: None,
            last_completed_word: String::with_capacity(MAX_WORD_CHARS),
            sentence_start: false,
            overflowed: false,
            line_truncated: false,
            has_text_before_window: false,
            at_line_start: true,
        }
    }

    pub fn push_word_char(&mut self, ch: char) {
        self.last_char = Some(ch);
        self.push_line_char(ch);
        if self.overflowed {
            return;
        }
        if self.word.chars().count() >= MAX_WORD_CHARS {
            self.word.zeroize();
            self.overflowed = true;
            return;
        }
        self.word.push(ch);
    }

    pub fn push_line_char(&mut self, ch: char) {
        if !ch.is_whitespace() {
            self.at_line_start = false;
        }
        if self.line.chars().count() >= MAX_LINE_CHARS {
            // Slide the window instead of wiping `self.line` so punctuation-space trimming
            // and Backspace tracking keep working accurately on paragraphs > 128 chars.
            let drop_bytes = self
                .line
                .char_indices()
                .nth(LINE_TRIM_CHUNK_CHARS)
                .map_or(self.line.len(), |(idx, _)| idx);
            if self.line[..drop_bytes].chars().any(|c| !c.is_whitespace()) {
                self.has_text_before_window = true;
            }
            let tail = self.line[drop_bytes..].to_string();
            self.line.zeroize();
            self.line = tail;
            self.line_truncated = true;
        }
        self.line.push(ch);
    }

    /// Keep `self.line` synchronized with on-screen text after any synthetic replacement.
    pub fn replace_line_suffix(&mut self, erase_chars: usize, replacement: &str) {
        for _ in 0..erase_chars {
            if self.line.pop().is_none() {
                break;
            }
        }
        for ch in replacement.chars() {
            self.push_line_char(ch);
        }
        self.last_char = self.word.chars().last().or_else(|| self.line.chars().last());
    }

    /// Replace only the active word buffer without duplicating characters into `self.line`.
    pub fn set_word_only(&mut self, word: &str) {
        self.word.zeroize();
        self.overflowed = false;
        if word.chars().count() >= MAX_WORD_CHARS {
            self.overflowed = true;
            return;
        }
        self.word.push_str(word);
        self.last_char = self.word.chars().last().or_else(|| self.line.chars().last());
    }

    #[must_use]
    pub fn was_line_truncated(&self) -> bool {
        self.line_truncated
    }

    pub fn mark_at_line_start(&mut self) {
        self.at_line_start = true;
    }

    pub fn pop_char(&mut self) {
        self.word.pop();
        self.line.pop();
        self.last_char = self.word.chars().last().or_else(|| self.line.chars().last());
        if self.word.is_empty() {
            self.overflowed = false;
        }
    }

    #[must_use]
    pub fn current_word(&self) -> &str {
        if self.overflowed {
            ""
        } else {
            &self.word
        }
    }

    #[must_use]
    pub fn current_line(&self) -> &str {
        &self.line
    }

    /// Count consecutive trailing ASCII spaces at the end of `self.line`, ONLY if preceded by
    /// non-whitespace text on the same line or after mid-line editing (never eats column-0 indentation).
    #[must_use]
    pub fn trailing_spaces_after_text(&self) -> usize {
        count_trailing_spaces_after_text(
            &self.line,
            self.has_text_before_window || !self.at_line_start,
        )
    }

    /// Count consecutive ASCII spaces immediately preceding `self.word` in `self.line`,
    /// ONLY if preceded by non-whitespace text on the same line or after mid-line editing.
    #[must_use]
    pub fn trailing_spaces_before_current_word(&self) -> usize {
        if self.overflowed || self.word.is_empty() {
            return 0;
        }
        let Some(prefix) = self.line.strip_suffix(&self.word) else {
            return 0;
        };
        count_trailing_spaces_after_text(
            prefix,
            self.has_text_before_window || !self.at_line_start,
        )
    }

    /// Remove `count` trailing ASCII spaces from `self.line`.
    pub fn trim_line_trailing_spaces(&mut self, count: usize) {
        for _ in 0..count {
            if self.line.ends_with(' ') {
                self.line.pop();
            } else {
                break;
            }
        }
        self.last_char = self.word.chars().last().or_else(|| self.line.chars().last());
    }

    /// Remove `spaces` ASCII spaces sitting immediately before the last `tail_bytes` bytes of `self.line`.
    pub fn trim_line_spaces_before_tail(&mut self, tail_bytes: usize, spaces: usize) {
        if spaces == 0 || self.line.len() < tail_bytes + spaces {
            return;
        }
        let end = self.line.len() - tail_bytes;
        let start = end - spaces;
        if self.line.is_char_boundary(start)
            && self.line.is_char_boundary(end)
            && self.line[start..end].bytes().all(|b| b == b' ')
        {
            self.line.drain(start..end);
        }
    }

    #[must_use]
    pub fn last_char(&self) -> Option<char> {
        self.last_char
    }

    pub fn set_last_char(&mut self, ch: Option<char>) {
        self.last_char = ch;
    }

    #[must_use]
    pub fn last_completed_word(&self) -> &str {
        &self.last_completed_word
    }

    #[must_use]
    pub fn is_sentence_start(&self) -> bool {
        self.sentence_start
    }

    pub fn set_sentence_start(&mut self, value: bool) {
        self.sentence_start = value;
    }

    /// Take the current word for processing, recording it as the last completed word
    /// (in RAM only) and zeroizing the active word buffer.
    pub fn commit_word(&mut self) -> String {
        let taken = if self.overflowed {
            String::new()
        } else {
            self.word.clone()
        };
        self.word.zeroize();
        self.overflowed = false;
        self.last_completed_word.zeroize();
        if !taken.is_empty() {
            self.last_completed_word.push_str(&taken);
        }
        taken
    }

    pub fn update_last_completed_word(&mut self, word: &str) {
        self.last_completed_word.zeroize();
        self.last_completed_word.push_str(word);
    }

    pub fn clear_word_only(&mut self) {
        self.word.zeroize();
        self.overflowed = false;
    }

    pub fn clear_line(&mut self) {
        self.line.zeroize();
        self.line_truncated = false;
        self.has_text_before_window = false;
        self.at_line_start = true;
    }

    /// Mid-sentence editing reset (mouse click, arrow keys, Delete, Ctrl/Alt/Win shortcuts):
    /// zeroizes buffers WITHOUT falsely arming `sentence_start` mid-sentence.
    /// If the caret was already at the very start of an empty line/field (e.g. right after
    /// Enter or a window switch), preserves `sentence_start` and `at_line_start`.
    pub fn clear_for_edit(&mut self) {
        let was_empty_fresh_start =
            self.line.is_empty() && !self.line_truncated && self.at_line_start;
        let keep_sentence_start = was_empty_fresh_start && self.sentence_start;

        self.word.zeroize();
        self.line.zeroize();
        self.last_completed_word.zeroize();
        self.last_char = None;
        self.overflowed = false;
        self.line_truncated = false;
        self.has_text_before_window = false;
        self.sentence_start = keep_sentence_start;
        self.at_line_start = was_empty_fresh_start;
    }

    /// Full zeroization on focus change, explicit reset, or password field.
    pub fn clear_all(&mut self) {
        self.word.zeroize();
        self.line.zeroize();
        self.last_completed_word.zeroize();
        self.last_char = None;
        self.sentence_start = false;
        self.overflowed = false;
        self.line_truncated = false;
        self.has_text_before_window = false;
        self.at_line_start = true;
    }
}

fn count_trailing_spaces_after_text(s: &str, preceded_by_text: bool) -> usize {
    let trimmed = s.trim_end_matches(' ');
    let spaces = s.len() - trimmed.len();
    if spaces > 0 && (preceded_by_text || trimmed.chars().any(|c| !c.is_whitespace())) {
        spaces
    } else {
        0
    }
}
