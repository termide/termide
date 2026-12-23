use super::{loader, Translation};
use std::collections::HashMap;

/// Runtime translation implementation that loads from TOML files.
///
/// For non-English languages, also loads the English dictionary as a fallback
/// so that missing keys degrade to English rather than rendering as empty.
pub struct RuntimeTranslation {
    plural_category: fn(usize) -> PluralCategory,
    strings: HashMap<String, String>,
    formats: HashMap<String, String>,
    plurals: HashMap<String, loader::PluralRules>,
    fallback_strings: HashMap<String, String>,
    fallback_formats: HashMap<String, String>,
}

/// The form of a counted word, as CLDR names them; only the ones the
/// dictionaries spell out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluralCategory {
    One,
    Few,
    Other,
}

/// How `lang` picks the form of a counted word.
fn plural_category_for(lang: &str) -> fn(usize) -> PluralCategory {
    match lang {
        "ru" => east_slavic_plural,
        _ => one_other_plural,
    }
}

/// 1 → one, anything else → other: English and most languages here.
fn one_other_plural(count: usize) -> PluralCategory {
    if count == 1 {
        PluralCategory::One
    } else {
        PluralCategory::Other
    }
}

/// Russian: 1, 21, 31… → one; 2–4, 22–24… → few; 5–20, 25–30… → other.
fn east_slavic_plural(count: usize) -> PluralCategory {
    match (count % 10, count % 100) {
        (1, n) if n != 11 => PluralCategory::One,
        (2..=4, n) if !(12..=14).contains(&n) => PluralCategory::Few,
        _ => PluralCategory::Other,
    }
}

impl RuntimeTranslation {
    pub fn new(lang: &str) -> anyhow::Result<Self> {
        let data = loader::load_language(lang)?;
        let (fallback_strings, fallback_formats) = if lang == "en" {
            (HashMap::new(), HashMap::new())
        } else {
            let en = loader::load_language("en")?;
            (en.strings, en.formats)
        };
        Ok(Self {
            plural_category: plural_category_for(lang),
            strings: data.strings,
            formats: data.formats,
            plurals: data.plurals,
            fallback_strings,
            fallback_formats,
        })
    }

    fn get_string(&self, key: &str) -> &str {
        if let Some(s) = self.strings.get(key) {
            return s.as_str();
        }
        if let Some(s) = self.fallback_strings.get(key) {
            log::warn!("Missing translation key: {} (using English fallback)", key);
            return s.as_str();
        }
        log::warn!("Missing translation key: {}", key);
        ""
    }

    fn format(&self, key: &str, args: &[(&str, &str)]) -> String {
        let template = self
            .formats
            .get(key)
            .map(|s| s.as_str())
            .or_else(|| {
                let v = self.fallback_formats.get(key).map(|s| s.as_str());
                if v.is_some() {
                    log::warn!("Missing format key: {} (using English fallback)", key);
                }
                v
            })
            .unwrap_or_else(|| {
                log::warn!("Missing format key: {}", key);
                ""
            });
        let mut result = template.to_string();
        for (placeholder, value) in args {
            let pattern = format!("{{{}}}", placeholder);
            result = result.replace(&pattern, value);
        }
        result
    }

    /// Both paste confirmations take the same slots and pluralize the same
    /// way; only the key differs, so they share one formatter.
    fn format_paste(&self, key: &str, count: usize, names: &str, dest: &str) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            key,
            &[
                ("count", &count.to_string()),
                ("dest", dest),
                ("names", names),
                ("plural", plural),
            ],
        )
    }
}

include!(concat!(env!("OUT_DIR"), "/translation_runtime.rs"));

impl Translation for RuntimeTranslation {
    fn pluralize(&self, count: usize, key: &str) -> &str {
        if let Some(rules) = self.plurals.get(key) {
            match (self.plural_category)(count) {
                PluralCategory::One => &rules.one,
                PluralCategory::Few => rules.few.as_deref().unwrap_or(&rules.other),
                PluralCategory::Other => &rules.other,
            }
        } else if count == 1 {
            ""
        } else {
            "s"
        }
    }

    generated_runtime_methods!();

    fn fm_paste_confirm(&self, count: usize, names: &str, dest: &str) -> String {
        self.format_paste("fm_paste_confirm", count, names, dest)
    }

    fn fm_paste_move_confirm(&self, count: usize, names: &str, dest: &str) -> String {
        self.format_paste("fm_paste_move_confirm", count, names, dest)
    }

    fn editor_deletion_marker(&self, count: usize) -> String {
        let plural = self.pluralize(count, "line");
        self.format(
            "editor_deletion_marker",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    // LSP help descriptions
    fn lsp_rename_result(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "lsp_rename_result_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn git_commit_title(&self, count: usize, repo: &str, branch: &str) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "git_commit_title",
            &[
                ("count", &count.to_string()),
                ("repo", repo),
                ("branch", branch),
                ("plural", plural),
            ],
        )
    }

    // Navigation help descriptions (static keys)
    // Git Diff help descriptions (static keys)
    // Git Log help descriptions (static keys)
    // Additional help descriptions (missing entries audit)

    fn status_item_count(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "status_item_count",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn file_info_items(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "file_info_items",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn diagnostics_filter_fmt(&self, filter: &str, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "diagnostics_filter_fmt",
            &[
                ("filter", filter),
                ("count", &count.to_string()),
                ("element", element),
            ],
        )
    }

    fn agent_more_lines(&self, count: usize) -> String {
        let plural = self.pluralize(count, "line");
        self.format(
            "agent_more_lines",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn agent_more_lines_above(&self, count: usize) -> String {
        let plural = self.pluralize(count, "line");
        self.format(
            "agent_more_lines_above",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn status_diagram_copied(&self, lines: usize) -> String {
        let plural = self.pluralize(lines, "line");
        self.format(
            "status_diagram_copied",
            &[("lines", &lines.to_string()), ("plural", plural)],
        )
    }

    fn terminal_command_output_copied(&self, lines: usize) -> String {
        let plural = self.pluralize(lines, "line");
        self.format(
            "terminal_command_output_copied",
            &[("lines", &lines.to_string()), ("plural", plural)],
        )
    }

    fn editor_folded_lines(&self, lines: usize) -> String {
        let plural = self.pluralize(lines, "line");
        self.format(
            "editor_folded_lines",
            &[("lines", &lines.to_string()), ("plural", plural)],
        )
    }

    fn editor_copied_fmt(&self, preview: &str, count: usize) -> String {
        let plural = self.pluralize(count, "char");
        self.format(
            "editor_copied_fmt",
            &[
                ("preview", preview),
                ("count", &count.to_string()),
                ("plural", plural),
            ],
        )
    }

    fn modal_copy_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_copy_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn modal_move_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_move_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn modal_delete_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_delete_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn modal_trash_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_trash_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn agent_paste_lines_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "line");
        self.format(
            "agent_paste_lines_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn agent_paste_chars_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "char");
        self.format(
            "agent_paste_chars_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn git_status_added(&self) -> String {
        self.get_string("git_status_added").to_string()
    }

    fn git_status_deleted(&self) -> String {
        self.get_string("git_status_deleted").to_string()
    }

    fn git_status_modified(&self) -> String {
        self.get_string("git_status_modified").to_string()
    }

    fn git_status_renamed(&self) -> String {
        self.get_string("git_status_renamed").to_string()
    }

    fn git_status_untracked(&self) -> String {
        self.get_string("git_status_untracked").to_string()
    }

    fn git_push_in_progress(&self) -> String {
        self.get_string("git_push_in_progress").to_string()
    }

    fn git_pull_in_progress(&self) -> String {
        self.get_string("git_pull_in_progress").to_string()
    }

    fn git_fetch_in_progress(&self) -> String {
        self.get_string("git_fetch_in_progress").to_string()
    }

    fn git_push_success(&self) -> String {
        self.get_string("git_push_success").to_string()
    }

    fn git_push_failed(&self) -> String {
        self.get_string("git_push_failed").to_string()
    }

    fn git_pull_success(&self) -> String {
        self.get_string("git_pull_success").to_string()
    }

    fn git_pull_failed(&self) -> String {
        self.get_string("git_pull_failed").to_string()
    }

    fn git_completed(&self) -> String {
        self.get_string("git_completed").to_string()
    }

    fn time_minutes_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "minute");
        self.format(
            "time_minutes_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_hours_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "hour");
        self.format(
            "time_hours_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_days_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "day");
        self.format(
            "time_days_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_weeks_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "week");
        self.format(
            "time_weeks_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_months_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "month");
        self.format(
            "time_months_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_years_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "year");
        self.format(
            "time_years_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn git_action_files_fmt(&self, action: &str, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "git_action_files_fmt",
            &[
                ("action", action),
                ("count", &count.to_string()),
                ("plural", plural),
            ],
        )
    }

    fn git_diff_files_count_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "git_diff_files_count_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn op_files_uploaded_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "op_files_uploaded_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn op_deleted_items_fmt(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "op_deleted_items_fmt",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn op_deleted_items_errors_fmt(&self, count: usize, errors: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "op_deleted_items_errors_fmt",
            &[
                ("count", &count.to_string()),
                ("errors", &errors.to_string()),
                ("element", element),
            ],
        )
    }

    fn lsp_code_action_applied_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "lsp_code_action_applied_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn editor_replaced_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "occurrence");
        self.format(
            "editor_replaced_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn editor_cut_fmt(&self, preview: &str, count: usize) -> String {
        let plural = self.pluralize(count, "char");
        self.format(
            "editor_cut_fmt",
            &[
                ("preview", preview),
                ("count", &count.to_string()),
                ("plural", plural),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys this file reads through `get_string` and `format`, taken
    /// from its own source (the part above the tests) and from the methods
    /// build.rs generates.
    fn keys_read_by_source() -> (Vec<String>, Vec<String>) {
        let own = include_str!("runtime.rs");
        let source = own[..own.find("#[cfg(test)]").unwrap()].to_string()
            + include_str!(concat!(env!("OUT_DIR"), "/translation_runtime.rs"));
        let literals_after = |call: &str| -> Vec<String> {
            source
                .match_indices(call)
                .filter_map(|(at, _)| {
                    let rest = source[at + call.len()..].trim_start().strip_prefix('"')?;
                    Some(rest[..rest.find('"')?].to_string())
                })
                .collect()
        };
        (
            literals_after("self.get_string("),
            literals_after("self.format("),
        )
    }

    /// A key read with `get_string` but kept in `[formats]` (or the other
    /// way round) comes out empty in every language.
    #[test]
    fn every_key_read_is_in_the_section_it_is_read_from() {
        let en = loader::load_language("en").unwrap();
        let (strings, formats) = keys_read_by_source();
        assert!(strings.len() > 300 && formats.len() > 100);
        let misplaced: Vec<_> = strings
            .iter()
            .filter(|key| !en.strings.contains_key(*key))
            .chain(formats.iter().filter(|key| !en.formats.contains_key(*key)))
            .collect();
        assert!(misplaced.is_empty(), "not in their section: {misplaced:?}");
    }

    /// The `{name}`s of a template.
    fn placeholders(template: &str) -> std::collections::BTreeSet<&str> {
        template
            .split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name))
            .collect()
    }

    /// A translation may leave out a placeholder (`{plural}` in a language
    /// without inflection) but not name one the code never fills.
    #[test]
    fn translations_use_only_the_placeholders_english_has() {
        let en = loader::load_language("en").unwrap();
        for (lang, _) in crate::SUPPORTED_LANGUAGES {
            let data = loader::load_language(lang).unwrap();
            for (key, template) in data.formats.iter().chain(&data.strings) {
                let Some(english) = en.formats.get(key).or_else(|| en.strings.get(key)) else {
                    panic!("{lang}: {key} is not in en.toml");
                };
                let extra: Vec<_> = placeholders(template)
                    .difference(&placeholders(english))
                    .copied()
                    .collect();
                assert!(extra.is_empty(), "{lang}: {key} has {extra:?}");
            }
        }
    }

    /// A Latin letter inside a word of a non-Latin script is a slip — a
    /// transliteration mark typed into Bengali (`অপেকṣা`), a key pressed
    /// in the wrong layout — that shows as a broken word. Latin Extended
    /// letters have no place in these languages at all; a run of plain
    /// Latin letters with native letters on both sides is flagged unless it
    /// is a word Japanese and Chinese write in Latin between their own.
    /// Placeholders sit between braces, never inside a word.
    #[test]
    fn no_latin_letter_hides_inside_a_native_word() {
        fn native(lang: &str, c: char) -> bool {
            let ranges: &[(u32, u32)] = match lang {
                "bn" => &[(0x0980, 0x09FF)],
                "hi" => &[(0x0900, 0x097F)],
                "th" => &[(0x0E00, 0x0E7F)],
                "ja" => &[(0x3040, 0x30FF), (0x4E00, 0x9FFF)],
                "ko" => &[(0x1100, 0x11FF), (0x3130, 0x318F), (0xAC00, 0xD7AF)],
                "zh" => &[(0x4E00, 0x9FFF)],
                _ => &[],
            };
            ranges
                .iter()
                .any(|&(from, to)| (from..=to).contains(&u32::from(c)))
        }
        fn latin_extended(c: char) -> bool {
            c.is_alphabetic() && matches!(u32::from(c), 0x00C0..=0x024F | 0x1E00..=0x1EFF)
        }
        fn latin(c: char) -> bool {
            c.is_ascii_alphabetic() || latin_extended(c)
        }
        const ALLOWED: &[&str] = &["N", "URL", "Git", "diff"];

        let mut found = Vec::new();
        for lang in ["bn", "hi", "th", "ja", "ko", "zh"] {
            let data = loader::load_language(lang).unwrap();
            for (key, text) in data.strings.iter().chain(&data.formats) {
                let chars: Vec<char> = text.chars().collect();
                let mut i = 0;
                while i < chars.len() {
                    if !latin(chars[i]) {
                        i += 1;
                        continue;
                    }
                    let start = i;
                    while i < chars.len() && latin(chars[i]) {
                        i += 1;
                    }
                    let run: String = chars[start..i].iter().collect();
                    let inside = start > 0
                        && native(lang, chars[start - 1])
                        && chars.get(i).is_some_and(|&c| native(lang, c));
                    if run.chars().any(latin_extended) || (inside && !ALLOWED.contains(&&*run)) {
                        found.push(format!("{lang}: {key}: {run:?}"));
                    }
                }
            }
        }
        assert!(found.is_empty(), "Latin inside native words: {found:#?}");
    }

    /// A key missing from a language silently shows the English text, so
    /// nothing at runtime points at it: every dictionary has exactly en's keys.
    #[test]
    fn every_language_has_every_key() {
        let en = loader::load_language("en").unwrap();
        for (lang, _) in crate::SUPPORTED_LANGUAGES {
            let data = loader::load_language(lang).unwrap();
            let mut missing: Vec<_> = en
                .strings
                .keys()
                .filter(|key| !data.strings.contains_key(*key))
                .chain(
                    en.formats
                        .keys()
                        .filter(|key| !data.formats.contains_key(*key)),
                )
                .collect();
            missing.sort();
            assert!(missing.is_empty(), "{lang} lacks {missing:?}");
            assert_eq!(
                data.strings.len(),
                en.strings.len(),
                "{lang}: extra strings"
            );
            assert_eq!(
                data.formats.len(),
                en.formats.len(),
                "{lang}: extra formats"
            );
        }
    }

    #[test]
    fn every_language_has_the_same_plural_words() {
        let en = loader::load_language("en").unwrap();
        let mut words: Vec<_> = en.plurals.keys().collect();
        words.sort();
        for (lang, _) in crate::SUPPORTED_LANGUAGES {
            let data = loader::load_language(lang).unwrap();
            let mut theirs: Vec<_> = data.plurals.keys().collect();
            theirs.sort();
            assert_eq!(theirs, words, "{lang}");
        }
    }

    #[test]
    fn russian_paste_placeholder_reads_as_a_phrase() {
        let t = RuntimeTranslation::new("ru").unwrap();
        let lines = |n| t.agent_paste_placeholder_fmt(1, &t.agent_paste_lines_fmt(n));
        assert_eq!(lines(2), "[#1 вставлено 2 строки]");
        assert_eq!(lines(6), "[#1 вставлено 6 строк]");
        assert_eq!(lines(21), "[#1 вставлено 21 строка]");
        assert_eq!(t.agent_paste_chars_fmt(1500), "1500 символов");
        assert_eq!(t.agent_paste_chars_fmt(42), "42 символа");
    }

    /// One pasted line or one copied character reads as singular, not as
    /// "1 Zeilen" or "(1 caracteres)".
    #[test]
    fn line_and_char_counts_agree_with_one() {
        let cases = [
            ("de", "1 Zeile", "2 Zeilen"),
            ("es", "1 línea", "2 líneas"),
            ("fr", "1 ligne", "2 lignes"),
            ("pt", "1 linha", "2 linhas"),
        ];
        for (lang, one, two) in cases {
            let t = RuntimeTranslation::new(lang).unwrap();
            assert_eq!(t.agent_paste_lines_fmt(1), one, "{lang}");
            assert_eq!(t.agent_paste_lines_fmt(2), two, "{lang}");
        }
        let es = RuntimeTranslation::new("es").unwrap();
        assert_eq!(es.agent_paste_chars_fmt(1), "1 carácter");
        assert_eq!(es.agent_paste_chars_fmt(5), "5 caracteres");
        assert!(es.editor_copied_fmt("\"a\"", 1).ends_with("(1 carácter)"));
        let pt = RuntimeTranslation::new("pt").unwrap();
        assert_eq!(pt.agent_paste_chars_fmt(1), "1 caractere");
        assert!(pt.editor_cut_fmt("\"ab\"", 2).ends_with("(2 caracteres)"));
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert_eq!(ru.editor_replaced_fmt(1), "Заменено 1 вхождение");
        assert_eq!(ru.editor_replaced_fmt(3), "Заменено 3 вхождения");
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.editor_replaced_fmt(1), "Replaced 1 occurrence");
        assert_eq!(en.editor_replaced_fmt(4), "Replaced 4 occurrences");
    }

    /// A commit of one file says "1 file", not "1 files".
    #[test]
    fn commit_title_agrees_with_its_count() {
        let cases = [
            (
                "en",
                "Commit 1 file to app (main)",
                "Commit 2 files to app (main)",
            ),
            (
                "ru",
                "Коммит 1 файл в app (main)",
                "Коммит 2 файла в app (main)",
            ),
            (
                "de",
                "1 Datei an app (main) committen",
                "2 Dateien an app (main) committen",
            ),
        ];
        for (lang, one, two) in cases {
            let t = RuntimeTranslation::new(lang).unwrap();
            assert_eq!(t.git_commit_title(1, "app", "main"), one, "{lang}");
            assert_eq!(t.git_commit_title(2, "app", "main"), two, "{lang}");
        }
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert_eq!(
            ru.git_commit_title(5, "app", "main"),
            "Коммит 5 файлов в app (main)"
        );
    }

    #[test]
    fn russian_counts_take_the_form_their_last_digits_ask_for() {
        let t = RuntimeTranslation::new("ru").unwrap();
        let file = |n| format!("{n} файл{}", t.pluralize(n, "file"));
        assert_eq!(file(1), "1 файл");
        assert_eq!(file(3), "3 файла");
        assert_eq!(file(5), "5 файлов");
        assert_eq!(file(11), "11 файлов");
        assert_eq!(file(13), "13 файлов");
        assert_eq!(file(21), "21 файл");
        assert_eq!(file(22), "22 файла");
        assert_eq!(file(111), "111 файлов");
        assert_eq!(file(0), "0 файлов");
    }

    #[test]
    fn item_counts_are_pluralized() {
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert_eq!(ru.status_item_count(3), "3 элемента");
        assert_eq!(ru.status_item_count(5), "5 элементов");
        assert_eq!(ru.status_item_count(21), "21 элемент");
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.status_item_count(2), "2 items");
        assert_eq!(en.file_info_items(1), "1 item");
        assert_eq!(ru.file_info_items(1), "1 элемент");
        assert_eq!(ru.file_info_items(3), "3 элемента");
        assert_eq!(
            ru.diagnostics_filter_fmt("все", 2),
            "Фильтр: все | 2 элемента"
        );
    }

    #[test]
    fn line_counts_are_pluralized() {
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert_eq!(ru.agent_more_lines(21), "… ещё 21 строка");
        assert_eq!(ru.agent_more_lines_above(3), "… ещё 3 строки выше");
        assert_eq!(
            ru.terminal_command_output_copied(5),
            "Вывод команды скопирован (5 строк)"
        );
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.agent_more_lines(1), "… 1 more line");
        assert_eq!(
            en.status_diagram_copied(1),
            "Copied diagram to clipboard (1 line)"
        );
        let hi = RuntimeTranslation::new("hi").unwrap();
        assert_eq!(hi.agent_more_lines(2), "… 2 और पंक्तियाँ");
    }

    #[test]
    fn deleted_lines_are_counted_as_lines() {
        let de = RuntimeTranslation::new("de").unwrap();
        assert_eq!(de.editor_deletion_marker(1), "1 Zeile gelöscht");
        assert_eq!(de.editor_deletion_marker(3), "3 Zeilen gelöscht");
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.editor_deletion_marker(2), "2 lines deleted");
    }

    /// Format keys must live in the TOML `[formats]` section (not `[strings]`),
    /// otherwise `format()` can't find them and returns an empty string. Guard
    /// the content-replace formats against that regression in every language.
    #[test]
    fn replace_format_keys_resolve_in_all_languages() {
        for lang in ["en", "ru", "zh"] {
            let t = RuntimeTranslation::new(lang).unwrap();

            let confirm = t.replace_confirm_fmt(2, 3);
            assert!(
                confirm.contains('2') && confirm.contains('3'),
                "{lang}: {confirm:?}"
            );

            let done = t.replace_done_fmt(2, 3);
            assert!(done.contains('2') && done.contains('3'), "{lang}: {done:?}");

            let sel = t.replace_selection_fmt(1, 4, 9);
            assert!(
                sel.contains('1') && sel.contains('4') && sel.contains('9'),
                "{lang}: {sel:?}"
            );

            // Directory item count — a format key with a `{count}` placeholder,
            // so it must also resolve from `[formats]` in every language.
            let items = t.file_info_items(42);
            assert!(items.contains("42"), "{lang}: {items:?}");
        }
    }

    /// Every language must carry its own duration units — a missing key
    /// silently falls back to English, which is the bug these replaced.
    #[test]
    fn duration_units_are_translated_everywhere() {
        let units = |t: &RuntimeTranslation| {
            [
                t.time_unit_days().to_string(),
                t.time_unit_hours().to_string(),
                t.time_unit_mins().to_string(),
                t.time_unit_secs().to_string(),
            ]
        };
        let english = units(&RuntimeTranslation::new("en").unwrap());
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let own = units(&RuntimeTranslation::new(code).unwrap());
            assert!(
                own.iter().all(|unit| !unit.is_empty()),
                "{code}: missing a duration unit"
            );
            // Latin-script languages legitimately share some units with
            // English; the ones with their own script must not.
            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert_ne!(
                    own, english,
                    "{code}: duration units left as the English fallback"
                );
            }
        }
    }

    /// The banner's field labels were literals, so every language showed the
    /// English keys. A dictionary that copies them over instead of translating
    /// them looks right to the key test above, so check the words themselves.
    #[test]
    fn banner_labels_are_translated_everywhere() {
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let t = RuntimeTranslation::new(code).unwrap();
            for label in [
                t.agent_banner_connection(),
                t.agent_banner_model(),
                t.agent_banner_tools(),
                t.agent_banner_cwd(),
                t.agent_banner_sessions(),
            ] {
                assert!(!label.is_empty(), "{code}: a banner label is empty");
            }
            // Latin-script languages legitimately share a word with English;
            // the ones with their own script must not. `cwd` is a path, so it
            // stays as is wherever the script allows.
            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert_ne!(t.agent_banner_connection(), "connection", "{code}");
                assert_ne!(t.agent_banner_model(), "model", "{code}");
                assert_ne!(t.agent_banner_tools(), "tools", "{code}");
                assert_ne!(t.agent_banner_sessions(), "sessions", "{code}");
            }
        }
    }

    /// The background-operations indicator and the git progress notices
    /// were English in every language; none may fall back to it again.
    #[test]
    fn operation_and_git_progress_texts_are_translated_everywhere() {
        let en = RuntimeTranslation::new("en").unwrap();
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            if *code == "en" {
                continue;
            }
            let t = RuntimeTranslation::new(code).unwrap();
            let texts = |t: &RuntimeTranslation| {
                [
                    t.op_activity_copying().to_string(),
                    t.op_activity_trashing().to_string(),
                    t.git_push_in_progress(),
                    t.busy_committing().to_string(),
                    t.git_pull_in_progress(),
                    t.git_fetch_in_progress(),
                    t.op_status_queued_fmt(3),
                    t.op_status_ops_fmt(2, 40),
                ]
            };
            let pairs = texts(&t).into_iter().zip(texts(&en));
            for (local, english) in pairs {
                assert!(!local.is_empty(), "{code}: empty");
                assert_ne!(local, english, "{code}: left in English");
            }
        }
    }

    /// The paste confirmation carries its verb inside each locale's own
    /// string. It used to take `{mode}` filled with a hardcoded `"Copy"`, so
    /// every non-English dictionary rendered the English word — and a verb
    /// slot cannot be filled grammatically where the verb goes last (de, ja,
    /// ko, tr, bn, hi). This guards both halves, and that the names block
    /// lands: the confirmation has to say *which* files, not only how many.
    #[test]
    fn paste_confirmation_carries_its_verb_in_every_language() {
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let t = RuntimeTranslation::new(code).unwrap();
            let msg = t.fm_paste_confirm(3, "a.txt\nb.txt", "/tmp/target");

            assert!(!msg.is_empty(), "{code}: empty paste confirmation");
            assert!(
                !msg.contains('{') && !msg.contains('}'),
                "{code}: unfilled placeholder in {msg:?}"
            );
            assert!(msg.contains("/tmp/target"), "{code}: lost the destination");
            assert!(msg.contains("a.txt"), "{code}: lost the names");

            // The verb must be localized, not the literal "Copy" the old call
            // site passed in. Latin-script languages legitimately share the
            // English word; scripted ones must not.
            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert!(
                    !msg.contains("Copy"),
                    "{code}: untranslated verb in {msg:?}"
                );
            }
        }
    }

    /// A paste of a cut deletes the sources, so its confirmation cannot read
    /// like a copy. Each move string swaps the verb in the locale's copy
    /// string, which is exactly the risk this guards: a swap that silently
    /// left the copy text in place would render "Copy" over a destructive Yes.
    #[test]
    fn the_move_confirmation_differs_from_the_copy_in_every_language() {
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let t = RuntimeTranslation::new(code).unwrap();
            let copy = t.fm_paste_confirm(3, "a.txt\nb.txt", "/tmp/target");
            let move_ = t.fm_paste_move_confirm(3, "a.txt\nb.txt", "/tmp/target");

            assert!(!move_.is_empty(), "{code}: empty move confirmation");
            assert!(
                !move_.contains('{') && !move_.contains('}'),
                "{code}: unfilled placeholder in {move_:?}"
            );
            assert!(
                move_.contains("/tmp/target"),
                "{code}: lost the destination"
            );
            assert!(move_.contains("a.txt"), "{code}: lost the names");
            assert_ne!(
                copy, move_,
                "{code}: a cut must not be confirmed with the copy wording"
            );

            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert!(
                    !move_.contains("Move") && !move_.contains("Copy"),
                    "{code}: untranslated verb in {move_:?}"
                );
            }
        }
    }

    /// A counted paste confirmation pluralizes where the language inflects:
    /// Russian asks for "файл / файла / файлов" by the last digits.
    #[test]
    fn paste_confirmation_pluralizes_per_language() {
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert!(ru.fm_paste_confirm(1, "a", "/d").contains("файл"), "1");
        assert!(ru.fm_paste_confirm(3, "a", "/d").contains("файла"), "3");
        assert!(ru.fm_paste_confirm(7, "a", "/d").contains("файлов"), "7");

        let en = RuntimeTranslation::new("en").unwrap();
        assert!(
            en.fm_paste_confirm(1, "a", "/d").contains("file to"),
            "one: no plural"
        );
        assert!(
            en.fm_paste_confirm(2, "a", "/d").contains("files to"),
            "two: plural"
        );
    }
}
