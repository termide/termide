//! Syntax highlighting for termide using tree-sitter.
//!
//! Provides syntax highlighting capabilities for multiple programming languages.

use ratatui::style::{Color, Modifier, Style};
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use tree_sitter::Query;
use tree_sitter_highlight::HighlightConfiguration;

mod cache;
mod document;
mod keyword;
mod languages;
mod layers;

pub use cache::{HighlightCache, LineHighlighter, WHOLE_DOCUMENT_BYTE_LIMIT};
pub use document::{DocumentRevision, DocumentSource};
pub use keyword::KeywordSyntax;
pub use languages::{detect_language, HIGHLIGHT_NAMES, SUPPORTED_LANGUAGES};

use languages::KOTLIN_HIGHLIGHTS;

/// Global static highlighter (lazily initialized)
static GLOBAL_HIGHLIGHTER: OnceLock<TreeSitterHighlighter> = OnceLock::new();

/// Get global highlighter
pub fn global_highlighter() -> &'static TreeSitterHighlighter {
    GLOBAL_HIGHLIGHTER.get_or_init(TreeSitterHighlighter::new)
}

/// The color that stands for highlight `index` (into [`HIGHLIGHT_NAMES`]) in
/// a [`HighlightCache::with_slots`]: code highlighted with it does not depend
/// on the theme, and [`resolve_syntax_slot`] gives the real color on output.
#[must_use]
pub const fn syntax_slot(index: usize) -> Color {
    // HIGHLIGHT_NAMES is far shorter than 256 (checked in the tests).
    Color::Rgb(0x01, 0x03, index as u8)
}

/// The light or dark palette's color for `color` when it is a
/// [`syntax_slot`].
#[must_use]
pub fn resolve_syntax_slot(color: Color, is_light_theme: bool) -> Option<Color> {
    static PALETTES: OnceLock<[Vec<Color>; 2]> = OnceLock::new();
    let Color::Rgb(0x01, 0x03, index) = color else {
        return None;
    };
    let palettes = PALETTES.get_or_init(|| {
        let palette = |light: bool| {
            HIGHLIGHT_NAMES
                .iter()
                .map(|name| {
                    if light {
                        TreeSitterHighlighter::color_for_highlight_light(name).0
                    } else {
                        TreeSitterHighlighter::color_for_highlight_dark(name).0
                    }
                })
                .collect()
        };
        [palette(false), palette(true)]
    });
    palettes[usize::from(is_light_theme)]
        .get(usize::from(index))
        .copied()
}

/// Syntax highlighter manager based on tree-sitter
pub struct TreeSitterHighlighter {
    /// Configurations for each supported language
    configs: HashMap<&'static str, HighlightConfiguration>,
    /// Per language, what incremental highlighting needs beyond the config
    /// (see [`TreeSitterHighlighter::incremental_highlights`]).
    queries: HashMap<&'static str, LanguageQueries>,
    /// Highlight category names for mapping to colors
    highlight_names: Vec<String>,
}

impl TreeSitterHighlighter {
    /// Create new highlighter with support for all languages
    pub fn new() -> Self {
        let mut configs = HashMap::new();
        let mut queries = HashMap::new();

        // Define highlight category names (standard for tree-sitter)
        let highlight_names = HIGHLIGHT_NAMES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();

        // Load configurations for all supported languages
        // Main programming languages
        Self::load_language_config(
            &mut configs,
            &mut queries,
            "rust",
            tree_sitter_rust::LANGUAGE.into(),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "python",
            tree_sitter_python::LANGUAGE.into(),
            tree_sitter_python::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "go",
            tree_sitter_go::LANGUAGE.into(),
            tree_sitter_go::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "javascript",
            tree_sitter_javascript::LANGUAGE.into(),
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::INJECTIONS_QUERY,
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "typescript",
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "tsx",
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        // JSX is parsed by the JavaScript grammar; its highlights are the base
        // JavaScript query plus the JSX-specific additions.
        let jsx_query = format!(
            "{}\n{}",
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY
        );
        Self::load_language_config(
            &mut configs,
            &mut queries,
            "jsx",
            tree_sitter_javascript::LANGUAGE.into(),
            &jsx_query,
            tree_sitter_javascript::INJECTIONS_QUERY,
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "c",
            tree_sitter_c::LANGUAGE.into(),
            tree_sitter_c::HIGHLIGHT_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "cpp",
            tree_sitter_cpp::LANGUAGE.into(),
            tree_sitter_cpp::HIGHLIGHT_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "java",
            tree_sitter_java::LANGUAGE.into(),
            tree_sitter_java::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "kotlin",
            tree_sitter_kotlin_ng::LANGUAGE.into(),
            KOTLIN_HIGHLIGHTS,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "ruby",
            tree_sitter_ruby::LANGUAGE.into(),
            tree_sitter_ruby::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        // LANGUAGE_PHP (the full template grammar, not PHP_ONLY): real .php files
        // interleave HTML with `<?php … ?>` blocks. This grammar tracks the
        // HTML↔PHP mode; the markup between PHP tags is parsed into `text` nodes.
        // The bundled injections query only covers phpdoc/heredoc, so we append
        // a rule routing those `text` nodes to the HTML grammar — that is what
        // colours the HTML in a template. It only pays off under whole-document
        // highlighting (see `HighlightCache::set_document`), which keeps the
        // cross-line mode state the per-line path cannot.
        let php_injections = format!(
            "{}\n((text) @injection.content (#set! injection.language \"html\"))",
            tree_sitter_php::INJECTIONS_QUERY
        );
        Self::load_language_config(
            &mut configs,
            &mut queries,
            "php",
            tree_sitter_php::LANGUAGE_PHP.into(),
            tree_sitter_php::HIGHLIGHTS_QUERY,
            &php_injections,
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "haskell",
            tree_sitter_haskell::LANGUAGE.into(),
            tree_sitter_haskell::HIGHLIGHTS_QUERY,
            tree_sitter_haskell::INJECTIONS_QUERY,
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "nix",
            tree_sitter_nix::LANGUAGE.into(),
            tree_sitter_nix::HIGHLIGHTS_QUERY,
            tree_sitter_nix::INJECTIONS_QUERY,
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "lua",
            tree_sitter_lua::LANGUAGE.into(),
            tree_sitter_lua::HIGHLIGHTS_QUERY,
            tree_sitter_lua::INJECTIONS_QUERY,
            &highlight_names,
        );

        // Web technologies
        Self::load_language_config(
            &mut configs,
            &mut queries,
            "html",
            tree_sitter_html::LANGUAGE.into(),
            tree_sitter_html::HIGHLIGHTS_QUERY,
            tree_sitter_html::INJECTIONS_QUERY,
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "css",
            tree_sitter_css::LANGUAGE.into(),
            tree_sitter_css::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "json",
            tree_sitter_json::LANGUAGE.into(),
            tree_sitter_json::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        // Configuration formats
        Self::load_language_config(
            &mut configs,
            &mut queries,
            "toml",
            tree_sitter_toml_ng::LANGUAGE.into(),
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "yaml",
            tree_sitter_yaml::LANGUAGE.into(),
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
            "",
            &highlight_names,
        );

        Self::load_language_config(
            &mut configs,
            &mut queries,
            "bash",
            tree_sitter_bash::LANGUAGE.into(),
            tree_sitter_bash::HIGHLIGHT_QUERY,
            "",
            &highlight_names,
        );

        // Markdown (has separate block and inline grammars)
        Self::load_language_config(
            &mut configs,
            &mut queries,
            "markdown",
            tree_sitter_md::LANGUAGE.into(),
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
            tree_sitter_md::INJECTION_QUERY_BLOCK,
            &highlight_names,
        );

        Self {
            configs,
            queries,
            highlight_names,
        }
    }

    /// Helper function to load language configuration
    fn load_language_config(
        configs: &mut HashMap<&'static str, HighlightConfiguration>,
        queries: &mut HashMap<&'static str, LanguageQueries>,
        name: &'static str,
        language: tree_sitter::Language,
        highlights_query: &str,
        injections_query: &str,
        highlight_names: &[String],
    ) {
        match HighlightConfiguration::new(language, name, highlights_query, injections_query, "") {
            Ok(mut config) => {
                config.configure(highlight_names);
                // Every loaded language is highlighted incrementally, so one
                // whose queries do not split is left out like a failed config.
                match LanguageQueries::new(&config, injections_query, highlight_names) {
                    Ok(language_queries) => {
                        queries.insert(name, language_queries);
                        configs.insert(name, config);
                    }
                    Err(e) => log::error!("Failed to load injections for {name}: {e:?}"),
                }
            }
            Err(e) => {
                // A failed grammar must not silently disable highlighting for the
                // language; surface it so version/ABI regressions are diagnosable.
                log::error!("Failed to load syntax highlighting for {name}: {e:?}");
            }
        }
    }

    /// Determine language by file extension
    pub fn language_for_file(&self, path: &Path) -> Option<&'static str> {
        detect_language(path)
    }

    /// Get configuration for language by name
    pub fn get_config(&self, language: &str) -> Option<&HighlightConfiguration> {
        self.configs.get(language)
    }

    /// The queries of `language` for incremental highlighting: its highlights
    /// and injections, the way `tree_sitter_highlight` reads them from the
    /// language's config. `Some` for every language with a config.
    pub(crate) fn incremental_highlights(
        &self,
        language: &str,
    ) -> Option<document::QueryHighlights<'_>> {
        let (&name, config) = self.configs.get_key_value(language)?;
        let queries = self.queries.get(language)?;
        Some(queries.highlights(name, config))
    }

    /// Convert highlight index to ratatui Style
    pub fn style_for_highlight(&self, highlight_id: usize, is_light_theme: bool) -> Style {
        let highlight_name = self
            .highlight_names
            .get(highlight_id)
            .map(|s| s.as_str())
            .unwrap_or("");

        // Map highlight names to colors
        let (fg, modifiers) = if is_light_theme {
            Self::color_for_highlight_light(highlight_name)
        } else {
            Self::color_for_highlight_dark(highlight_name)
        };

        let mut style = Style::default().fg(fg);
        for modifier in modifiers {
            style = style.add_modifier(modifier);
        }
        style
    }

    /// Style for a highlight category name (e.g. "keyword", "comment"). Used by
    /// the lightweight keyword highlighter so its colors match the tree-sitter
    /// palette / theme.
    pub fn style_for_name(&self, name: &str, is_light_theme: bool) -> Style {
        let (fg, modifiers) = if is_light_theme {
            Self::color_for_highlight_light(name)
        } else {
            Self::color_for_highlight_dark(name)
        };
        let mut style = Style::default().fg(fg);
        for modifier in modifiers {
            style = style.add_modifier(modifier);
        }
        style
    }

    /// Color scheme for dark theme (One Dark inspired)
    fn color_for_highlight_dark(name: &str) -> (Color, Vec<Modifier>) {
        match name {
            "comment" => (Color::Rgb(105, 112, 125), vec![Modifier::ITALIC]),
            "keyword" => (Color::Rgb(199, 146, 234), vec![Modifier::BOLD]),
            "function" | "function.builtin" | "function.method" => {
                (Color::Rgb(130, 170, 255), vec![])
            }
            "string" | "string.special" => (Color::Rgb(152, 195, 121), vec![]),
            "number" => (Color::Rgb(209, 154, 102), vec![]),
            "constant" | "constant.builtin" => (Color::Rgb(229, 192, 123), vec![]),
            "type" | "type.builtin" => (Color::Rgb(86, 182, 194), vec![]),
            "variable" | "variable.parameter" => (Color::Rgb(224, 108, 117), vec![]),
            "variable.builtin" => (Color::Rgb(224, 108, 117), vec![Modifier::ITALIC]),
            "property" => (Color::Rgb(152, 195, 121), vec![]),
            "operator" => (Color::Rgb(198, 120, 221), vec![]),
            "punctuation" | "punctuation.bracket" | "punctuation.delimiter" => {
                (Color::Rgb(171, 178, 191), vec![])
            }
            "punctuation.special" => (Color::Rgb(198, 120, 221), vec![]),
            "constructor" => (Color::Rgb(229, 192, 123), vec![Modifier::BOLD]),
            "tag" => (Color::Rgb(224, 108, 117), vec![]),
            "attribute" => (Color::Rgb(209, 154, 102), vec![]),
            "label" => (Color::Rgb(229, 192, 123), vec![]),
            "escape" => (Color::Rgb(86, 182, 194), vec![]),
            "embedded" => (Color::Rgb(198, 120, 221), vec![]),
            _ => (Color::Rgb(171, 178, 191), vec![]),
        }
    }

    /// Color scheme for light theme (GitHub Light inspired)
    fn color_for_highlight_light(name: &str) -> (Color, Vec<Modifier>) {
        match name {
            "comment" => (Color::Rgb(106, 115, 125), vec![Modifier::ITALIC]),
            "keyword" => (Color::Rgb(215, 58, 73), vec![Modifier::BOLD]),
            "function" | "function.builtin" | "function.method" => {
                (Color::Rgb(111, 66, 193), vec![])
            }
            "string" | "string.special" => (Color::Rgb(3, 102, 214), vec![]),
            "number" => (Color::Rgb(0, 92, 197), vec![]),
            "constant" | "constant.builtin" => (Color::Rgb(0, 92, 197), vec![]),
            "type" | "type.builtin" => (Color::Rgb(215, 58, 73), vec![]),
            "variable" | "variable.parameter" => (Color::Rgb(0, 92, 197), vec![]),
            "variable.builtin" => (Color::Rgb(0, 92, 197), vec![Modifier::ITALIC]),
            "property" => (Color::Rgb(0, 92, 197), vec![]),
            "operator" => (Color::Rgb(215, 58, 73), vec![]),
            "punctuation" | "punctuation.bracket" | "punctuation.delimiter" => {
                (Color::Rgb(36, 41, 46), vec![])
            }
            "punctuation.special" => (Color::Rgb(215, 58, 73), vec![]),
            "constructor" => (Color::Rgb(111, 66, 193), vec![Modifier::BOLD]),
            "tag" => (Color::Rgb(34, 134, 58), vec![]),
            "attribute" => (Color::Rgb(111, 66, 193), vec![]),
            "label" => (Color::Rgb(111, 66, 193), vec![]),
            "escape" => (Color::Rgb(0, 92, 197), vec![]),
            "embedded" => (Color::Rgb(215, 58, 73), vec![]),
            _ => (Color::Rgb(36, 41, 46), vec![]),
        }
    }
}

impl Default for TreeSitterHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

/// What `HighlightConfiguration` works out from a language's queries but keeps
/// private, worked out the same way so the incremental path can follow it.
struct LanguageQueries {
    /// Highlight index (into `HIGHLIGHT_NAMES`) per capture index.
    capture_highlights: Vec<Option<usize>>,
    /// The config's query starts with this many injection patterns (no
    /// locals query is loaded, so the highlight patterns follow them).
    injection_patterns: usize,
    /// The injections marked `injection.combined`, which the config's query
    /// has disabled: they are matched over a whole tree at once.
    combined_injections: Option<Query>,
    content_capture: Option<u32>,
    language_capture: Option<u32>,
}

impl LanguageQueries {
    fn new(
        config: &HighlightConfiguration,
        injections_query: &str,
        highlight_names: &[String],
    ) -> Result<Self, tree_sitter::QueryError> {
        let query = &config.query;
        let injection_patterns = (0..query.pattern_count())
            .filter(|&i| query.start_byte_for_pattern(i) < injections_query.len())
            .count();
        let is_combined = |i: usize| {
            query
                .property_settings(i)
                .iter()
                .any(|s| &*s.key == "injection.combined")
        };
        let combined_injections = if (0..injection_patterns).any(is_combined) {
            let mut combined = Query::new(&config.language, injections_query)?;
            for i in (0..injection_patterns).filter(|&i| !is_combined(i)) {
                combined.disable_pattern(i);
            }
            Some(combined)
        } else {
            None
        };
        let capture = |name: &str| {
            query
                .capture_names()
                .iter()
                .position(|n| *n == name)
                .map(|i| i as u32)
        };
        Ok(Self {
            capture_highlights: map_capture_names(query.capture_names(), highlight_names),
            injection_patterns,
            combined_injections,
            content_capture: capture("injection.content"),
            language_capture: capture("injection.language"),
        })
    }

    fn highlights<'a>(
        &'a self,
        name: &'a str,
        config: &'a HighlightConfiguration,
    ) -> document::QueryHighlights<'a> {
        document::QueryHighlights {
            name,
            language: &config.language,
            query: &config.query,
            capture_highlights: &self.capture_highlights,
            injection_patterns: self.injection_patterns,
            combined_injections: self.combined_injections.as_ref(),
            content_capture: self.content_capture,
            language_capture: self.language_capture,
        }
    }
}

/// The recognised highlight name each capture name maps to, chosen the way
/// `HighlightConfiguration::configure` does: the name with the most
/// dot-separated parts that all occur in the capture name.
fn map_capture_names(capture_names: &[&str], recognized_names: &[String]) -> Vec<Option<usize>> {
    capture_names
        .iter()
        .map(|capture_name| {
            let parts: Vec<&str> = capture_name.split('.').collect();
            let mut best = None;
            let mut best_len = 0;
            for (i, recognized) in recognized_names.iter().enumerate() {
                let mut len = 0;
                let mut matches = true;
                for part in recognized.split('.') {
                    len += 1;
                    if !parts.contains(&part) {
                        matches = false;
                        break;
                    }
                }
                if matches && len > best_len {
                    best = Some(i);
                    best_len = len;
                }
            }
            best
        })
        .collect()
}

/// Alias for backward compatibility
pub type SyntaxHighlighter = TreeSitterHighlighter;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_language_has_a_config() {
        let h = global_highlighter();
        for lang in SUPPORTED_LANGUAGES {
            assert!(
                h.get_config(lang).is_some(),
                "SUPPORTED_LANGUAGES lists {lang} but no grammar config is loaded"
            );
        }
    }

    #[test]
    fn detected_languages_are_all_loaded() {
        // Every language detect_language can return must have a loaded config,
        // otherwise the file silently falls back to plain text.
        let h = global_highlighter();
        let samples = [
            "a.rs", "a.py", "a.go", "a.js", "a.ts", "a.tsx", "a.jsx", "a.c", "a.cpp", "a.java",
            "a.kt", "a.rb", "a.php", "a.hs", "a.nix", "a.lua", "a.html", "a.css", "a.json",
            "a.toml", "a.yaml", "a.sh", "a.md",
        ];
        for sample in samples {
            let lang = detect_language(Path::new(sample))
                .unwrap_or_else(|| panic!("{sample} should detect a language"));
            assert!(
                h.get_config(lang).is_some(),
                "{sample} detected as {lang} but no config is loaded"
            );
        }
    }

    #[test]
    fn syntax_slots_resolve_to_either_palette() {
        // Every highlight has a slot of its own, which a u8 must hold.
        assert!(HIGHLIGHT_NAMES.len() <= usize::from(u8::MAX));
        let h = global_highlighter();
        for (index, name) in HIGHLIGHT_NAMES.iter().enumerate() {
            for light in [false, true] {
                assert_eq!(
                    resolve_syntax_slot(syntax_slot(index), light),
                    h.style_for_highlight(index, light).fg,
                    "{name} (light: {light})"
                );
            }
        }
        assert_eq!(resolve_syntax_slot(Color::Rgb(1, 2, 0), false), None);
    }

    #[test]
    fn a_slot_cache_highlights_with_slots() {
        let fg = Color::Rgb(0x01, 0x02, 0);
        let mut cache = HighlightCache::with_slots(global_highlighter(), fg);
        cache.set_syntax("rust");
        cache.set_document("fn main() {}");
        let segments = cache.get_line_segments(0, "fn main() {}");
        let keyword = HIGHLIGHT_NAMES
            .iter()
            .position(|n| *n == "keyword")
            .unwrap();
        let fn_style = segments
            .iter()
            .find(|(text, _)| text.as_ref() == "fn")
            .map(|(_, style)| *style)
            .expect("`fn` is a segment");
        assert_eq!(fn_style.fg, Some(syntax_slot(keyword)));
        assert!(fn_style.add_modifier.contains(Modifier::BOLD));
    }
}
