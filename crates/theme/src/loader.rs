//! Theme loading from TOML files.

use anyhow::Result;
use ratatui::style::{Color, Modifier};
use serde::Deserialize;
use std::path::Path;

use crate::{SyntaxStyle, SyntaxStyles, Theme};

/// Color representation in TOML.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum TomlColor {
    Named(String),
    Rgb { rgb: [u8; 3] },
}

impl TomlColor {
    /// The colour this value names; `key` is the setting it is under, for
    /// the warning when it names none.
    fn to_color(&self, key: &str) -> Color {
        match self {
            TomlColor::Named(name) => named_color(name).unwrap_or_else(|| {
                log::warn!("theme colour {key} = {name:?} is not a colour; using White");
                Color::White
            }),
            TomlColor::Rgb { rgb } => Color::Rgb(rgb[0], rgb[1], rgb[2]),
        }
    }
}

/// A colour by name, or as `#rgb` / `#rrggbb`.
fn named_color(name: &str) -> Option<Color> {
    if let Some(hex) = name.strip_prefix('#') {
        return hex_color(hex);
    }
    // Match case-insensitively so `Reset`/`reset`, `White`/`white`,
    // etc. all resolve regardless of how the user typed them.
    Some(match name.to_ascii_lowercase().as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" => Color::Gray,
        "darkgray" => Color::DarkGray,
        "lightred" => Color::LightRed,
        "lightgreen" => Color::LightGreen,
        "lightyellow" => Color::LightYellow,
        "lightblue" => Color::LightBlue,
        "lightmagenta" => Color::LightMagenta,
        "lightcyan" => Color::LightCyan,
        "white" => Color::White,
        "reset" => Color::Reset,
        _ => return None,
    })
}

/// `rgb` or `rrggbb` in hexadecimal, without the `#`.
fn hex_color(hex: &str) -> Option<Color> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |digits: &str| u8::from_str_radix(digits, 16).ok();
    match hex.len() {
        3 => {
            // `#abc` is `#aabbcc`.
            let short = |i: usize| channel(&hex[i..=i]).map(|v| v * 17);
            Some(Color::Rgb(short(0)?, short(1)?, short(2)?))
        }
        6 => Some(Color::Rgb(
            channel(&hex[0..2])?,
            channel(&hex[2..4])?,
            channel(&hex[4..6])?,
        )),
        _ => None,
    }
}

/// TOML theme colors structure.
#[derive(Debug, Clone, Deserialize)]
struct TomlColors {
    bg: TomlColor,
    fg: TomlColor,
    accented_bg: TomlColor,
    accented_fg: TomlColor,
    selected_bg: TomlColor,
    selected_fg: TomlColor,
    disabled: TomlColor,
    success: TomlColor,
    warning: TomlColor,
    error: TomlColor,
}

/// TOML theme structure.
#[derive(Debug, Clone, Deserialize)]
struct TomlTheme {
    name: String,
    colors: TomlColors,
    /// Optional override for light/dark classification (auto-detected from bg if not specified)
    #[serde(default)]
    is_light: Option<bool>,
    /// Colors of code by scope, read by [`syntax_styles`].
    #[serde(default)]
    syntax: toml::Table,
}

impl TomlTheme {
    fn to_theme(&self, name: &'static str) -> Theme {
        let c = &self.colors;
        Theme {
            name,
            bg: c.bg.to_color("bg"),
            fg: c.fg.to_color("fg"),
            accented_bg: c.accented_bg.to_color("accented_bg"),
            accented_fg: c.accented_fg.to_color("accented_fg"),
            selected_bg: c.selected_bg.to_color("selected_bg"),
            selected_fg: c.selected_fg.to_color("selected_fg"),
            disabled: c.disabled.to_color("disabled"),
            success: c.success.to_color("success"),
            warning: c.warning.to_color("warning"),
            error: c.error.to_color("error"),
            is_light: self.is_light,
            syntax: syntax_styles(&self.syntax),
        }
    }
}

/// The `[syntax]` section: a color or `{ fg, bold, italic, underline }` per
/// scope. A value that is neither is left out with a warning, so one mistake
/// does not cost the theme.
fn syntax_styles(table: &toml::Table) -> SyntaxStyles {
    let mut styles = Vec::new();
    for (scope, value) in table {
        read_scope(scope, value, &mut styles);
    }
    SyntaxStyles::leak(styles)
}

fn read_scope(scope: &str, value: &toml::Value, styles: &mut Vec<(String, SyntaxStyle)>) {
    let mut style = SyntaxStyle {
        fg: None,
        modifiers: Modifier::empty(),
    };
    let table = match value {
        toml::Value::Table(table) if !table.contains_key("rgb") => table,
        color => {
            style.fg = syntax_color(scope, color);
            if style.fg.is_some() {
                styles.push((scope.to_string(), style));
            }
            return;
        }
    };
    let mut styled = false;
    for (key, value) in table {
        let modifier = match key.as_str() {
            "fg" => {
                style.fg = syntax_color(scope, value);
                styled |= style.fg.is_some();
                continue;
            }
            "bold" => Modifier::BOLD,
            "italic" => Modifier::ITALIC,
            "underline" => Modifier::UNDERLINED,
            // `function.builtin = …` without quotes is a table in TOML.
            _ => {
                read_scope(&format!("{scope}.{key}"), value, styles);
                continue;
            }
        };
        match value.as_bool() {
            Some(on) => {
                style.modifiers.set(modifier, on);
                styled = true;
            }
            None => log::warn!("theme syntax {scope}.{key} = {value} is not true or false"),
        }
    }
    if styled {
        styles.push((scope.to_string(), style));
    }
}

/// The color `value` gives `scope`; `None`, with a warning, when it is none.
fn syntax_color(scope: &str, value: &toml::Value) -> Option<Color> {
    let color = match value.clone().try_into() {
        Ok(TomlColor::Named(name)) => named_color(&name),
        Ok(TomlColor::Rgb { rgb: [r, g, b] }) => Some(Color::Rgb(r, g, b)),
        Err(_) => None,
    };
    if color.is_none() {
        log::warn!("theme syntax {scope} = {value} is not a color; ignored");
    }
    color
}

/// Load theme from TOML file.
///
/// Returns the parsed theme with a leaked static name string.
pub fn load_theme(path: &Path) -> Result<Theme> {
    let content = std::fs::read_to_string(path)?;
    let toml_theme: TomlTheme = toml::from_str(&content)?;

    // Leak the name string to get 'static lifetime
    let name: &'static str = Box::leak(toml_theme.name.clone().into_boxed_str());

    Ok(toml_theme.to_theme(name))
}

/// Load theme from TOML string with a static name.
pub fn load_theme_from_str(content: &str, name: &'static str) -> Result<Theme> {
    let toml_theme: TomlTheme = toml::from_str(content)?;

    Ok(toml_theme.to_theme(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(s: &str) -> Color {
        TomlColor::Named(s.to_string()).to_color("fg")
    }

    #[test]
    fn named_colors_are_case_insensitive() {
        assert_eq!(named("Reset"), Color::Reset);
        assert_eq!(named("reset"), Color::Reset);
        assert_eq!(named("RESET"), Color::Reset);
        assert_eq!(named("black"), Color::Black);
        assert_eq!(named("DARKGRAY"), Color::DarkGray);
        assert_eq!(named("LightBlue"), Color::LightBlue);
    }

    #[test]
    fn unknown_named_color_falls_back_to_white() {
        assert_eq!(named("chartreuse"), Color::White);
        assert_eq!(named("#12345"), Color::White);
        assert_eq!(named("#ggghhh"), Color::White);
        assert_eq!(named("#"), Color::White);
    }

    #[test]
    fn hex_colors_are_read() {
        assert_eq!(named("#1e90ff"), Color::Rgb(0x1e, 0x90, 0xff));
        assert_eq!(named("#1E90FF"), Color::Rgb(0x1e, 0x90, 0xff));
        assert_eq!(named("#fa0"), Color::Rgb(0xff, 0xaa, 0x00));
        let theme = load_theme_from_str(
            r##"
name = "hex"
[colors]
bg = "#000000"
fg = "#fff"
accented_bg = { rgb = [1, 2, 3] }
accented_fg = "White"
selected_bg = "#0078d7"
selected_fg = "Black"
disabled = "Gray"
success = "Green"
warning = "Yellow"
error = "Red"
"##,
            "hex",
        )
        .unwrap();
        assert_eq!(theme.bg, Color::Rgb(0, 0, 0));
        assert_eq!(theme.fg, Color::Rgb(255, 255, 255));
        assert_eq!(theme.selected_bg, Color::Rgb(0, 0x78, 0xd7));
    }

    #[test]
    fn the_syntax_section_is_read_and_its_mistakes_left_out() {
        let (builtin, _) = include_str!("../themes/dracula.toml")
            .split_once("[syntax]")
            .unwrap();
        let plain = load_theme_from_str(builtin, "plain").unwrap();
        assert_eq!(plain.syntax, SyntaxStyles::EMPTY);

        let theme = load_theme_from_str(
            &format!(
                r##"{builtin}
[syntax]
keyword = "#c792ea"
comment = {{ fg = "#697098", italic = true }}
string = {{ rgb = [1, 2, 3] }}
"variable.builtin" = {{ bold = true, underline = true }}
function.builtin = "Red"
number = "nonsense"
type = 5
operator = {{ fg = "Blue", bold = "yes", modifiers = ["bold"] }}
"##
            ),
            "syntax",
        )
        .unwrap();
        let style = |fg, modifiers| Some(SyntaxStyle { fg, modifiers });
        let none = Modifier::empty();
        let get = |scope| theme.syntax.get(scope);
        assert_eq!(
            get("keyword"),
            style(Some(Color::Rgb(0xc7, 0x92, 0xea)), none)
        );
        assert_eq!(
            get("comment"),
            style(Some(Color::Rgb(0x69, 0x70, 0x98)), Modifier::ITALIC)
        );
        assert_eq!(
            get("string.special"),
            style(Some(Color::Rgb(1, 2, 3)), none)
        );
        assert_eq!(
            get("variable.builtin"),
            style(None, Modifier::BOLD | Modifier::UNDERLINED)
        );
        assert_eq!(get("function.builtin"), style(Some(Color::Red), none));
        assert_eq!(get("operator"), style(Some(Color::Blue), none));
        for scope in ["function", "variable", "number", "type"] {
            assert_eq!(get(scope), None, "{scope}");
        }
    }
}
