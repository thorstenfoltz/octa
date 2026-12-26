//! Unit tests for [`i18n`](i18n). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use std::sync::Mutex;

// The active language is global process state; serialise the tests that
// mutate it so the parallel test harness can't interleave them.
static LANG_LOCK: Mutex<()> = Mutex::new(());

/// Every language, read.
fn catalog() -> HashMap<&'static str, &'static Catalog> {
    LANGUAGES
        .iter()
        .map(|(code, _)| (*code, catalog_of(code).expect("a listed language")))
        .collect()
}

/// What `t` reads has to be the file itself. Unpacks every language, so a file
/// left out of `build.rs`'s output or a mangled one fails here.
#[test]
fn every_language_unpacks_to_its_file_byte_for_byte() {
    assert_eq!(LOCALE_SOURCES.len(), LANGUAGES.len());
    for (code, packed) in LOCALE_SOURCES {
        let on_disk = std::fs::read(format!("locales/{code}.toml")).unwrap();
        let unpacked = zstd::decode_all(*packed).unwrap();
        // Not `assert_eq!`: a failure would print the whole file.
        assert!(unpacked == on_disk, "{code}");
    }
}

#[test]
fn a_code_saved_before_the_rename_still_means_that_language() {
    for (old, new) in [
        ("no", "nb"),
        ("pt", "pt-pt"),
        ("sr", "sr-cyrl"),
        ("zh", "zh-hans"),
    ] {
        assert!(!is_supported(old), "{old}");
        assert!(is_supported(new), "{new}");
        assert_eq!(current_code(old), new);
    }
    assert_eq!(current_code("de"), "de");
}

#[test]
fn decimal_comma_languages_are_supported_codes() {
    // A typo in the list would silently pre-select the wrong decimal mark.
    for code in ["ca", "de", "fr", "pt-pt", "pt-br", "ru", "vi"] {
        assert!(uses_decimal_comma(code), "{code}");
    }
    for code in ["en", "ja", "ko", "zh-hans", "zh-hant", "xx"] {
        assert!(!uses_decimal_comma(code), "{code}");
    }
    let listed = LANGUAGES
        .iter()
        .filter(|(c, _)| uses_decimal_comma(c))
        .count();
    assert_eq!(listed, 30, "every comma language is a shipped locale");
}

#[test]
fn english_keys_resolve() {
    let _g = LANG_LOCK.lock().unwrap();
    set_language("en");
    assert_eq!(t("menu.file"), "File");
    assert_eq!(t("menu.help"), "Help");
}

#[test]
fn missing_key_returns_itself() {
    let _g = LANG_LOCK.lock().unwrap();
    set_language("en");
    assert_eq!(t("does.not.exist"), "does.not.exist");
}

#[test]
fn switching_language_changes_output() {
    let _g = LANG_LOCK.lock().unwrap();
    // Read first: other tests call `t` meanwhile, so the language stays switched
    // for as short a time as it can.
    catalog_of("de");
    catalog_of("fr");
    set_language("de");
    assert_eq!(t("menu.file"), "Datei");
    set_language("fr");
    assert_eq!(t("menu.file"), "Fichier");
    set_language("en");
    assert_eq!(t("menu.file"), "File");
}

#[test]
fn unknown_language_falls_back_to_english() {
    let _g = LANG_LOCK.lock().unwrap();
    set_language("xx");
    assert_eq!(current_language(), "en");
    assert_eq!(t("menu.file"), "File");
}

#[test]
fn every_language_covers_every_english_key() {
    // Guards against a translation file drifting out of sync with the
    // English master: every en key must exist in every other language.
    let cat = catalog();
    let en = cat.get("en").expect("en locale");
    for (code, _) in LANGUAGES {
        if *code == "en" {
            continue;
        }
        let map = cat
            .get(*code)
            .unwrap_or_else(|| panic!("missing locale {code}"));
        let missing: Vec<&String> = en.keys().filter(|k| !map.contains_key(*k)).collect();
        assert!(
            missing.is_empty(),
            "locale {code} is missing keys: {missing:?}"
        );
        // The other way round too: a key English lost shows its raw name.
        let extra: Vec<&String> = map.keys().filter(|k| !en.contains_key(*k)).collect();
        assert!(
            extra.is_empty(),
            "locale {code} has keys English lacks: {extra:?}"
        );
    }
}

#[test]
fn ssl_texts_carry_no_colon_semicolon_or_dash() {
    // The user's call, 2026-10-21. The three field labels keep the colon every
    // label in the connection form has.
    let labels = ["db.ssl_mode", "db.ssl_ca_file", "db.connect_via"];
    for (code, map) in catalog() {
        for (key, text) in map {
            let ssl = key.starts_with("db.ssl_") || key.starts_with("db.connect_via");
            if ssl && !labels.contains(&key.as_str()) {
                assert!(
                    !text.contains([':', ';', '\u{2014}', '\u{2013}', '\u{ff1a}', '\u{ff1b}']),
                    "{code} {key}: {text}"
                );
            }
        }
    }
}

/// The `{word}` placeholders in a text. A regex example such as `\d{3}`
/// counts too: it has to survive translation just the same.
fn placeholders(text: &str) -> std::collections::BTreeSet<&str> {
    let mut out = std::collections::BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close)
                if close > 0
                    && after[..close]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                out.insert(&rest[open..open + close + 2]);
                rest = &after[close + 1..];
            }
            _ => rest = after,
        }
    }
    out
}

/// A translation that drops a `{...}` placeholder shows a message with a
/// hole in it (a prompt that never names the file), and one that adds a
/// stray one shows the braces. Every key in every language; this used to be
/// a hand-kept list of 50 keys.
#[test]
fn every_translation_keeps_its_placeholders() {
    let cat = catalog();
    let en = cat.get("en").expect("en locale");
    let mut wrong = Vec::new();
    for (code, map) in &cat {
        for (key, english) in en.iter() {
            // A missing key is `every_language_covers_every_english_key`'s.
            let Some(text) = map.get(key) else {
                continue;
            };
            let (want, got) = (placeholders(english), placeholders(text));
            if want != got {
                wrong.push(format!(
                    "[{code}] {key}: {want:?} became {got:?} in {text:?}"
                ));
            }
        }
    }
    wrong.sort();
    assert!(
        wrong.is_empty(),
        "{} translations changed their placeholders:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Locales written in a non-Latin script, with a character range that any
/// real translation in that language must contain.
const NON_LATIN_SCRIPTS: &[(&str, [char; 2])] = &[
    ("ru", ['\u{0400}', '\u{04FF}']), // Cyrillic
    ("uk", ['\u{0400}', '\u{04FF}']),
    ("bg", ['\u{0400}', '\u{04FF}']),
    ("sr-cyrl", ['\u{0400}', '\u{04FF}']), // Serbian is Cyrillic, not Latin
    ("el", ['\u{0370}', '\u{03FF}']),      // Greek
    ("ja", ['\u{3040}', '\u{9FFF}']),      // kana + kanji
    ("ko", ['\u{AC00}', '\u{D7AF}']),      // hangul syllables
    ("zh-hans", ['\u{4E00}', '\u{9FFF}']), // han
    ("zh-hant", ['\u{4E00}', '\u{9FFF}']),
];

/// A locale written in a non-Latin script must not carry transliterated
/// values such as `"Otkryt papku tablicy..."` for Открыть папку таблицы.
///
/// The rule: a value that contains a Latin *word* (three or more letters in a
/// row) and shares no character with its own script is only acceptable when it
/// is identical to the English string, which is how product and format names
/// (`JSON`, `Parquet`, `SHA-256`, `Azure AD`) legitimately stay Latin
/// everywhere.
///
/// This exists because the failure it catches is invisible to
/// `every_language_covers_every_english_key`, which only checks that a key is
/// present. `sr-cyrl.toml` once held 168 transliterated strings, and seven other
/// locales held 426 more, all of them shipped green.
#[test]
fn non_latin_locales_are_written_in_their_own_script() {
    let cat = catalog();
    let en = cat.get("en").expect("en locale");

    // Three or more consecutive ASCII letters: a word, not an initial such as
    // the `X` of an axis label.
    fn has_latin_word(s: &str) -> bool {
        let mut run = 0;
        for ch in s.chars() {
            if ch.is_ascii_alphabetic() {
                run += 1;
                if run >= 3 {
                    return true;
                }
            } else {
                run = 0;
            }
        }
        false
    }

    let mut offenders: Vec<String> = Vec::new();
    for (code, [lo, hi]) in NON_LATIN_SCRIPTS {
        let map = cat
            .get(*code)
            .unwrap_or_else(|| panic!("missing locale {code}"));
        for (key, value) in *map {
            if !has_latin_word(value) {
                continue;
            }
            if value.chars().any(|c| c >= *lo && c <= *hi) {
                continue;
            }
            // Product and format names legitimately stay Latin in every
            // locale (`JSON`, `Parquet`, `SHA-256`, `AWS IAM (RDS)`). Compare
            // letters only, so a locale writing `AWS IAM（RDS）` with fullwidth
            // brackets is still recognised as the same untranslated name.
            let letters = |s: &str| -> String {
                s.chars()
                    .filter(|c| c.is_ascii_alphabetic())
                    .map(|c| c.to_ascii_lowercase())
                    .collect()
            };
            if en.get(key).is_some_and(|e| letters(e) == letters(value)) {
                continue;
            }
            offenders.push(format!("  {code}: {key} = {value:?}"));
        }
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "{} value(s) are transliterated instead of written in their own script:\n{}",
        offenders.len(),
        offenders.join("\n")
    );
}

/// Multi-word English phrases that are the same in every language because
/// they name a product or a vendor's mechanism, not because nobody translated
/// them.
const UNTRANSLATABLE_PHRASES: &[&str] = &[
    "db.auth_aws_iam",           // AWS IAM (RDS)
    "db.auth_gcp_iam",           // GCP IAM (Cloud SQL)
    "db.auth_gcp_adc",           // Application Default Credentials
    "dialog.swb_target_is_file", // File (DuckDB / SQLite)
    "validation_kind.gtin",      // EAN / ISBN / UPC, the standards' own names
];

/// A locale must not carry whole English sentences.
///
/// The sibling of `non_latin_locales_are_written_in_their_own_script`, and the
/// other half of the same blind spot: `every_language_covers_every_english_key`
/// checks that a key exists, never that it was translated, so an entire
/// section can be fanned out in English and ship green. The `[union_tree]`
/// section did exactly that, in all 31 locales.
///
/// Single words are ignored, because format and engine names (`Parquet`,
/// `Snowflake`, `JSON Lines`) are identical everywhere by design. Three or
/// more words repeated verbatim is a sentence nobody translated.
#[test]
fn locales_do_not_carry_untranslated_english_sentences() {
    let cat = catalog();
    let en = cat.get("en").expect("en locale");

    fn word_count(s: &str) -> usize {
        s.split(|c: char| !c.is_ascii_alphabetic() && c != '\'')
            .filter(|w| w.len() > 1)
            .count()
    }

    let mut offenders: Vec<String> = Vec::new();
    for (code, _) in LANGUAGES {
        if *code == "en" {
            continue;
        }
        let map = cat
            .get(*code)
            .unwrap_or_else(|| panic!("missing locale {code}"));
        for (key, value) in *map {
            if UNTRANSLATABLE_PHRASES.contains(&key.as_str()) {
                continue;
            }
            if en.get(key).is_some_and(|e| e == value) && word_count(value) >= 3 {
                offenders.push(format!("  {code}: {key} = {value:?}"));
            }
        }
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "{} value(s) are still the English text:\n{}",
        offenders.len(),
        offenders.join("\n")
    );
}

/// Menu entries whose click opens a new tab or window (a dialog, a file picker,
/// a result tab). These must end in an ellipsis, in every language: the "..."
/// is the promise that something is about to open.
const OPENS_SOMETHING: &[&str] = &[
    "pii_map.menu",                // the Where window
    "enum2.scope_places",          // the Where window
    "db_overview.menu",            // the Where window
    "db_overview.tree_entry",      // the Where window's plan, then two tabs
    "compare.open_table",          // the comparison in a result tab
    "live.auto_refresh",           // the Auto-refresh dialog
    "edit_menu.fill_series",       // the Fill series dialog
    "help_menu.find_command",      // the Find a command box
    "analyse_menu.cohorts",        // the Cohorts dialog
    "analyse_menu.funnel",         // the Funnel dialog
    "analyse_menu.rfm",            // the Customer segments (RFM) dialog
    "file_menu.save_password",     // file picker, then the passphrase dialog
    "file_menu.save_cloud",        // dialog
    "cloud.save_here",             // dialog
    "cloud.versions",              // dialog
    "cloud.load_into_db",          // the Load into a database dialog
    "binview.menu",                // binary viewer window
    "context_menu.cell_file_tab",  // the cell's file in a new tab
    "header.delete_columns",       // Columns menu: column picker dialog
    "loadall.menu",                // count + confirm dialog
    "hashcols.menu",               // dialog
    "calc.menu",                   // dialog
    "bands.menu",                  // the Number bands dialog
    "pseudo.menu",                 // the Pseudonymise dialog
    "pseudo.restore_menu",         // the Put real values back dialog
    "unitconv.menu",               // the Convert units dialog
    "sepa.menu",                   // the SEPA transfer file dialog
    "refdata.menu",                // the Reference data dialog
    "classify.menu",               // dialog
    "partition.menu",              // dialog
    "file_menu.new_file",          // new tab
    "file_menu.new_table",         // dialog
    "file_menu.open_as",           // file picker
    "file_menu.open_table_folder", // folder picker
    "file_menu.batch_convert",     // dialog
    "retype.menu_entry",           // dialog
    "tabmem.menu",                 // dialog
    "file_menu.schema_drift",
    "file_menu.merge_versions",     // dialog
    "file_menu.versions",           // dialog
    "testdata.menu",                // dialog
    "edit_menu.apply_recipe",       // file picker
    "file_menu.harmonise",          // dialog
    "file_menu.report",             // dialog
    "file_menu.open_directory",     // folder picker
    "file_menu.export_schema",      // dialog
    "file_menu.save_to_db",         // dialog
    "file_menu.save_sql",           // file picker
    "file_menu.export_workbook",    // dialog
    "file_menu.open_url",           // dialog
    "file_menu.open_api",           // dialog
    "common.open",                  // file picker
    "common.save_as",               // file picker
    "edit_menu.rename_columns",     // dialog
    "edit_menu.fix_duplicate_cols", // dialog
    "edit_menu.conditional_format", // dialog
    "edit_menu.validation",         // dialog
    "edit_menu.scope_cell",         // parse dialog
    "edit_menu.scope_row",
    "edit_menu.scope_column",
    "edit_menu.scope_table",
    "view_menu.compare_with",       // file picker
    "view_menu.compare_git",        // dialog
    "analyse_menu.chart",           // new tab
    "command.libraries",            // Settings opens on Libraries
    "library.new_button",           // Settings opens on Libraries
    "library.add_as",               // Settings opens on Libraries
    "analyse_menu.describe",        // new tab
    "analyse_menu.quality",         // new tab
    "analyse_menu.file_internals",  // new tab
    "analyse_menu.db_compare",      // dialog
    "analyse_menu.folder_compare",  // dialog
    "folder_compare.add",           // folder context menu: opens the dialog
    "folder_compare.compare_files", // row menu: opens a Compare tab
    "analyse_menu.join_keys",
    "analyse_menu.join_diag", // dialog
    "drift.scan_schemas",     // dialog, from the folder context menu
    "fuzzy_join.menu",        // dialog
    "datadrift.menu",         // dialog
    "relmap.menu",            // dialog
    "analyse_menu.pivot",
    "analyse_menu.timeseries",      // dialog
    "analyse_menu.correlation",     // dialog
    "analyse_menu.lookups",         // dialog
    "context_menu.cell_history",    // dialog
    "columns_menu.filter",          // dialog
    "distcmp.menu",                 // dialog
    "refint.menu",                  // dialog
    "analyse_menu.multi_sort",      // dialog
    "analyse_menu.random_sample",   // dialog
    "analyse_menu.value_frequency", // dialog
    "help_menu.documentation",      // window
    "help_menu.settings",           // window
    "help_menu.about",              // window
    "help_menu.check_updates",      // window
    "help_menu.store_updates",      // the Store app's window
    "ai_report.menu",               // window
    "my_address.menu",              // window
    "analyse_menu.row_compare",
    "file_menu.export_pdf",
    "context_menu.export_pdf",
    "tabgroup.new_group", // dialog
    "tabgroup.rename",    // dialog
];

/// Menu entries that just do the thing, in place: no tab, no window, nothing to
/// fill in. An ellipsis on these is a broken promise.
const JUST_EXECUTES: &[&str] = &[
    // The cell menu's File entries hand the path to another program or the
    // clipboard; nothing of Octa's opens.
    "context_menu.cell_file_open",
    "context_menu.cell_file_reveal",
    "context_menu.cell_file_copy",
    "context_menu.rows_behind", // filters a tab that is already open
    // The graph's box menu changes the picture in place.
    "graph.only_branch",
    "graph.hide_branch",
    "tiles.tile",
    "tiles.side_by_side",
    "tiles.stacked",
    "tiles.grid",
    "tiles.layout",
    "tiles.untile",
    "tabgroup.tile",
    "live.follow",                     // toggles following the file
    "toolbar.delete_column",           // column right-click: deletes at once
    "toolbar.delete_selected_columns", // same, for a column selection
    "file_menu.close_directory",
    "file_menu.cloud_connections", // toggles the sidebar
    "file_menu.databases",         // toggles the sidebar
    "file_menu.exit",
    "file_menu.clear_recent",
    "common.save",
    "edit_menu.fit_all_columns",
    "edit_menu.hide_columns",
    "edit_menu.hide_rows",
    "edit_menu.show_hidden_rows",
    "header.hide_row",
    "edit_menu.recipe_panel", // toggles the panel
    "retype.menu",            // opens a submenu, not a window
    "detect_dates.menu",      // runs in the background, asks only if it must
    "copy_as.menu",           // opens a submenu
    "copy_as.markdown",
    "copy_as.in_list",
    "copy_as.json",
    "copy_as.insert",
    "view_menu.show_invisibles",
    "edit_menu.insert_row",
    "edit_menu.clear_all_marks",
    "edit_menu.discard_all_edits",
    "view_menu.graph",     // switches view mode in place
    "view_menu.record",    // switches view mode in place
    "view_menu.timeline",  // switches view mode in place
    "view_menu.reopen_as", // re-reads the file in place
    "refresh.menu",        // re-reads the source in place; its question is a confirmation
    "view_menu.readonly",
    "view_menu.split",            // toggles the second row band in place
    "view_menu.split_side",       // same, side by side
    "view_menu.column_navigator", // toggles a docked panel, like SQL / Assistant
    "edit_menu.edit_audit",       // toggles a docked panel, like SQL / Assistant
    "view_menu.add_pane",         // one more band, in place
    "view_menu.remove_pane",
    "view_menu.zoom_reset",
    "search_menu.find",
    "search_menu.find_replace",
    "search_menu.multi_search", // toggles a docked panel, like SQL / Assistant
    "analyse_menu.cleanup",     // toggles a docked panel
    "analyse_menu.sql",         // toggles a docked panel
    "analyse_menu.assistant",   // toggles a docked panel
    "chat.explain",             // opens the docked chat panel and sends
    "analyse_menu.transpose",   // runs at once; the result tab asks nothing
    "diagnostics.menu_export",  // writes the report and reveals it
    "tabgroup.add_to_group",    // opens a submenu
    "tabgroup.remove",
    "tabgroup.ungroup",
    "tabgroup.close", // asks only through the unsaved-changes confirmation
    "tabcolour.menu", // opens a submenu
    "tabcolour.none",
];

/// Whether a label carries an ellipsis at all. Deliberately not "ends with":
/// languages whose word order differs put it mid-string (Chinese renders
/// "Compare with..." as "与...比较"), and the ellipsis still means the same thing
/// there.
fn has_ellipsis(s: &str) -> bool {
    s.contains("...") || s.contains('\u{2026}')
}

#[test]
fn menu_ellipsis_means_something_opens() {
    for (lang, _) in LANGUAGES {
        for key in OPENS_SOMETHING {
            let text = t_in(lang, key);
            assert!(
                has_ellipsis(&text),
                "[{lang}] {key} opens a tab or window, so it must carry '...': {text:?}"
            );
        }
        for key in JUST_EXECUTES {
            let text = t_in(lang, key);
            assert!(
                !has_ellipsis(&text),
                "[{lang}] {key} just executes, so it must NOT carry '...': {text:?}"
            );
        }
    }
}

/// egui's bundled font has no glyph for typographic punctuation, so an em
/// dash, en dash, arrow or ellipsis character in a UI string paints as a
/// tofu box on the one screen the reader is looking at. Octa's prose rule
/// bans em dashes outright and asks for `...` rather than a single-character
/// ellipsis, so this holds every catalogue to what the English one already
/// does. 174 of these had crept into nine locales before the test existed.
///
/// Script punctuation is deliberately NOT on this list: the Korean
/// interpunct in `가운뎃점` lists and the Greek ano teleia are letters'
/// company, not decoration, and replacing them would damage the sentence.
#[test]
fn locales_carry_no_typographic_punctuation() {
    const TOFU: [(char, &str); 4] = [
        ('\u{2014}', "em dash, write '-'"),
        ('\u{2013}', "en dash, write '-'"),
        ('\u{2192}', "arrow, write '->'"),
        ('\u{2026}', "ellipsis, write '...'"),
    ];
    let cat = catalog();
    let mut offenders: Vec<String> = Vec::new();
    for (lang, _) in LANGUAGES {
        let map = cat
            .get(*lang)
            .unwrap_or_else(|| panic!("missing locale {lang}"));
        for (key, value) in *map {
            for (ch, advice) in TOFU {
                if value.contains(ch) {
                    offenders.push(format!("[{lang}] {key}: {advice} - {value:?}"));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "{} UI string(s) carry punctuation egui renders as tofu:\n{}",
        offenders.len(),
        offenders.join("\n")
    );
}

#[test]
fn every_calendar_label_list_has_seven_days_and_twelve_months() {
    for (lang, _) in LANGUAGES {
        assert_eq!(t_in(lang, "chart.weekdays").split(',').count(), 7, "{lang}");
        assert_eq!(t_in(lang, "chart.months").split(',').count(), 12, "{lang}");
    }
}

/// Every non-test `.rs` file under `src/`, with its text. Test files are
/// left out: they ask for missing keys on purpose.
fn rust_sources() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![std::path::PathBuf::from("src")];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            stack.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let name = p.to_string_lossy().to_string();
        if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
            out.push((name, std::fs::read_to_string(&p).unwrap()));
        }
    }
    out
}

/// Where `t("` and `t_english("` calls start in `src`, skipping names that
/// only end in `t` (`get("..`, `split("..`).
fn t_calls(src: &str) -> impl Iterator<Item = usize> + '_ {
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    ["t(\"", "t_english(\""].into_iter().flat_map(move |call| {
        src.match_indices(call)
            .filter(move |(at, _)| *at == 0 || !ident(src.as_bytes()[at - 1]))
            .map(move |(at, _)| at + call.len())
    })
}

/// A key missing from `en.toml` shows on screen as the key itself
/// (`msg.saved_to`), since `t` falls back to it. Every `t("..")` /
/// `t_english("..")` written with a literal key must therefore name one that
/// exists.
#[test]
fn every_literal_key_passed_to_t_exists_in_english() {
    let en = catalog_of("en").expect("en locale");
    let mut missing = Vec::new();
    for (name, src) in rust_sources() {
        for key_at in t_calls(&src) {
            let rest = &src[key_at..];
            let key = &rest[..rest.find('"').unwrap_or(0)];
            // A key with a placeholder or a space is a doc example, not a key.
            if key.contains(['{', ' ']) || !key.contains('.') {
                continue;
            }
            if !en.contains_key(key) {
                let line = src[..key_at].matches('\n').count() + 1;
                missing.push(format!("{name}:{line}: {key}"));
            }
        }
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "{} keys are used but missing from locales/en.toml (they show as the key \
         itself on screen):\n{}",
        missing.len(),
        missing.join("\n")
    );
}

/// The text after the call whose arguments start `s`, past its closing
/// parenthesis.
fn past_call(s: &str) -> &str {
    let mut depth = 1;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &s[i + 1..];
                }
            }
            _ => {}
        }
    }
    ""
}

/// `t("key").replace("{n}", ..)` fills `{n}` only if the English text has
/// it. After a placeholder is renamed in the catalogues the code would fill
/// nothing, and the new name in braces would show on screen.
#[test]
fn every_placeholder_the_code_fills_is_in_the_english_text() {
    let en = catalog_of("en").expect("en locale");
    let mut wrong = Vec::new();
    for (name, src) in rust_sources() {
        for key_at in t_calls(&src) {
            let rest = &src[key_at..];
            let Some(end) = rest.find("\")") else {
                continue;
            };
            let Some(english) = en.get(&rest[..end]) else {
                continue; // not a literal key, or the test above reports it
            };
            let mut chain = &rest[end + 2..];
            while let Some(args) = chain.trim_start().strip_prefix(".replace(") {
                if let Some(filled) = args
                    .strip_prefix('"')
                    .and_then(|a| a.split_once('"'))
                    .map(|(lit, _)| lit)
                    .filter(|lit| lit.starts_with('{') && lit.ends_with('}'))
                    && !english.contains(filled)
                {
                    let line = src[..key_at].matches('\n').count() + 1;
                    wrong.push(format!("{name}:{line}: {} has no {filled}", &rest[..end]));
                }
                chain = past_call(args);
            }
        }
    }
    wrong.sort();
    assert!(
        wrong.is_empty(),
        "{} placeholders are filled but not in the English text:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
