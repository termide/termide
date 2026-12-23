//! Internationalization support for termide.
//!
//! Provides translation loading and language detection.

use std::sync::RwLock;

mod detect;
pub mod loader;
pub mod runtime;
mod thread_language;

pub use detect::detect_language;
pub use loader::{Metadata, PluralRules, TranslationData};
pub use thread_language::{use_language_on_this_thread, ThreadLanguage};

/// Supported languages with their native names (code, native_name).
/// Sorted alphabetically by language code.
pub const SUPPORTED_LANGUAGES: &[(&str, &str)] = &[
    ("bn", "বাংলা"),
    ("de", "Deutsch"),
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("hi", "हिन्दी"),
    ("id", "Bahasa Indonesia"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("pt", "Português"),
    ("ru", "Русский"),
    ("th", "ไทย"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
    ("zh", "中文"),
];

/// Global translation instance (RwLock for runtime switching).
///
/// Stores a leaked `&'static` reference so that `t()` can return `&'static dyn Translation`
/// without unsafe pointer casts. Old translations are intentionally leaked on language switch
/// (a few KB each, happens rarely).
static TRANSLATION: RwLock<Option<&'static dyn Translation>> = RwLock::new(None);

/// Current language code (RwLock for runtime switching).
static CURRENT_LANGUAGE: RwLock<String> = RwLock::new(String::new());

/// Bumped on every successful language change so cheap, hot-path caches of
/// translated strings (e.g. the menu bar) can detect a switch with a single
/// atomic load instead of allocating to read [`current_language`].
static LANGUAGE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

include!(concat!(env!("OUT_DIR"), "/translation_trait.rs"));

/// Translation trait for all user-facing strings.
pub trait Translation: Send + Sync {
    // One method per [strings] and [formats] key of i18n/en.toml, generated
    // by build.rs; the ones below are its `manual` signatures.
    generated_translation_methods!();

    /// The plural suffix (or form) for `count` under `key`'s rules in the
    /// active language; empty when no rule matches and `count == 1`.
    fn pluralize(&self, count: usize, key: &str) -> &str;
    /// "Copy N files to: <dest>" — the verb is part of each locale's own
    /// string, not a slot: German, Japanese, Korean, Turkish, Bengali and
    /// Hindi put it at the end, so a `{mode}` placeholder cannot be filled
    /// grammatically. `names` is a trailing block of the actual file names,
    /// so the confirmation says what lands and not only how many; it sits on
    /// its own lines, which is why one key serves every word order.
    fn fm_paste_confirm(&self, count: usize, names: &str, dest: &str) -> String;
    /// "Move N files to: <dest>" — the same shape as [`Self::fm_paste_confirm`]
    /// with the verb swapped, used when the clipboard carries a cut rather
    /// than a copy. A paste deletes the sources in that case, so the
    /// confirmation has to say which operation Yes commits to.
    fn fm_paste_move_confirm(&self, count: usize, names: &str, dest: &str) -> String;
    fn editor_deletion_marker(&self, count: usize) -> String;
    fn editor_folded_lines(&self, lines: usize) -> String;
    fn lsp_rename_result(&self, count: usize) -> String;
    /// The commit modal's title: how many files go into which branch.
    fn git_commit_title(&self, count: usize, repo: &str, branch: &str) -> String;
    /// "3 items": the source of an operation over several entries.
    fn status_item_count(&self, count: usize) -> String;
    /// "42 items": how many entries a directory holds itself, subdirectories
    /// not counted.
    fn file_info_items(&self, count: usize) -> String;
    /// The diagnostics panel's header: its filter and how many entries pass it.
    fn diagnostics_filter_fmt(&self, filter: &str, count: usize) -> String;
    /// Agent transcript: hidden lines below a folded message/output preview.
    fn agent_more_lines(&self, count: usize) -> String;
    /// Agent transcript: hidden lines above a folded tool's tail preview.
    fn agent_more_lines_above(&self, count: usize) -> String;
    /// The note after copying a diagram drawn as text.
    fn status_diagram_copied(&self, lines: usize) -> String;
    /// The note after copying a command's output.
    fn terminal_command_output_copied(&self, lines: usize) -> String;
    /// The editor's note after a copy: the text's start and its length.
    fn editor_copied_fmt(&self, preview: &str, count: usize) -> String;
    fn modal_copy_multiple_title(&self, count: usize) -> String;
    fn modal_move_multiple_title(&self, count: usize) -> String;
    fn modal_delete_multiple_title(&self, count: usize) -> String;
    fn modal_trash_multiple_title(&self, count: usize) -> String;
    fn agent_paste_lines_fmt(&self, count: usize) -> String;
    fn agent_paste_chars_fmt(&self, count: usize) -> String;
    fn git_status_added(&self) -> String;
    fn git_status_deleted(&self) -> String;
    fn git_status_modified(&self) -> String;
    fn git_status_renamed(&self) -> String;
    fn git_status_untracked(&self) -> String;
    fn git_push_in_progress(&self) -> String;
    fn git_pull_in_progress(&self) -> String;
    fn git_fetch_in_progress(&self) -> String;
    fn git_push_success(&self) -> String;
    fn git_push_failed(&self) -> String;
    fn git_pull_success(&self) -> String;
    fn git_pull_failed(&self) -> String;
    fn git_completed(&self) -> String;
    fn time_minutes_ago(&self, count: usize) -> String;
    fn time_hours_ago(&self, count: usize) -> String;
    fn time_days_ago(&self, count: usize) -> String;
    fn time_weeks_ago(&self, count: usize) -> String;
    fn time_months_ago(&self, count: usize) -> String;
    fn time_years_ago(&self, count: usize) -> String;
    fn git_action_files_fmt(&self, action: &str, count: usize) -> String;
    fn git_diff_files_count_fmt(&self, count: usize) -> String;
    fn op_files_uploaded_fmt(&self, count: usize) -> String;
    fn op_deleted_items_fmt(&self, count: usize) -> String;
    fn op_deleted_items_errors_fmt(&self, count: usize, errors: usize) -> String;
    fn lsp_code_action_applied_fmt(&self, count: usize) -> String;
    fn editor_replaced_fmt(&self, count: usize) -> String;
    fn editor_cut_fmt(&self, preview: &str, count: usize) -> String;
}

/// Initialize translation system.
///
/// Returns Ok(()) on success, Err if translation loading fails completely
/// (including fallback to English).
pub fn init() -> anyhow::Result<()> {
    init_with_language("auto")
}

/// Initialize translation system with specified language.
///
/// Returns Ok(()) on success, Err if translation loading fails completely
/// (including fallback to English).
pub fn init_with_language(lang: &str) -> anyhow::Result<()> {
    let detected = if lang == "auto" || lang.is_empty() {
        detect_language()
    } else {
        lang.to_string()
    };

    let translation = runtime::RuntimeTranslation::new(&detected).or_else(|e| {
        log::warn!(
            "Failed to load translations for '{}': {}. Falling back to English",
            detected,
            e
        );
        runtime::RuntimeTranslation::new("en")
    })?;

    let leaked: &'static dyn Translation = Box::leak(Box::new(translation));
    if let Ok(mut guard) = TRANSLATION.write() {
        *guard = Some(leaked);
    }
    if let Ok(mut guard) = CURRENT_LANGUAGE.write() {
        *guard = detected;
    }
    LANGUAGE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// Set language at runtime (for live preview and language switching).
///
/// Returns Ok(()) on success, Err if language loading fails.
pub fn set_language(lang: &str) -> anyhow::Result<()> {
    let translation = runtime::RuntimeTranslation::new(lang)?;
    let leaked: &'static dyn Translation = Box::leak(Box::new(translation));

    if let Ok(mut guard) = TRANSLATION.write() {
        *guard = Some(leaked);
    }
    if let Ok(mut guard) = CURRENT_LANGUAGE.write() {
        *guard = lang.to_string();
    }
    LANGUAGE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// Monotonic counter incremented on every language change. Cheap to read (one
/// atomic load); caches of translated strings can store the value they were
/// built at and rebuild when it differs.
pub fn language_generation() -> u64 {
    if let Some(generation) = thread_language::generation() {
        return generation;
    }
    LANGUAGE_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// Localized "N units ago" for an elapsed duration in `seconds`, using the
/// current translation. Buckets scale just-now → minutes → hours → days →
/// weeks → months → years. Shared by session listings and git blame so both
/// stay translated and consistent.
#[must_use]
pub fn relative_age(seconds: u64) -> String {
    let tr = t();
    match seconds {
        0..=59 => tr.time_just_now().to_string(),
        60..=3_599 => tr.time_minutes_ago((seconds / 60) as usize),
        3_600..=86_399 => tr.time_hours_ago((seconds / 3_600) as usize),
        86_400..=604_799 => tr.time_days_ago((seconds / 86_400) as usize),
        604_800..=2_591_999 => tr.time_weeks_ago((seconds / 604_800) as usize),
        2_592_000..=31_535_999 => tr.time_months_ago((seconds / 2_592_000) as usize),
        _ => tr.time_years_ago((seconds / 31_536_000) as usize),
    }
}

/// A duration as every timer in termide shows it: whole seconds (rounded)
/// with localized units, as its two largest parts — `45s` under a minute,
/// `1m13s` under an hour, `2h5m` under a day, `3d4h` beyond — and a zero
/// smaller part left out (`5m`, `2h`).
///
/// Distinct from [`relative_age`], which says how long *ago* something
/// happened: this one counts how long something lasts or has been running.
#[must_use]
pub fn duration(elapsed: std::time::Duration) -> String {
    let tr = t();
    let total = (elapsed.as_millis() + 500) / 1000;
    let (mins, secs) = (total / 60, total % 60);
    let (hours, mins_left) = (mins / 60, mins % 60);
    let (days, hours_left) = (hours / 24, hours % 24);
    let parts = if mins == 0 {
        (secs, tr.time_unit_secs(), 0, "")
    } else if hours == 0 {
        (mins, tr.time_unit_mins(), secs, tr.time_unit_secs())
    } else if days == 0 {
        (hours, tr.time_unit_hours(), mins_left, tr.time_unit_mins())
    } else {
        (days, tr.time_unit_days(), hours_left, tr.time_unit_hours())
    };
    match parts {
        (big, big_unit, 0, _) => format!("{big}{big_unit}"),
        (big, big_unit, small, small_unit) => format!("{big}{big_unit}{small}{small_unit}"),
    }
}

/// Get the current translation.
///
/// The application calls [`init`] / [`init_with_language`] at startup to select
/// the configured language. If `t()` is reached before that (e.g. in unit
/// tests, or an early code path), it lazily falls back to English rather than
/// panicking, so callers never crash on an uninitialized translation system.
pub fn t() -> &'static dyn Translation {
    if let Some(t) = thread_language::translation() {
        return t;
    }
    if let Ok(guard) = TRANSLATION.read() {
        if let Some(t) = *guard {
            return t;
        }
    }
    // Not initialized yet — install the built-in English translation.
    let en: &'static dyn Translation = Box::leak(Box::new(
        runtime::RuntimeTranslation::new("en").expect("built-in English translations must load"),
    ));
    if let Ok(mut guard) = TRANSLATION.write() {
        if let Some(t) = *guard {
            return t; // another thread initialized it in the meantime
        }
        *guard = Some(en);
    }
    en
}

/// Get the current language code.
pub fn current_language() -> String {
    if let Some(code) = thread_language::code() {
        return code;
    }
    CURRENT_LANGUAGE
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_else(|_| "en".to_string())
}

/// Get list of all supported languages with their native names.
/// Returns Vec of (code, native_name) tuples.
pub fn get_language_list() -> Vec<(&'static str, &'static str)> {
    SUPPORTED_LANGUAGES.to_vec()
}

/// Get the native name of a language by its code.
pub fn get_language_name(code: &str) -> Option<&'static str> {
    SUPPORTED_LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::{duration, relative_age};
    use std::time::Duration;

    // `relative_age` falls back to the built-in English translation when no
    // language is initialized, so these assert the English bucket wording.
    #[test]
    fn relative_age_buckets() {
        assert_eq!(relative_age(30), "just now");
        assert_eq!(relative_age(300), "5 minutes ago"); // 5 min
        assert_eq!(relative_age(7_200), "2 hours ago");
        assert_eq!(relative_age(2 * 86_400), "2 days ago");
        assert_eq!(relative_age(2 * 604_800), "2 weeks ago");
        assert_eq!(relative_age(3 * 2_592_000), "3 months ago");
        // Years bucket — the case git blame previously handled but session did not.
        assert_eq!(relative_age(3 * 31_536_000), "3 years ago");
        assert_eq!(relative_age(31_536_000), "1 year ago");
    }

    /// The units come from the translation; with none initialized these
    /// assert the English fallback.
    #[test]
    fn durations_show_their_two_largest_parts() {
        let ms = |ms: u64| duration(Duration::from_millis(ms));
        assert_eq!(ms(0), "0s");
        assert_eq!(ms(1_400), "1s");
        assert_eq!(ms(45_000), "45s");
        assert_eq!(ms(60_000), "1m");
        assert_eq!(ms(73_000), "1m13s");
        assert_eq!(ms(3_600_000), "1h");
        assert_eq!(ms((2 * 3600 + 5 * 60 + 30) * 1000), "2h5m");
        assert_eq!(ms((3 * 86_400 + 4 * 3600) * 1000), "3d4h");
        assert_eq!(ms(2 * 86_400_000 + 59_000), "2d");
    }
}
