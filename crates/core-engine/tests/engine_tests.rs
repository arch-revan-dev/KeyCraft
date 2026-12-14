//! Comprehensive unit test suite for `keycraft-core-engine` (65+ deterministic test cases).

use std::time::Instant;

use keycraft_core_engine::config::{
    AppRule, KeyCraftConfig, Language, PinnedLayout, SnippetActivation, SnippetEntry, WordSource,
};
use keycraft_core_engine::guards::{check_word_guards, GuardVerdict, SkipReason};
use keycraft_core_engine::keymap::{convert_en_to_ru, convert_ru_to_en, swap_special_symbol};
use keycraft_core_engine::lists_case::{cycle_case, evaluate_smart_list_enter, SmartListAction};
use keycraft_core_engine::{ActiveAppState, EngineAction, EngineInput, KeyCraftEngine};

fn default_app() -> ActiveAppState {
    ActiveAppState {
        process_name: "notepad.exe".to_string(),
        is_password_field: false,
    }
}

fn type_word_and_space(engine: &mut KeyCraftEngine, word: &str, layout: Language) -> EngineAction {
    let app = default_app();
    for ch in word.chars() {
        let act = engine.process(EngineInput::Char { ch, layout }, &app);
        if act != EngineAction::NoOp {
            return act;
        }
    }
    engine.process(EngineInput::Space { layout }, &app)
}

fn assert_replaced(action: EngineAction, expected_text: &str) {
    match action {
        EngineAction::ReplaceText { text, .. } => assert_eq!(text, expected_text),
        other => panic!("expected ReplaceText({expected_text:?}), got {other:?}"),
    }
}

// =========================================================================
// 1. AUTO LAYOUT SWITCHING (RU <-> EN), CASING, CAPSLOCK, APOSTROPHES, `Ё`
// =========================================================================

#[test]
fn t01_en_to_ru_privet() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
}

#[test]
fn t02_ru_to_en_hello() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "руддщ", Language::Ru), "hello ");
}

#[test]
fn t03_ru_to_en_contraction_lets() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "дуеэы", Language::Ru), "let's ");
}

#[test]
fn t04_ru_to_en_contraction_dont() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "вщтэе", Language::Ru), "don't ");
}

#[test]
fn t05_ru_to_en_contraction_its() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "шеэы", Language::Ru), "it's ");
}

#[test]
fn t06_preserve_capitalized_case() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "Ghbdtn", Language::En), "Привет ");
}

#[test]
fn t07_preserve_all_uppercase() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "GHBDTN", Language::En), "ПРИВЕТ ");
}

#[test]
fn t08_preserve_ru_to_en_capitalized() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "Руддщ", Language::Ru), "Hello ");
}

#[test]
fn t09_fix_accidental_capslock_ru() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "пРИВЕТ", Language::Ru), "Привет ");
}

#[test]
fn t10_fix_accidental_capslock_en() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "hELLO", Language::En), "Hello ");
}

#[test]
fn t11_fix_wrong_layout_plus_accidental_capslock() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "gHBDTN", Language::En), "Привет ");
}

#[test]
fn t12_en_punctuation_mapping_to_ru_lyublyu() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "k.,k.", Language::En), "люблю ");
}

#[test]
fn t13_en_bracket_mapping_to_ru_khorosho() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "[jhjij", Language::En), "хорошо ");
}

#[test]
fn t14_en_backtick_mapping_to_ru_yo_esche() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "to`", Language::En), "ещё ");
}

#[test]
fn t15_en_quote_mapping_to_ru_eto() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "'nj", Language::En), "это ");
}

#[test]
fn t16_preserve_trailing_punctuation_on_switch() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn,", Language::En), "привет, ");
}

#[test]
fn t17_preserve_trailing_exclamation_on_switch() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "руддщ!", Language::Ru), "hello! ");
}

#[test]
fn t18_valid_ru_word_not_falsely_switched() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
}

#[test]
fn t19_valid_en_word_not_falsely_switched() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_eq!(type_word_and_space(&mut eng, "hello", Language::En), EngineAction::NoOp);
}

#[test]
fn t20_valid_ru_with_yo_not_falsely_switched() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_eq!(type_word_and_space(&mut eng, "всё", Language::Ru), EngineAction::NoOp);
}

#[test]
fn t21_switch_emits_os_layout_change_when_enabled() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    match type_word_and_space(&mut eng, "ghbdtn", Language::En) {
        EngineAction::ReplaceText { switch_layout, .. } => assert_eq!(switch_layout, Some(Language::Ru)),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn t22_switch_respects_disabled_os_layout_flag() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.switch_system_layout = false;
    let mut eng = KeyCraftEngine::new(cfg);
    match type_word_and_space(&mut eng, "ghbdtn", Language::En) {
        EngineAction::ReplaceText { switch_layout, text, .. } => {
            assert_eq!(text, "привет ");
            assert_eq!(switch_layout, None);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn t23_ngram_fallback_switches_long_unlisted_ru_word() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    // "перекомпилировать" typed on EN layout
    let typed = convert_ru_to_en("перекомпилировать");
    assert_replaced(
        type_word_and_space(&mut eng, &typed, Language::En),
        "перекомпилировать ",
    );
}

#[test]
fn t24_capslock_disabled_leaves_word_untouched() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.fix_capslock = false;
    let mut eng = KeyCraftEngine::new(cfg);
    assert_eq!(type_word_and_space(&mut eng, "пРИВЕТ", Language::Ru), EngineAction::NoOp);
}

// =========================================================================
// 2. FALSE-POSITIVE GUARDS (URL, PATHS, EMAIL, CODE, DIGITS, MIXED)
// =========================================================================

#[test]
fn t25_guard_https_url() {
    assert_eq!(
        check_word_guards("https://keyray.ru/docs"),
        GuardVerdict::Skip(SkipReason::UrlOrDomain)
    );
}

#[test]
fn t26_guard_www_domain() {
    assert_eq!(
        check_word_guards("www.example.com"),
        GuardVerdict::Skip(SkipReason::UrlOrDomain)
    );
}

#[test]
fn t27_guard_bare_domain() {
    assert_eq!(
        check_word_guards("github.com"),
        GuardVerdict::Skip(SkipReason::UrlOrDomain)
    );
}

#[test]
fn t28_guard_windows_path() {
    assert_eq!(
        check_word_guards(r"C:\Users\kairos\file.txt"),
        GuardVerdict::Skip(SkipReason::FilePath)
    );
}

#[test]
fn t29_guard_unix_path() {
    assert_eq!(
        check_word_guards("/usr/local/bin"),
        GuardVerdict::Skip(SkipReason::FilePath)
    );
}

#[test]
fn t30_guard_email() {
    assert_eq!(
        check_word_guards("dev@keycraft.org"),
        GuardVerdict::Skip(SkipReason::EmailAddress)
    );
}

#[test]
fn t31_guard_camel_case() {
    assert_eq!(
        check_word_guards("camelCaseVar"),
        GuardVerdict::Skip(SkipReason::CodeIdentifier)
    );
}

#[test]
fn t32_guard_pascal_case() {
    assert_eq!(
        check_word_guards("HttpClient"),
        GuardVerdict::Skip(SkipReason::CodeIdentifier)
    );
}

#[test]
fn t33_guard_snake_case() {
    assert_eq!(
        check_word_guards("snake_case_id"),
        GuardVerdict::Skip(SkipReason::CodeIdentifier)
    );
}

#[test]
fn t34_guard_rust_path_colons() {
    assert_eq!(
        check_word_guards("std::vec"),
        GuardVerdict::Skip(SkipReason::CodeIdentifier)
    );
}

#[test]
fn t35_guard_digits_in_word() {
    assert_eq!(
        check_word_guards("utf8"),
        GuardVerdict::Skip(SkipReason::ContainsDigits)
    );
}

#[test]
fn t36_guard_cli_flag() {
    assert_eq!(
        check_word_guards("--release"),
        GuardVerdict::Skip(SkipReason::CliFlag)
    );
}

#[test]
fn t37_guard_mixed_scripts() {
    assert_eq!(
        check_word_guards("приветWorld"),
        GuardVerdict::Skip(SkipReason::MixedScripts)
    );
}

#[test]
fn t38_engine_never_mutates_url_or_code() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_eq!(type_word_and_space(&mut eng, "https://example.org", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "myVarName", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "foo_bar", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, r"C:\Windows", Language::En), EngineAction::NoOp);
}

// =========================================================================
// 3. SINGLE SPECIAL SYMBOL SWAP, UNDO, AUTO-LEARN, USER DICTIONARY
// =========================================================================

#[test]
fn t39_swap_single_symbol_numero_to_hash() {
    assert_eq!(swap_special_symbol('№', Language::Ru), Some('#'));
    assert_eq!(swap_special_symbol('#', Language::En), Some('№'));
}

#[test]
fn t40_swap_single_symbol_quote_and_semicolon() {
    assert_eq!(swap_special_symbol('"', Language::Ru), Some('@'));
    assert_eq!(swap_special_symbol(';', Language::Ru), Some('$'));
    assert_eq!(swap_special_symbol('@', Language::En), Some('"'));
    assert_eq!(swap_special_symbol('$', Language::En), Some(';'));
}

#[test]
fn t41_engine_swap_last_symbol_action() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();
    eng.process(EngineInput::Char { ch: '№', layout: Language::Ru }, &app);
    assert_replaced(
        eng.process(EngineInput::SwapLastSymbol { layout: Language::Ru }, &app),
        "#",
    );
}

#[test]
fn t42_undo_reverts_last_auto_switch() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    match eng.process(EngineInput::UndoLast, &app) {
        EngineAction::ReplaceText {
            backspace_count,
            text,
            switch_layout,
            ..
        } => {
            assert_eq!(backspace_count, "привет ".chars().count());
            assert_eq!(text, "ghbdtn ");
            assert_eq!(switch_layout, Some(Language::En));
        }
        other => panic!("expected undo ReplaceText, got {other:?}"),
    }
}

#[test]
fn t43_auto_learn_after_threshold_cancellations() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.auto_learn_threshold = 3;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    for i in 1..=3 {
        assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
        match eng.process(EngineInput::UndoLast, &app) {
            EngineAction::ReplaceText { auto_learned_word, .. } => {
                if i < 3 {
                    assert_eq!(auto_learned_word, None);
                } else {
                    assert_eq!(auto_learned_word.as_deref(), Some("ghbdtn"));
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    // Now `ghbdtn` is protected in the whitelist and will NOT auto-switch again!
    assert_eq!(type_word_and_space(&mut eng, "ghbdtn", Language::En), EngineAction::NoOp);
}

#[test]
fn t44_user_dictionary_protects_and_allows_target() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    eng.add_user_word("keycraft", WordSource::Manual);
    // Protected when typed as `keycraft`
    assert_eq!(type_word_and_space(&mut eng, "keycraft", Language::En), EngineAction::NoOp);
    // Recognized as valid EN target when typed on RU layout (`лунскфае`)
    let typed_ru = convert_en_to_ru("keycraft");
    assert_replaced(type_word_and_space(&mut eng, &typed_ru, Language::Ru), "keycraft ");
}

// =========================================================================
// 4. DETERMINISTIC TYPO CORRECTION (DL = 1)
// =========================================================================

#[test]
fn t45_typo_ru_transposition() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "привте", Language::Ru), "привет ");
}

#[test]
fn t46_typo_ru_extra_double_letter() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "приввет", Language::Ru), "привет ");
}

#[test]
fn t47_typo_ru_adjacent_key_miss() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    // `н` is directly adjacent to `е` on ЙЦУКЕН
    assert_replaced(type_word_and_space(&mut eng, "привнт", Language::Ru), "привет ");
}

#[test]
fn t48_typo_en_transposition_teh() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "teh", Language::En), "the ");
}

#[test]
fn t49_typo_en_omitted_letter_hllo() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "hllo", Language::En), "hello ");
}

#[test]
fn t50_typo_en_preserves_capitalization() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "Hllo", Language::En), "Hello ");
}

#[test]
fn t68_typo_ru_omitted_letter_programma() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "прогрмма", Language::Ru), "программа ");
}

#[test]
fn t69_ye_lf_nen_switch_to_nu_da_tut() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "ye", Language::En), "ну ");
    assert_replaced(type_word_and_space(&mut eng, "lf", Language::En), "да ");
    assert_replaced(type_word_and_space(&mut eng, "nen", Language::En), "тут ");
}

#[test]
fn t70_ds_vs_switch_to_vy_my() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "ds", Language::En), "вы ");
    assert_replaced(type_word_and_space(&mut eng, "vs", Language::En), "мы ");
}

#[test]
fn t71_common_en_short_words_never_falsely_switch() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    for word in ["no", "ok", "to", "in", "on", "at", "he", "it", "yes", "how", "are", "you"] {
        assert_eq!(
            type_word_and_space(&mut eng, word, Language::En),
            EngineAction::NoOp,
            "common EN word `{word}` was falsely switched"
        );
    }
}

#[test]
fn t72_typo_ru_vowel_confusions() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "сматришь", Language::Ru), "смотришь ");
    assert_replaced(type_word_and_space(&mut eng, "чта", Language::Ru), "что ");
    assert_replaced(type_word_and_space(&mut eng, "дила", Language::Ru), "дела ");
}

#[test]
fn t73_two_letter_ru_abbrevs_never_switch() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    for abbr in ["пк", "тк", "вк", "тг", "лс", "хз", "др", "тд"] {
        assert_eq!(
            type_word_and_space(&mut eng, abbr, Language::Ru),
            EngineAction::NoOp,
            "RU abbreviation `{abbr}` should not auto-switch"
        );
    }
}

#[test]
fn t74_sticky_shift_chtoby_privet_hello() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "ЧТОбы", Language::Ru), "Чтобы ");
    assert_replaced(type_word_and_space(&mut eng, "ПРивет", Language::Ru), "Привет ");
    assert_replaced(type_word_and_space(&mut eng, "HEllo", Language::En), "Hello ");
}

#[test]
fn t75_sticky_shift_ignores_acronyms_and_pascal_code() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_eq!(type_word_and_space(&mut eng, "США", Language::Ru), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "IPAddress", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "HttpClient", Language::En), EngineAction::NoOp);
}

#[test]
fn t76_screenshot_enabled_serde_default() {
    let cfg = KeyCraftConfig::default();
    assert!(cfg.screenshot.enabled);
    assert!(!cfg.layout.undo_on_backspace);
}

#[test]
fn t77_undo_on_double_backspace_restores_word() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    // Backspace #1 removes the trailing space (flush against `привет|`) -> NoOp
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    // Backspace #2 while flush against `привет` cancels replacement (OS already deleted 1 char -> erase 5 remaining)
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText {
            backspace_count,
            text,
            switch_layout,
            ..
        } => {
            assert_eq!(backspace_count, "привет".chars().count() - 1);
            assert_eq!(text, "ghbdtn");
            assert_eq!(switch_layout, Some(Language::En));
        }
        other => panic!("expected backspace undo ReplaceText, got {other:?}"),
    }
}

#[test]
fn t78_undo_on_backspace_disabled_by_default() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
}

#[test]
fn t79_undo_on_double_backspace_triggers_auto_learn() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    cfg.layout.auto_learn_threshold = 2;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // Cancel #1
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText { auto_learned_word, .. } => assert_eq!(auto_learned_word, None),
        other => panic!("unexpected {other:?}"),
    }

    // Reset and Cancel #2 -> should auto-learn `ghbdtn`
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText { auto_learned_word, .. } => {
            assert_eq!(auto_learned_word.as_deref(), Some("ghbdtn"));
        }
        other => panic!("unexpected {other:?}"),
    }
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "ghbdtn", Language::En), EngineAction::NoOp);
}

#[test]
fn t80_undo_on_double_backspace_works_for_typos_and_clears_on_typing() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // Typo fix `привте` -> `привет ` reverts on double-Backspace
    assert_replaced(type_word_and_space(&mut eng, "привте", Language::Ru), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Backspace, &app), "привте");

    // Typing a new character after Backspace #1 invalidates pending Backspace undo
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Char { ch: 'а', layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
}

#[test]
fn t81_double_backspace_undo_then_space_does_not_retrigger_layout_or_typo() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // 1. Layout switch: `ghbdtn ` -> `привет `, 2x Backspace -> `ghbdtn`, then Space MUST stay `ghbdtn `
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Backspace, &app), "ghbdtn");
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &app), EngineAction::NoOp);

    // 2. Typo fix: `привте ` -> `привет `, 2x Backspace -> `привте`, then `,` + Space MUST stay `привте, `
    assert_replaced(type_word_and_space(&mut eng, "привте", Language::Ru), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Backspace, &app), "привте");
    assert_eq!(eng.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);

    // 3. Subsequent normal word still auto-switches cleanly
    assert_replaced(type_word_and_space(&mut eng, "руддщ", Language::Ru), "hello ");
}

#[test]
fn t82_double_backspace_undo_then_space_does_not_retrigger_snippet() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // Space-activated snippet: `-> ` -> `→ `, 2x Backspace -> `->`, then Space MUST stay `-> `
    assert_replaced(type_word_and_space(&mut eng, "->", Language::En), "→ ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Backspace, &app), "->");
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &app), EngineAction::NoOp);

    // Instant snippet: `<<` -> `«`, 1x Backspace -> `<<`, then Space MUST stay `<< `
    assert_eq!(eng.process(EngineInput::Char { ch: '<', layout: Language::En }, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Char { ch: '<', layout: Language::En }, &app), "«");
    assert_replaced(eng.process(EngineInput::Backspace, &app), "<<");
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &app), EngineAction::NoOp);
}

#[test]
fn t83_double_backspace_undo_then_enter_does_not_retrigger_and_auto_learn_still_works() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    cfg.layout.auto_learn_threshold = 2;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // Undo #1 + Enter stays restored
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Backspace, &app), "ghbdtn");
    assert_eq!(eng.process(EngineInput::Enter { layout: Language::En }, &app), EngineAction::NoOp);

    // Typing `ghbdtn` again on the new line auto-switches (+ sentence start capitalization) and auto-learns on Undo #2
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "Привет ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText { text, auto_learned_word, .. } => {
            assert_eq!(text, "ghbdtn");
            assert_eq!(auto_learned_word.as_deref(), Some("ghbdtn"));
        }
        other => panic!("expected auto-learned undo, got {other:?}"),
    }
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &app), EngineAction::NoOp);
}

#[test]
fn t51_typo_can_be_disabled() {
    let mut cfg = KeyCraftConfig::default();
    cfg.typos.enabled = false;
    let mut eng = KeyCraftEngine::new(cfg);
    assert_eq!(type_word_and_space(&mut eng, "привте", Language::Ru), EngineAction::NoOp);
}

#[test]
fn t52_typo_undo_restores_original() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();
    assert_replaced(type_word_and_space(&mut eng, "привте", Language::Ru), "привет ");
    assert_replaced(eng.process(EngineInput::UndoLast, &app), "привте ");
}

// =========================================================================
// 5. SNIPPETS & CROSS-LAYOUT TEXT EXPANDER
// =========================================================================

#[test]
fn t53_snippet_ruble_multi_trigger() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "р-", Language::Ru), "₽ ");
    assert_replaced(type_word_and_space(&mut eng, "Р-", Language::Ru), "₽ ");
}

#[test]
fn t54_snippet_em_dash_and_arrow_on_space() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "---", Language::En), "— ");
    assert_replaced(type_word_and_space(&mut eng, "->", Language::En), "→ ");
    assert_replaced(type_word_and_space(&mut eng, "+-", Language::En), "± ");
}

#[test]
fn t55_snippet_instant_guillemets_and_copyright() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();
    assert_eq!(eng.process(EngineInput::Char { ch: '<', layout: Language::En }, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Char { ch: '<', layout: Language::En }, &app), "«");

    assert_eq!(eng.process(EngineInput::Char { ch: '>', layout: Language::En }, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Char { ch: '>', layout: Language::En }, &app), "»");

    eng.process(EngineInput::Char { ch: '(', layout: Language::En }, &app);
    eng.process(EngineInput::Char { ch: 'c', layout: Language::En }, &app);
    assert_replaced(eng.process(EngineInput::Char { ch: ')', layout: Language::En }, &app), "©");
}

#[test]
fn t84_default_snippets_work_across_all_layouts() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // `р-` typed on EN layout (`h-`) -> `₽ `
    assert_replaced(type_word_and_space(&mut eng, "h-", Language::En), "₽ ");
    // `->` typed on RU layout (`-Ю`) -> `→ `
    assert_replaced(type_word_and_space(&mut eng, "-Ю", Language::Ru), "→ ");
    // `(c)` typed with Russian `с` (`(с)`) -> `©`
    eng.process(EngineInput::Char { ch: '(', layout: Language::Ru }, &app);
    eng.process(EngineInput::Char { ch: 'с', layout: Language::Ru }, &app);
    assert_replaced(eng.process(EngineInput::Char { ch: ')', layout: Language::Ru }, &app), "©");
}

#[test]
fn t56_snippet_cross_layout_any_layout() {
    let mut cfg = KeyCraftConfig::default();
    cfg.snippets.push(SnippetEntry {
        id: "admin".to_string(),
        triggers: vec!["+админ".to_string()],
        replacement: "admin@company.local".to_string(),
        activation: SnippetActivation::Space,
        any_layout: true,
        enabled: true,
    });
    let mut eng = KeyCraftEngine::new(cfg);
    // Typed `+flvby` on EN layout instead of `+админ`
    assert_replaced(
        type_word_and_space(&mut eng, "+flvby", Language::En),
        "admin@company.local ",
    );
}

#[test]
fn t57_snippet_tab_activation() {
    let mut cfg = KeyCraftConfig::default();
    cfg.snippets.push(SnippetEntry {
        id: "sig".to_string(),
        triggers: vec!["sig".to_string()],
        replacement: "С уважением, Команда".to_string(),
        activation: SnippetActivation::Tab,
        any_layout: false,
        enabled: true,
    });
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();
    for ch in "sig".chars() {
        eng.process(EngineInput::Char { ch, layout: Language::En }, &app);
    }
    assert_replaced(
        eng.process(EngineInput::Tab { layout: Language::En }, &app),
        "С уважением, Команда",
    );
}

// =========================================================================
// 6. CASE CYCLING, AUTO-CAPITALIZATION & SMART LISTS
// =========================================================================

#[test]
fn t58_cycle_case_four_states() {
    let s1 = cycle_case("привет мир");
    assert_eq!(s1, "Привет мир");
    let s2 = cycle_case(&s1);
    assert_eq!(s2, "ПРИВЕТ МИР");
    let s3 = cycle_case(&s2);
    assert_eq!(s3, "Привет Мир");
    let s4 = cycle_case(&s3);
    assert_eq!(s4, "привет мир");
}

#[test]
fn t59_auto_capitalize_after_sentence_punctuation() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_eq!(type_word_and_space(&mut eng, "привет.", Language::Ru), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "мир", Language::Ru), "Мир ");
}

#[test]
fn t60_smart_list_numbered_and_exit() {
    assert_eq!(
        evaluate_smart_list_enter("1. Первый пункт"),
        Some(SmartListAction::InsertNextMarker("2. ".to_string()))
    );
    assert_eq!(
        evaluate_smart_list_enter("  12) Подпункт"),
        Some(SmartListAction::InsertNextMarker("  13) ".to_string()))
    );
    assert_eq!(
        evaluate_smart_list_enter("2. "),
        Some(SmartListAction::ExitEmptyItem { erase_chars: 3 })
    );
}

#[test]
fn t61_smart_list_bulleted_and_exit() {
    assert_eq!(
        evaluate_smart_list_enter("- Задача"),
        Some(SmartListAction::InsertNextMarker("- ".to_string()))
    );
    assert_eq!(
        evaluate_smart_list_enter("• Пункт"),
        Some(SmartListAction::InsertNextMarker("• ".to_string()))
    );
    assert_eq!(
        evaluate_smart_list_enter("* Элемент"),
        Some(SmartListAction::InsertNextMarker("* ".to_string()))
    );
    assert_eq!(
        evaluate_smart_list_enter("- "),
        Some(SmartListAction::ExitEmptyItem { erase_chars: 2 })
    );
}

// =========================================================================
// 7. ZERO-KEYLOGGER SECURITY, APP RULES, MANUAL HOTKEY, LATENCY BUDGET
// =========================================================================

#[test]
fn t62_password_field_bypasses_and_zeroizes() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let pwd_app = ActiveAppState {
        process_name: "chrome.exe".to_string(),
        is_password_field: true,
    };
    for ch in "ghbdtn".chars() {
        assert_eq!(
            eng.process(EngineInput::Char { ch, layout: Language::En }, &pwd_app),
            EngineAction::NoOp
        );
    }
    assert_eq!(
        eng.process(EngineInput::Space { layout: Language::En }, &pwd_app),
        EngineAction::NoOp
    );
}

#[test]
fn t63_per_app_exclusion_blocks_terminal() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let term = ActiveAppState {
        process_name: "WindowsTerminal.exe".to_string(),
        is_password_field: false,
    };
    for ch in "ghbdtn".chars() {
        eng.process(EngineInput::Char { ch, layout: Language::En }, &term);
    }
    assert_eq!(
        eng.process(EngineInput::Space { layout: Language::En }, &term),
        EngineAction::NoOp
    );
}

#[test]
fn t64_per_app_granular_ide_allows_snippets_blocks_autoswitch() {
    let mut cfg = KeyCraftConfig::default();
    cfg.app_rules.push(AppRule::ide_preset("CustomIde.exe", "Custom IDE"));
    let mut eng = KeyCraftEngine::new(cfg);
    let ide = ActiveAppState {
        process_name: "CustomIde.exe".to_string(),
        is_password_field: false,
    };

    // Layout auto-switch disabled in IDE
    for ch in "ghbdtn".chars() {
        eng.process(EngineInput::Char { ch, layout: Language::En }, &ide);
    }
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &ide), EngineAction::NoOp);

    // Snippets still allowed in IDE preset
    for ch in "->".chars() {
        eng.process(EngineInput::Char { ch, layout: Language::En }, &ide);
    }
    assert_replaced(eng.process(EngineInput::Space { layout: Language::En }, &ide), "→ ");
}

#[test]
fn t65_manual_convert_selection_and_last_word() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let (converted, lang) = eng.convert_selected_text("Ghbdtn vbh!");
    assert_eq!(converted, "Привет мир!");
    assert_eq!(lang, Language::Ru);

    let app = default_app();
    for ch in "ghbdtn".chars() {
        eng.process(EngineInput::Char { ch, layout: Language::En }, &app);
    }
    assert_replaced(eng.process(EngineInput::ManualConvertLastWord, &app), "привет");
}

#[test]
fn t66_config_json_roundtrip_and_pinned_layout() {
    let cfg = KeyCraftConfig::default();
    let json = serde_json::to_string_pretty(&cfg).expect("serialize config");
    let decoded: KeyCraftConfig = serde_json::from_str(&json).expect("deserialize config");
    assert_eq!(cfg, decoded);
    assert_eq!(
        decoded.find_app_rule("WindowsTerminal.exe").map(|r| r.pinned_layout),
        Some(PinnedLayout::En)
    );
}

#[test]
fn t67_latency_under_2ms_per_word() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let words = ["ghbdtn", "руддщ", "привте", "helo", "https://example.com", "привет", "дуеэы"];
    let start = Instant::now();
    let iterations = 100;
    for _ in 0..iterations {
        for &w in &words {
            let _ = type_word_and_space(&mut eng, w, Language::En);
        }
    }
    let total_words = (iterations * words.len()) as u128;
    let avg_us = start.elapsed().as_micros() / total_words;
    let budget_us = if cfg!(debug_assertions) { 15_000 } else { 2_000 };
    assert!(
        avg_us < budget_us,
        "average word evaluation took {avg_us} µs, exceeding {budget_us} µs budget"
    );
}

#[test]
fn t85_auto_learn_strips_punctuation_supports_capslock_and_threshold_1() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    cfg.layout.auto_learn_enabled = true;
    cfg.layout.auto_learn_threshold = 1;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // 1. Threshold=1 + trailing punctuation: cancelling `ghbdtn,` learns clean `ghbdtn` immediately
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn,", Language::En), "привет, ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText { text, auto_learned_word, .. } => {
            assert_eq!(text, "ghbdtn,");
            assert_eq!(auto_learned_word.as_deref(), Some("ghbdtn"));
        }
        other => panic!("expected immediate auto-learn of stripped word, got {other:?}"),
    }
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &app), EngineAction::NoOp);
    // Next time `ghbdtn` is typed without comma, it is ALREADY protected!
    assert_eq!(type_word_and_space(&mut eng, "ghbdtn", Language::En), EngineAction::NoOp);

    // 2. CapsLockFix / Sticky Shift also auto-learns on double-Backspace
    assert_replaced(type_word_and_space(&mut eng, "ЧТОбы", Language::Ru), "Чтобы ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText { text, auto_learned_word, .. } => {
            assert_eq!(text, "ЧТОбы");
            assert_eq!(auto_learned_word.as_deref(), Some("чтобы"));
        }
        other => panic!("expected CapsLockFix auto-learn, got {other:?}"),
    }
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "ЧТОбы", Language::Ru), EngineAction::NoOp);
}

#[test]
fn t86_retroactive_prefix_converts_short_words_en_and_ru() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // Exact user-reported scenarios: `F ты`, `F r этому`, `Z d этом`
    assert_eq!(type_word_and_space(&mut eng, "F", Language::En), EngineAction::NoOp);
    match type_word_and_space(&mut eng, "ns", Language::En) {
        EngineAction::ReplaceText { backspace_count, text, switch_layout, .. } => {
            assert_eq!(backspace_count, 5);
            assert_eq!(text, "А ты ");
            assert_eq!(switch_layout, Some(Language::Ru));
        }
        other => panic!("expected retroactive `А ты `, got {other:?}"),
    }

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "F", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "r", Language::En), EngineAction::NoOp);
    match type_word_and_space(&mut eng, "'njve", Language::En) {
        EngineAction::ReplaceText { backspace_count, text, switch_layout, .. } => {
            assert_eq!(backspace_count, 10);
            assert_eq!(text, "А к этому ");
            assert_eq!(switch_layout, Some(Language::Ru));
        }
        other => panic!("expected retroactive `А к этому `, got {other:?}"),
    }

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Z", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "d", Language::En), EngineAction::NoOp);
    match type_word_and_space(&mut eng, "'njv", Language::En) {
        EngineAction::ReplaceText { backspace_count, text, switch_layout, .. } => {
            assert_eq!(backspace_count, 9);
            assert_eq!(text, "Я в этом ");
            assert_eq!(switch_layout, Some(Language::Ru));
        }
        other => panic!("expected retroactive `Я в этом `, got {other:?}"),
    }

    // Comma after 1-letter word + all remaining RU 1-letter words (`и`, `у`, `о`, `к`, `с`)
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "F,", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "ns", Language::En), "А, ты ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Z", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "b", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "ns", Language::En), "Я и ты ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "F", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "e", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "yfc", Language::En), "А у нас ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "J", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "xtv", Language::En), "О чем ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Z", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "c", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "nj,jq", Language::En), "Я с тобой ");

    // 2-letter ambiguous prefix (`Dj` -> `Во`) and `Z yt pyf.` (`Я не знаю`)
    eng.reset_buffer();
    let dj_act = type_word_and_space(&mut eng, "Dj", Language::En);
    if dj_act == EngineAction::NoOp {
        assert_replaced(type_word_and_space(&mut eng, "ldjht", Language::En), "Во дворе ");
    } else {
        assert_replaced(dj_act, "Во ");
    }
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Z", Language::En), EngineAction::NoOp);
    let yt_act = type_word_and_space(&mut eng, "yt", Language::En);
    if yt_act == EngineAction::NoOp {
        assert_replaced(type_word_and_space(&mut eng, "pyf.", Language::En), "Я не знаю ");
    } else {
        assert_replaced(yt_act, "Я не ");
    }

    // RU -> EN single-letter prefixes (`Ш` -> `I`, `Ф` -> `A`) and ambiguous `Рук` -> `Her`
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Ш", Language::Ru), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "ерштл", Language::Ru), "I think ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Ф", Language::Ru), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "ишп", Language::Ru), "A big ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Рук", Language::Ru), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "рщгыу", Language::Ru), "Her house ");

    // Backspace inside the current word keeps pending_prefix intact (`F r 'njg<BS>ve `)
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "F", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "r", Language::En), EngineAction::NoOp);
    for ch in "'njg".chars() {
        assert_eq!(eng.process(EngineInput::Char { ch, layout: Language::En }, &app), EngineAction::NoOp);
    }
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    for ch in "ve".chars() {
        assert_eq!(eng.process(EngineInput::Char { ch, layout: Language::En }, &app), EngineAction::NoOp);
    }
    assert_replaced(eng.process(EngineInput::Space { layout: Language::En }, &app), "А к этому ");
}

#[test]
fn t87_retroactive_prefix_zero_false_positives_and_clean_undo() {
    let mut cfg = KeyCraftConfig::default();
    cfg.layout.undo_on_backspace = true;
    cfg.layout.auto_learn_threshold = 1;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // Valid source-language tokens before a switched word must NOT be retroactively corrupted
    for (prefix, trigger, expected) in [
        ("a", "ghbdtn", "привет "),
        ("I", "ghbdtn", "привет "),
        ("in", "ghbdtn", "привет "),
        ("React", "ghbdtn", "привет "),
    ] {
        eng.reset_buffer();
        assert_eq!(type_word_and_space(&mut eng, prefix, Language::En), EngineAction::NoOp);
        match type_word_and_space(&mut eng, trigger, Language::En) {
            EngineAction::ReplaceText { backspace_count, text, .. } => {
                assert_eq!(backspace_count, trigger.chars().count() + 1, "prefix `{prefix}` was falsely consumed");
                assert_eq!(text, expected);
            }
            other => panic!("expected single-word switch for `{prefix} {trigger}`, got {other:?}"),
        }
    }

    for prefix in ["я", "в", "и", "а", "привет"] {
        eng.reset_buffer();
        assert_eq!(type_word_and_space(&mut eng, prefix, Language::Ru), EngineAction::NoOp);
        match type_word_and_space(&mut eng, "руддщ", Language::Ru) {
            EngineAction::ReplaceText { backspace_count, text, .. } => {
                assert_eq!(backspace_count, 6, "RU prefix `{prefix}` was falsely consumed");
                assert_eq!(text, "hello ");
            }
            other => panic!("expected single-word switch for `{prefix} руддщ`, got {other:?}"),
        }
    }

    // Undo (double-Backspace) of retroactive switch restores full phrase and auto-learns triggering word
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "F", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "r", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "'njve", Language::En), "А к этому ");
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    match eng.process(EngineInput::Backspace, &app) {
        EngineAction::ReplaceText { backspace_count, text, auto_learned_word, .. } => {
            assert_eq!(backspace_count, "А к этому".chars().count() - 1);
            assert_eq!(text, "F r 'njve");
            assert_eq!(auto_learned_word.as_deref(), Some("njve"));
        }
        other => panic!("expected retroactive undo, got {other:?}"),
    }
    // Pressing Space immediately after restore must NOT re-trigger switch
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &app), EngineAction::NoOp);
}

#[test]
fn t88_ru_punct_letters_with_trailing_exclamation_and_quotes() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    assert_replaced(type_word_and_space(&mut eng, "pyf.!", Language::En), "знаю! ");
    // Immediately after `!`, auto-capitalization turns `люблю!` into `Люблю!`
    assert_replaced(type_word_and_space(&mut eng, "k.,k.!", Language::En), "Люблю! ");
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "k.,k.!", Language::En), "люблю! ");
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "«ghbdtn»", Language::En), "«привет» ");
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "\"nj", Language::En), "Это ");
}

#[test]
fn t89_always_capitalize_first_word_option() {
    let app = default_app();

    // Default config keeps `always_capitalize_first == false`
    let default_cfg = KeyCraftConfig::default();
    assert!(!default_cfg.lists_case.always_capitalize_first);
    let mut eng_default = KeyCraftEngine::new(default_cfg);
    assert_eq!(type_word_and_space(&mut eng_default, "привет", Language::Ru), EngineAction::NoOp);

    // Enabled: capitalizes first word on launch, after ResetContext/reset_buffer, and after clearing line
    let mut cfg = KeyCraftConfig::default();
    cfg.lists_case.always_capitalize_first = true;
    let mut eng = KeyCraftEngine::new(cfg);

    assert_replaced(type_word_and_space(&mut eng, "привет", Language::Ru), "Привет ");
    // Second word stays lowercase
    assert_eq!(type_word_and_space(&mut eng, "мир", Language::Ru), EngineAction::NoOp);

    // Clicking / switching focus re-arms first-letter capitalization
    assert_eq!(eng.process(EngineInput::ResetContext, &app), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "Привет ");

    // Combines cleanly with retroactive prefix (`z d 'njv` -> `Z` then `Я в этом`)
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "z", Language::En), "Z ");
    assert_eq!(type_word_and_space(&mut eng, "d", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "'njv", Language::En), "Я в этом ");

    // Still protects URLs and code identifiers from forced capitalization
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "https://example.com", Language::En), EngineAction::NoOp);
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "myVariable", Language::En), EngineAction::NoOp);
}

#[test]
fn t90_remove_space_before_punctuation_ru_and_en() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // RU instant trim before `,`, `.`, `!`, `?`, `)`
    for ch in [',', '.', '!', '?', ')'] {
        eng.reset_buffer();
        assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
        match eng.process(EngineInput::Char { ch, layout: Language::Ru }, &app) {
            EngineAction::ReplaceText { backspace_count, text, .. } => {
                assert_eq!(backspace_count, 2, "expected 2 backspaces for `{ch}`");
                assert_eq!(text, ch.to_string());
            }
            other => panic!("expected instant space trim before `{ch}`, got {other:?}"),
        }
    }

    // Multiple spaces before `,` -> all removed in one shot (with double_space_period off)
    let mut cfg_multi = KeyCraftConfig::default();
    cfg_multi.lists_case.double_space_period = false;
    let mut eng_multi = KeyCraftEngine::new(cfg_multi);
    assert_eq!(type_word_and_space(&mut eng_multi, "привет", Language::Ru), EngineAction::NoOp);
    assert_eq!(eng_multi.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng_multi.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    match eng_multi.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app) {
        EngineAction::ReplaceText { backspace_count, text, .. } => {
            assert_eq!(backspace_count, 4);
            assert_eq!(text, ",");
        }
        other => panic!("expected 3 spaces removed before comma, got {other:?}"),
    }

    // Sentence capitalization still triggers after trimmed `.` + Space
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Char { ch: '.', layout: Language::Ru }, &app), ".");
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "мир", Language::Ru), "Мир ");

    // RU & EN delimiter trim for `:`, `;`, and EN `,`, `.`, `...`
    for (word, punct, layout) in [
        ("пример", ":", Language::Ru),
        ("один", ";", Language::Ru),
        ("hello", ",", Language::En),
        ("hello", ".", Language::En),
        ("hello", "...", Language::En),
        ("hello", ":", Language::En),
        ("hello", ";", Language::En),
    ] {
        eng.reset_buffer();
        assert_eq!(type_word_and_space(&mut eng, word, layout), EngineAction::NoOp);
        match type_word_and_space(&mut eng, punct, layout) {
            EngineAction::ReplaceText { backspace_count, text, .. } => {
                assert_eq!(backspace_count, 1 + punct.chars().count() + 1);
                assert_eq!(text, format!("{punct} "));
            }
            other => panic!("expected delimiter trim for `{word} {punct}`, got {other:?}"),
        }
    }

    // Works seamlessly with retroactive prefix (`F , ns ` -> `А, ты `)
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "F", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, ",", Language::En), ", ");
    match type_word_and_space(&mut eng, "ns", Language::En) {
        EngineAction::ReplaceText { backspace_count, text, .. } => {
            assert_eq!(backspace_count, 6); // `F, ns `
            assert_eq!(text, "А, ты ");
        }
        other => panic!("expected retroactive `А, ты `, got {other:?}"),
    }

    // Escape Undo restores the removed space
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app), ",");
    assert_replaced(eng.process(EngineInput::UndoLast, &app), " ,");
}

#[test]
fn t91_remove_space_before_punctuation_guards_and_toggle() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // Emoticons `:)` and `;)` must NOT have their leading space removed
    for emoticon in [":)", ";)"] {
        eng.reset_buffer();
        assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
        assert_eq!(type_word_and_space(&mut eng, emoticon, Language::Ru), EngineAction::NoOp);
    }

    // EN->RU words starting with `,` (`был`) or `;` (`жизни`) must NOT collide and must still switch!
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "Z", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, ",sk", Language::En), "Я был ");

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "d", Language::En), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, ";bpyb", Language::En), "в жизни ");

    // Paths (`..`, `.env`), opening brackets `(`, and leading indentation stay untouched
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "open", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, ".env", Language::En), EngineAction::NoOp);

    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "cd", Language::En), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "..", Language::En), EngineAction::NoOp);

    eng.reset_buffer();
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Char { ch: '.', layout: Language::Ru }, &app), EngineAction::NoOp);

    // IDE rule (`Code.exe`, `disable_lists = true`) automatically disables punctuation space trimming
    let ide_app = ActiveAppState {
        process_name: "Code.exe".to_string(),
        is_password_field: false,
    };
    eng.reset_buffer();
    for ch in "hello".chars() {
        assert_eq!(eng.process(EngineInput::Char { ch, layout: Language::En }, &ide_app), EngineAction::NoOp);
    }
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &ide_app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Char { ch: '!', layout: Language::En }, &ide_app), EngineAction::NoOp);

    // Explicit config toggle off disables it everywhere
    let mut cfg = KeyCraftConfig::default();
    cfg.lists_case.remove_space_before_punctuation = false;
    let mut eng_off = KeyCraftEngine::new(cfg);
    assert_eq!(type_word_and_space(&mut eng_off, "привет", Language::Ru), EngineAction::NoOp);
    assert_eq!(eng_off.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app), EngineAction::NoOp);
}

#[test]
fn t92_no_false_capitalization_mid_sentence_on_edit_or_long_lines() {
    let mut cfg = KeyCraftConfig::default();
    cfg.lists_case.always_capitalize_first = true;
    let mut eng = KeyCraftEngine::new(cfg);
    let app = default_app();

    // First word on launch capitalizes
    assert_replaced(type_word_and_space(&mut eng, "знаешь,", Language::Ru), "Знаешь, ");

    // Mid-sentence EditReset (mouse click / arrows / Delete / Win+Space) must NOT capitalize next word
    assert_eq!(eng.process(EngineInput::EditReset, &app), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "сейчас", Language::Ru), EngineAction::NoOp);

    // Mid-sentence EditReset + Backspace must NOT arm capitalization either
    assert_eq!(eng.process(EngineInput::EditReset, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_eq!(type_word_and_space(&mut eng, "уже", Language::Ru), EngineAction::NoOp);

    // Long paragraph exceeding MAX_LINE_CHARS (128) + Backspace must NOT falsely capitalize mid-sentence
    let long_words = [
        "поздно", "заниматься", "этим", "полноценно", "чтобы", "было", "навсегда", "безошибочно",
        "секунды", "читающий", "любого", "человека", "открытую", "книжку", "задача", "внушить",
        "перестал", "лениться", "всяким", "бредом", "вместо", "дела", "важно",
    ];
    for w in long_words {
        assert_eq!(type_word_and_space(&mut eng, w, Language::Ru), EngineAction::NoOp);
    }
    for _ in 0..4 {
        assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    }
    assert_eq!(type_word_and_space(&mut eng, "помочь", Language::Ru), EngineAction::NoOp);

    // Genuine Enter -> clicking input field (EditReset on fresh empty line) STILL capitalizes first word
    assert_eq!(eng.process(EngineInput::Enter { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::EditReset, &app), EngineAction::NoOp);
    assert_replaced(type_word_and_space(&mut eng, "давай", Language::Ru), "Давай ");

    // Backspacing the entire first word on a fresh line back to column 0 re-arms capitalization
    assert_eq!(eng.process(EngineInput::ResetContext, &app), EngineAction::NoOp);
    for ch in "прив".chars() {
        assert_eq!(eng.process(EngineInput::Char { ch, layout: Language::Ru }, &app), EngineAction::NoOp);
    }
    for _ in 0..4 {
        assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    }
    assert_replaced(type_word_and_space(&mut eng, "пока", Language::Ru), "Пока ");
}

#[test]
fn t93_punctuation_trim_persists_after_edits_replacements_and_long_lines() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // 1. Still works after typing > 140 characters on the same line (sliding line window)
    let words = [
        "давай", "полноценно", "сделаем", "чтобы", "работало", "навсегда", "безошибочно",
        "быстро", "незаметно", "оптимизировано", "стабильно", "аккуратно", "проверено", "точно",
        "надежно", "плавно", "чисто", "красиво", "удобно", "отлично",
    ];
    for w in words {
        assert_eq!(type_word_and_space(&mut eng, w, Language::Ru), EngineAction::NoOp);
    }
    assert_replaced(eng.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app), ",");

    // 2. Works right after layout switch & typo fix (line buffer stays synchronized with replacements)
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_replaced(eng.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app), ",");

    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "привте", Language::Ru), "привет ");
    assert_replaced(eng.process(EngineInput::Char { ch: '!', layout: Language::Ru }, &app), "!");

    // 3. Works after mid-sentence EditReset (click/arrows) when user types Space then punctuation
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::EditReset, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Char { ch: ',', layout: Language::Ru }, &app), ",");

    // 4. Fresh line leading indentation (after Enter) is still protected
    assert_eq!(eng.process(EngineInput::Enter { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Char { ch: '.', layout: Language::Ru }, &app), EngineAction::NoOp);
}

#[test]
fn t94_minimal_replace_slice_skips_unchanged_prefix() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());

    // Typo fix `привте ` -> `привет ` shares 4 leading chars `прив`, so OS injection only replaces `те ` -> `ет `
    match type_word_and_space(&mut eng, "привте", Language::Ru) {
        EngineAction::ReplaceText {
            backspace_count,
            text,
            prefix_skip_chars,
            ..
        } => {
            assert_eq!(text, "привет ");
            assert_eq!(prefix_skip_chars, 4);
            assert_eq!(
                EngineAction::minimal_replace_slice(backspace_count, &text, prefix_skip_chars),
                (3, "ет ")
            );
        }
        other => panic!("expected typo fix ReplaceText, got {other:?}"),
    }

    // Wrapped quote `«ghbdtn» ` -> `«привет» ` skips the unchanged leading `«`
    eng.reset_buffer();
    match type_word_and_space(&mut eng, "«ghbdtn»", Language::En) {
        EngineAction::ReplaceText {
            backspace_count,
            text,
            prefix_skip_chars,
            ..
        } => {
            assert_eq!(text, "«привет» ");
            assert_eq!(prefix_skip_chars, 1);
            assert_eq!(
                EngineAction::minimal_replace_slice(backspace_count, &text, prefix_skip_chars),
                (8, "привет» ")
            );
        }
        other => panic!("expected layout switch ReplaceText, got {other:?}"),
    }
}

#[test]
fn t95_double_space_period_core_and_auto_cap() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // RU word + Space + Space -> `. ` (erasing both spaces) and next word auto-capitalizes
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
    match eng.process(EngineInput::Space { layout: Language::Ru }, &app) {
        EngineAction::ReplaceText { backspace_count, text, .. } => {
            assert_eq!(backspace_count, 2);
            assert_eq!(text, ". ");
        }
        other => panic!("expected double-space period, got {other:?}"),
    }
    // 3rd consecutive Space must NOT insert a second period
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    // Next sentence starts capitalized automatically
    assert_replaced(type_word_and_space(&mut eng, "как", Language::Ru), "Как ");

    // EN word + Space + Space -> `. `
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "hello", Language::En), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Space { layout: Language::En }, &app), ". ");
    assert_replaced(type_word_and_space(&mut eng, "world", Language::En), "World ");

    // Works seamlessly right after auto layout switch (`ghbdtn  ` -> `привет. `) and typo fix (`привте  ` -> `привет. `)
    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "ghbdtn", Language::En), "привет ");
    assert_replaced(eng.process(EngineInput::Space { layout: Language::Ru }, &app), ". ");

    eng.reset_buffer();
    assert_replaced(type_word_and_space(&mut eng, "привте", Language::Ru), "привет ");
    assert_replaced(eng.process(EngineInput::Space { layout: Language::Ru }, &app), ". ");

    // Closing quotes, parens, percent, and currency snippets are also eligible
    for (sample, layout) in [
        ("(привет)", Language::Ru),
        ("«мир»", Language::Ru),
        ("100%", Language::En),
        ("р-", Language::Ru),
    ] {
        eng.reset_buffer();
        let _ = type_word_and_space(&mut eng, sample, layout);
        assert_replaced(eng.process(EngineInput::Space { layout }, &app), ". ");
    }
}

#[test]
fn t96_double_space_period_guards_undo_and_toggle() {
    let mut eng = KeyCraftEngine::new(KeyCraftConfig::default());
    let app = default_app();

    // Must NOT fire at start of line / indentation
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);

    // Must NOT fire after punctuation, emoticons, or list markers
    for (sample, layout) in [
        ("привет.", Language::Ru),
        ("привет,", Language::Ru),
        ("привет!", Language::Ru),
        ("привет?", Language::Ru),
        ("привет:", Language::Ru),
        (":)", Language::En),
        ("))", Language::Ru),
        ("1)", Language::Ru),
        ("---", Language::En),
    ] {
        eng.reset_buffer();
        let _ = type_word_and_space(&mut eng, sample, layout);
        assert_eq!(
            eng.process(EngineInput::Space { layout }, &app),
            EngineAction::NoOp,
            "double-space period must not trigger after `{sample}`"
        );
    }

    // Backspace breaks double-space arming (`привет ` + `а` + BS + Space -> NoOp)
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Char { ch: 'а', layout: Language::Ru }, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Backspace, &app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);

    // UndoLast restores `"  "` and clears sentence_start so next word is NOT falsely capitalized
    eng.reset_buffer();
    assert_eq!(type_word_and_space(&mut eng, "привет", Language::Ru), EngineAction::NoOp);
    assert_replaced(eng.process(EngineInput::Space { layout: Language::Ru }, &app), ". ");
    match eng.process(EngineInput::UndoLast, &app) {
        EngineAction::ReplaceText { backspace_count, text, .. } => {
            assert_eq!(backspace_count, 2);
            assert_eq!(text, "  ");
        }
        other => panic!("expected UndoLast to restore two spaces, got {other:?}"),
    }
    assert_eq!(type_word_and_space(&mut eng, "мир", Language::Ru), EngineAction::NoOp);

    // Disabled in IDEs (`Code.exe` has `disable_lists = true`)
    let ide_app = ActiveAppState {
        process_name: "Code.exe".to_string(),
        is_password_field: false,
    };
    eng.reset_buffer();
    for ch in "hello".chars() {
        assert_eq!(eng.process(EngineInput::Char { ch, layout: Language::En }, &ide_app), EngineAction::NoOp);
    }
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &ide_app), EngineAction::NoOp);
    assert_eq!(eng.process(EngineInput::Space { layout: Language::En }, &ide_app), EngineAction::NoOp);

    // Explicit config toggle off disables it everywhere
    let mut cfg = KeyCraftConfig::default();
    cfg.lists_case.double_space_period = false;
    let mut eng_off = KeyCraftEngine::new(cfg);
    assert_eq!(type_word_and_space(&mut eng_off, "привет", Language::Ru), EngineAction::NoOp);
    assert_eq!(eng_off.process(EngineInput::Space { layout: Language::Ru }, &app), EngineAction::NoOp);
}
