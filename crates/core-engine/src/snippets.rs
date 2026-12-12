//! Deterministic text expander / snippet matcher supporting:
//! - Multiple triggers per snippet (`р- Р-` -> `₽`)
//! - Activation modes: `Space`, `Tab`, `Instant`
//! - Cross-layout matching (`+админ` also fires on `+flvby` when `any_layout = true`)

use crate::config::{SnippetActivation, SnippetEntry};
use crate::keymap::{convert_en_to_ru, convert_ru_to_en, script_letter_counts};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetMatch {
    pub trigger: String,
    pub trigger_char_len: usize,
    pub replacement: String,
    pub snippet_id: String,
}

#[derive(Debug, Clone)]
struct CompiledTrigger {
    trigger: String,
    last_char: char,
    trigger_chars: usize,
    replacement: String,
    snippet_id: String,
}

pub struct SnippetMatcher {
    instant_entries: Vec<CompiledTrigger>,
    space_entries: Vec<CompiledTrigger>,
    tab_entries: Vec<CompiledTrigger>,
}

impl SnippetMatcher {
    #[must_use]
    pub fn compile(snippets: &[SnippetEntry]) -> Self {
        let mut instant_entries = Vec::new();
        let mut space_entries = Vec::new();
        let mut tab_entries = Vec::new();
        let mut push_entry = |activation: SnippetActivation, item: CompiledTrigger| match activation {
            SnippetActivation::Instant => instant_entries.push(item),
            SnippetActivation::Space => space_entries.push(item),
            SnippetActivation::Tab => tab_entries.push(item),
        };
        for snip in snippets {
            if !snip.enabled {
                continue;
            }
            for raw_trigger in &snip.triggers {
                let trig = raw_trigger.trim();
                let Some(last_char) = trig.chars().last() else {
                    continue;
                };
                push_entry(
                    snip.activation,
                    CompiledTrigger {
                        trigger: trig.to_string(),
                        last_char,
                        trigger_chars: trig.chars().count(),
                        replacement: snip.replacement.clone(),
                        snippet_id: snip.id.clone(),
                    },
                );

                if snip.any_layout {
                    let (ru_c, en_c) = script_letter_counts(trig);
                    let mut variants = Vec::new();
                    if ru_c > en_c {
                        variants.push(convert_ru_to_en(trig));
                    } else if en_c > ru_c {
                        variants.push(convert_en_to_ru(trig));
                    } else {
                        variants.push(convert_en_to_ru(trig));
                        variants.push(convert_ru_to_en(trig));
                    }
                    let mut seen = Vec::new();
                    for mapped in variants {
                        if mapped != trig && !mapped.is_empty() && !seen.contains(&mapped) {
                            if let Some(m_last) = mapped.chars().last() {
                                seen.push(mapped.clone());
                                push_entry(
                                    snip.activation,
                                    CompiledTrigger {
                                        trigger_chars: mapped.chars().count(),
                                        last_char: m_last,
                                        trigger: mapped,
                                        replacement: snip.replacement.clone(),
                                        snippet_id: snip.id.clone(),
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
        // Longest triggers take precedence so `---` wins over `--`.
        instant_entries.sort_by_key(|a| std::cmp::Reverse(a.trigger_chars));
        space_entries.sort_by_key(|a| std::cmp::Reverse(a.trigger_chars));
        tab_entries.sort_by_key(|a| std::cmp::Reverse(a.trigger_chars));
        Self {
            instant_entries,
            space_entries,
            tab_entries,
        }
    }

    /// Check instant triggers matching the suffix of the current word buffer.
    #[must_use]
    pub fn match_instant(&self, buffer_word: &str) -> Option<SnippetMatch> {
        if self.instant_entries.is_empty() {
            return None;
        }
        let tail = buffer_word.chars().last()?;
        for item in &self.instant_entries {
            if item.last_char == tail && buffer_word.ends_with(&item.trigger) {
                return Some(SnippetMatch {
                    trigger: item.trigger.clone(),
                    trigger_char_len: item.trigger_chars,
                    replacement: item.replacement.clone(),
                    snippet_id: item.snippet_id.clone(),
                });
            }
        }
        None
    }

    /// Check Space- or Tab-activated snippets matching the exact completed word.
    #[must_use]
    pub fn match_on_delimiter(
        &self,
        word: &str,
        activation: SnippetActivation,
    ) -> Option<SnippetMatch> {
        let list = match activation {
            SnippetActivation::Space => &self.space_entries,
            SnippetActivation::Tab => &self.tab_entries,
            SnippetActivation::Instant => return None,
        };
        if list.is_empty() {
            return None;
        }
        let tail = word.chars().last()?;
        for item in list {
            if item.last_char == tail && word == item.trigger {
                return Some(SnippetMatch {
                    trigger: item.trigger.clone(),
                    trigger_char_len: item.trigger_chars,
                    replacement: item.replacement.clone(),
                    snippet_id: item.snippet_id.clone(),
                });
            }
        }
        None
    }
}
