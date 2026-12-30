//! The code colors of a theme: its `[syntax]` section.

use ratatui::style::{Color, Modifier};

/// How a theme draws one syntax scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxStyle {
    /// The color; `None` leaves the one the scope has without the entry.
    pub fg: Option<Color>,
    pub modifiers: Modifier,
}

/// The syntax scopes a theme styles, by name (`keyword`,
/// `function.builtin`); empty for a theme without a `[syntax]` section.
#[derive(Debug, Clone, Copy, Eq)]
pub struct SyntaxStyles(&'static [(String, SyntaxStyle)]);

impl SyntaxStyles {
    pub const EMPTY: Self = Self(&[]);

    /// Keep `styles` for the life of the program, as the themes are.
    #[must_use]
    pub fn leak(styles: Vec<(String, SyntaxStyle)>) -> Self {
        if styles.is_empty() {
            return Self::EMPTY;
        }
        Self(Box::leak(styles.into_boxed_slice()))
    }

    /// The style of `scope`: its own entry, or else that of the nearest scope
    /// above it (`function` for `function.builtin`). An entry without a color
    /// takes the color from further up.
    #[must_use]
    pub fn get(&self, scope: &str) -> Option<SyntaxStyle> {
        let above = std::iter::successors(Some(scope), |s| s.rsplit_once('.').map(|(up, _)| up));
        let mut entries = above.filter_map(|name| {
            self.0
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, style)| *style)
        });
        let nearest = entries.next()?;
        Some(SyntaxStyle {
            fg: nearest.fg.or_else(|| entries.find_map(|style| style.fg)),
            ..nearest
        })
    }

    /// The names of the scopes styled.
    pub fn scopes(&self) -> impl Iterator<Item = &'static str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    /// The same styles with `color` applied to each color.
    #[must_use]
    pub(crate) fn map_colors(&self, color: impl Fn(Color) -> Color) -> Self {
        Self::leak(
            self.0
                .iter()
                .map(|(name, style)| {
                    let fg = style.fg.map(&color);
                    (name.clone(), SyntaxStyle { fg, ..*style })
                })
                .collect(),
        )
    }
}

impl PartialEq for SyntaxStyles {
    fn eq(&self, other: &Self) -> bool {
        // Compared every frame, nearly always with itself.
        std::ptr::eq(self.0, other.0) || self.0 == other.0
    }
}
