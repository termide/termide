//! Writing settings into the file the user has, not over it.
//!
//! [`edit`] changes only the settings that differ from what the file says:
//! comments, order, spelling and keys termide does not know stay. What it
//! gives is used only when it reads the same as a file written anew would.

use std::ops::Range;

use toml::Value;
use toml_edit::{Array, Document, DocumentMut, InlineTable, Item, Table, TableLike};

/// What the file is compared with, each a whole config or a part of it at
/// the same path.
#[derive(Clone, Copy)]
struct Sides<'a> {
    /// The file with its old spellings translated, `None` where it has none
    /// of its own for a key: that key is one of them.
    file: Option<&'a Value>,
    /// The settings the file amounts to.
    before: Option<&'a Value>,
    /// The settings to save.
    actual: Option<&'a Value>,
    /// Those of them the file must hold.
    diff: Option<&'a Value>,
}

impl<'a> Sides<'a> {
    fn at(self, key: &str) -> Self {
        let get = |side: Option<&'a Value>| side.and_then(|v| v.get(key));
        Self {
            file: get(self.file),
            before: get(self.before),
            actual: get(self.actual),
            diff: get(self.diff),
        }
    }

    /// The file's own text says what is to be saved.
    fn unchanged(self) -> bool {
        self.file.is_some() && self.before == self.actual
    }

    /// A table to look into, rather than to write or remove as a whole.
    fn descends(self) -> bool {
        self.file.is_some() && (self.actual.is_some() || self.before.is_none())
    }
}

/// `text` edited to hold `diff`, or `None` when it does not parse. `file` is
/// `text` with its old spellings translated, `before` the settings it
/// amounts to and `actual` the ones to save.
pub(crate) fn edit(
    text: &str,
    file: &Value,
    before: &Value,
    actual: &Value,
    diff: &Value,
) -> Option<String> {
    let sides = Sides {
        file: Some(file),
        before: Some(before),
        actual: Some(actual),
        diff: Some(diff),
    };
    // Removed line by line: the parser counts the comments above a key as
    // part of it, and they are as likely about the lines that stay.
    let parsed = Document::parse(text).ok()?;
    let mut gone = Vec::new();
    find_gone(parsed.as_table(), sides, &mut gone);
    let kept = without_lines(text, gone);

    let mut doc: DocumentMut = kept.parse().ok()?;
    write(doc.as_table_mut(), sides);
    Some(with_line_ends_of(text, doc.to_string()))
}

/// `edited` with the line ends of `text`: the parser gives every line a
/// plain one.
pub(crate) fn with_line_ends_of(text: &str, edited: String) -> String {
    if text.contains("\r\n") {
        edited.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        edited
    }
}

/// Collect the places of what `table` holds and is not to be saved.
fn find_gone(table: &Table, sides: Sides, gone: &mut Vec<Range<usize>>) {
    for (key, item) in table.iter() {
        let at = sides.at(key);
        match item {
            Item::Table(inner) if at.descends() => find_gone(inner, at, gone),
            _ if at.unchanged() || (at.diff.is_some() && !item.is_table_like()) => {}
            _ => places(table, key, item, gone),
        }
    }
}

/// The places of `key` of `table` and all under it.
pub(crate) fn places(table: &Table, key: &str, item: &Item, gone: &mut Vec<Range<usize>>) {
    match item {
        Item::Table(inner) => {
            // A dotted table (`a.b = 1`) or one only implied has no header.
            if !inner.is_dotted() && !inner.is_implicit() {
                gone.extend(inner.span());
            }
            for (key, item) in inner.iter() {
                places(inner, key, item, gone);
            }
        }
        Item::ArrayOfTables(tables) => {
            for inner in tables.iter() {
                gone.extend(inner.span());
                for (key, item) in inner.iter() {
                    places(inner, key, item, gone);
                }
            }
        }
        _ => {
            let key = table.key(key).and_then(toml_edit::Key::span);
            if let (Some(key), Some(value)) = (key, item.span()) {
                gone.push(key.start..value.end);
            }
        }
    }
}

/// `text` without the lines `gone` touches.
pub(crate) fn without_lines(text: &str, gone: Vec<Range<usize>>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let end = start + line.len();
        if !gone.iter().any(|g| g.start < end && g.end > start) {
            out.push_str(line);
        }
        start = end;
    }
    out
}

/// Write into `table` what is to be saved and the file does not say.
fn write(table: &mut dyn TableLike, sides: Sides) {
    let Some(diff) = sides.diff.and_then(Value::as_table) else {
        return;
    };
    for (key, value) in diff {
        let at = sides.at(key);
        match table.get_mut(key) {
            Some(Item::Table(inner)) if value.is_table() => write(inner, at),
            Some(_) if at.unchanged() => {}
            Some(Item::Value(old)) if !value.is_table() => {
                // The comment after it on the line stays.
                let decor = old.decor().clone();
                *old = to_value(value);
                *old.decor_mut() = decor;
            }
            Some(item) => *item = to_item(value),
            // A default the config filled in, not a setting to add.
            None if at.file.is_none() && at.before.is_some() && at.before == at.actual => {}
            None => {
                table.insert(key, to_item(value));
            }
        }
    }
}

fn to_item(value: &Value) -> Item {
    let Value::Table(entries) = value else {
        return Item::Value(to_value(value));
    };
    let mut table = Table::new();
    // Only a header without settings of its own is left out.
    table.set_implicit(!entries.is_empty());
    for (key, value) in entries {
        table.insert(key, to_item(value));
    }
    Item::Table(table)
}

fn to_value(value: &Value) -> toml_edit::Value {
    match value {
        Value::String(s) => s.as_str().into(),
        Value::Integer(n) => (*n).into(),
        Value::Float(n) => (*n).into(),
        Value::Boolean(b) => (*b).into(),
        Value::Datetime(d) => (*d).into(),
        Value::Array(items) => items.iter().map(to_value).collect::<Array>().into(),
        Value::Table(entries) => entries
            .iter()
            .map(|(key, value)| (key.as_str(), to_value(value)))
            .collect::<InlineTable>()
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use crate::Config;

    fn defaults() -> Config {
        let mut config = Config::default();
        config.normalize();
        config
    }

    /// `text` after `change` is made to its settings and saved over it.
    fn saved(text: &str, change: impl FnOnce(&mut Config)) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).unwrap();
        let mut config = Config::load_from(&path).unwrap();
        change(&mut config);
        config.save_to(&path, &defaults()).unwrap();
        let reloaded = Config::load_from(&path).unwrap();
        assert!(!reloaded.differs_from(&config), "another config is saved");
        std::fs::read_to_string(&path).unwrap()
    }

    const FILE: &str = "\
# My settings, kept in dotfiles.

[editor] # the editor
# Wide enough for me.
tab_size = 8   # not 4
future_option = \"kept\"

# Dark at night.
[general]
theme = 'dracula'
language = \"en\" # the default, on purpose

# The one at work.
[ai.connections.work]
# Its model.
model = \"m\"
";

    #[test]
    fn nothing_changed_leaves_the_file_as_it_is() {
        assert_eq!(saved(FILE, |_| {}), FILE);
        let comments = "# only\n# comments\n";
        assert_eq!(saved(comments, |_| {}), comments);
    }

    #[test]
    fn a_changed_setting_is_all_that_changes() {
        assert_eq!(
            saved(FILE, |c| c.editor.tab_size = 2),
            FILE.replace("tab_size = 8 ", "tab_size = 2 ")
        );
        assert_eq!(
            saved(FILE, |c| c.general.theme = "nord".into()),
            FILE.replace("'dracula'", "\"nord\"")
        );
    }

    /// Back to its default a setting goes, and only its own line.
    #[test]
    fn a_setting_back_at_its_default_leaves_the_comments() {
        assert_eq!(
            saved(FILE, |c| c.editor.tab_size = defaults().editor.tab_size),
            FILE.replace("tab_size = 8   # not 4\n", "")
        );
        let first = "# About the whole file.\n[general]\ntheme = \"nord\"\n";
        assert_eq!(
            saved(first, |c| *c = defaults()),
            "# About the whole file.\n[general]\n"
        );
    }

    #[test]
    fn a_removed_entry_goes_with_its_table() {
        let text = format!("{FILE}\n# Another.\n[ai.connections.home]\nmodel = \"h\"\n");
        let after = saved(&text, |c| {
            c.ai.connections.remove("work");
        });
        assert!(!after.contains("connections.work"), "{after}");
        assert!(
            after.ends_with("# Another.\n[ai.connections.home]\nmodel = \"h\"\n"),
            "{after}"
        );
        assert!(after.contains("# The one at work.\n"), "{after}");
    }

    #[test]
    fn a_new_setting_joins_its_table_or_gets_one() {
        let after = saved(FILE, |c| {
            c.editor.word_wrap = !c.editor.word_wrap;
            c.lsp.servers.remove("rust");
        });
        let wrap = format!("word_wrap = {}\n", !defaults().editor.word_wrap);
        assert!(
            after.contains(&format!("future_option = \"kept\"\n{wrap}")),
            "{after}"
        );
        assert!(after.contains("[lsp.servers]\nrust = false\n"), "{after}");
        for line in FILE.lines() {
            assert!(after.contains(line), "{line} is gone:\n{after}");
        }
        // And back again.
        let back = saved(&after, |c| {
            let rust = defaults().lsp.servers["rust"].clone();
            c.lsp.servers.insert("rust".into(), rust);
        });
        assert!(!back.contains("rust"), "{back}");
    }

    /// Dotted keys and inline tables are the same settings.
    #[test]
    fn other_spellings_of_a_table_are_edited_too() {
        let text = "# top\neditor.tab_size = 8 # dotted\nlsp = { servers = { zig = { command = \"zls\" } } }\n";
        assert_eq!(saved(text, |_| {}), text);
        assert_eq!(
            saved(text, |c| c.editor.tab_size = 2),
            text.replace("= 8", "= 2")
        );
        let after = saved(text, |c| {
            c.lsp.servers.remove("zig");
        });
        assert!(after.starts_with("# top\neditor.tab_size = 8 # dotted\n"));
        assert!(!after.contains("zig"), "{after}");
    }

    /// An old spelling is replaced by the new one, not left beside it.
    #[test]
    fn an_old_spelling_is_translated() {
        let text = "# mine\n[ai]\n# a single endpoint\nmodel = \"qwen\"\nautofold = false\n";
        let after = saved(text, |_| {});
        assert!(after.starts_with("# mine\n[ai]\n"), "{after}");
        assert!(after.contains("# a single endpoint\n"), "{after}");
        assert!(!after.contains("autofold"), "{after}");
        assert!(
            after.contains("[ai.connections.default]\nmodel = \"qwen\""),
            "{after}"
        );
    }

    /// Lines end as the file has them.
    #[test]
    fn crlf_lines_survive() {
        let text = FILE.replace('\n', "\r\n");
        assert_eq!(
            saved(&text, |c| c.editor.tab_size = 2),
            text.replace("tab_size = 8 ", "tab_size = 2 ")
        );
    }
}
