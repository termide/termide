//! The colors code is highlighted with: a theme's own over the built-in
//! light or dark palette.

use ratatui::style::{Color, Style};
use std::sync::{Mutex, PoisonError};
use termide_theme::SyntaxStyles;

use crate::languages::HIGHLIGHT_NAMES;
use crate::TreeSitterHighlighter;

/// A style per highlight of [`HIGHLIGHT_NAMES`].
#[derive(Debug)]
pub struct SyntaxPalette {
    styles: Vec<Style>,
}

impl SyntaxPalette {
    /// The style of highlight `index` (into [`HIGHLIGHT_NAMES`]).
    #[must_use]
    pub fn style(&self, index: usize) -> Option<Style> {
        self.styles.get(index).copied()
    }

    pub(crate) fn styles(&self) -> &[Style] {
        &self.styles
    }

    /// The style `color` stands for when it is a [`crate::syntax_slot`].
    #[must_use]
    pub fn resolve_slot(&self, color: Color) -> Option<Style> {
        let Color::Rgb(0x01, 0x03, index) = color else {
            return None;
        };
        self.style(usize::from(index))
    }

    fn new(syntax: SyntaxStyles, is_light_theme: bool) -> Self {
        // A scope that is neither a highlight nor above one colors nothing.
        for scope in syntax.scopes() {
            let used = HIGHLIGHT_NAMES.iter().any(|name| {
                name.strip_prefix(scope)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            });
            if !used {
                log::warn!("theme syntax scope {scope:?} is not one termide highlights");
            }
        }
        let styles = HIGHLIGHT_NAMES
            .iter()
            .map(|name| {
                let builtin = TreeSitterHighlighter::builtin_style(name, is_light_theme);
                match syntax.get(name) {
                    Some(own) => Style {
                        fg: own.fg.or(builtin.fg),
                        ..Style::default().add_modifier(own.modifiers)
                    },
                    None => builtin,
                }
            })
            .collect();
        Self { styles }
    }
}

/// The palette of a theme with `syntax`, light or dark. Built once per theme.
#[must_use]
pub fn syntax_palette(syntax: SyntaxStyles, is_light_theme: bool) -> &'static SyntaxPalette {
    type Built = Vec<(SyntaxStyles, bool, &'static SyntaxPalette)>;
    static BUILT: Mutex<Built> = Mutex::new(Vec::new());
    let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((.., palette)) = built
        .iter()
        .find(|(of, light, _)| *light == is_light_theme && *of == syntax)
    {
        return palette;
    }
    let palette: &'static SyntaxPalette =
        Box::leak(Box::new(SyntaxPalette::new(syntax, is_light_theme)));
    built.push((syntax, is_light_theme, palette));
    palette
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;
    use termide_theme::SyntaxStyle;

    fn style_of(palette: &SyntaxPalette, name: &str) -> Style {
        let index = HIGHLIGHT_NAMES.iter().position(|n| *n == name).unwrap();
        palette.style(index).unwrap()
    }

    #[test]
    fn a_theme_styles_its_scopes_and_the_rest_keep_the_builtin_ones() {
        let red = Color::Rgb(200, 0, 0);
        let entry = |name: &str, fg, modifiers| (name.to_string(), SyntaxStyle { fg, modifiers });
        let syntax = SyntaxStyles::leak(vec![
            entry("keyword", Some(red), Modifier::empty()),
            entry("function", Some(red), Modifier::empty()),
            entry("function.builtin", None, Modifier::ITALIC),
            entry("comment", None, Modifier::BOLD),
        ]);
        for light in [false, true] {
            let own = syntax_palette(syntax, light);
            let builtin = syntax_palette(SyntaxStyles::EMPTY, light);
            // An entry says it all: the built-in bold of keywords is gone.
            assert_eq!(style_of(own, "keyword"), Style::default().fg(red));
            assert_eq!(style_of(own, "function.method"), Style::default().fg(red));
            assert_eq!(
                style_of(own, "function.builtin"),
                Style::default().fg(red).add_modifier(Modifier::ITALIC)
            );
            assert_eq!(
                style_of(own, "comment"),
                Style {
                    fg: style_of(builtin, "comment").fg,
                    ..Style::default().add_modifier(Modifier::BOLD)
                }
            );
            assert_eq!(style_of(own, "string"), style_of(builtin, "string"));
            assert!(std::ptr::eq(own, syntax_palette(syntax, light)));
        }
    }
}
