//! The find bar (`search` key, `Ctrl+F`): it filters the commit list down to
//! the commits whose message, author, hash or — with its files toggle — the
//! paths they change hold the query. The search runs in `git log` as the
//! rows do, and is read as far as the view needs.
//!
//! As in the file manager's find bar, the keys go either to the bar's input
//! or to the commit list under it: `Enter` and `Tab` move to the list, `Tab`
//! and the search key back to the input, `Esc` closes the bar and shows the
//! whole history again on the commit that was selected.

use crossterm::event::{KeyCode, KeyEvent};
use termide_core::{CommandResult, KeyChord, PanelCommand, PanelEvent};
use termide_git::LogSearch;
use termide_modal::{FindBar, FindBarAction, FindBarBtn, FindBarConfig, FindField};

use crate::{GitLogPanel, Section};

impl GitLogPanel {
    /// Open the find bar, or move the keys back into its input.
    pub(crate) fn open_find(&mut self) {
        if self.find_bar.is_none() {
            let mut bar = FindBar::new(FindBarConfig {
                fields: vec![FindField::Find],
                buttons: vec![FindBarBtn::Case, FindBarBtn::Regex, FindBarBtn::Files],
            });
            bar.focus_first();
            self.find_bar = Some(bar);
        }
        self.find_input = true;
        self.current_section = Section::Commits;
        self.repo_dropdown_open = false;
        self.branch_dropdown_open = false;
    }

    /// Close the find bar: the whole history comes back, on the commit that
    /// was selected among the found ones.
    pub(crate) fn close_find(&mut self) {
        self.find_bar = None;
        self.find_input = false;
        self.set_search(None);
    }

    /// Show the commits `search` finds, or the whole history (`None`).
    fn set_search(&mut self, search: Option<LogSearch>) {
        if search == self.search {
            return;
        }
        // Leaving a search, the history opens where the user was.
        let seek = match (&self.search, &search) {
            (Some(_), None) => self
                .selected_commit()
                .filter(|c| !c.hash.is_empty())
                .map(|c| c.hash.clone()),
            _ => None,
        };
        self.search = search;
        self.restart_log();
        self.seek = seek;
    }

    /// Search for what the bar holds now. A pattern that does not compile
    /// yet (`(` on the way to `(a|b)`) leaves the last results up.
    fn rerun_search(&mut self) {
        let Some(bar) = self.find_bar.as_ref() else {
            return;
        };
        let query = bar.find_text();
        if query.is_empty() {
            self.set_search(None);
            return;
        }
        if let Some(search) = LogSearch::new(
            query,
            bar.use_regex(),
            bar.case_sensitive(),
            bar.files_mode(),
        ) {
            self.set_search(Some(search));
        }
    }

    /// The find bar's part of a key: `None` leaves it to the commit list.
    pub(crate) fn find_key(&mut self, chord: KeyChord) -> Option<Vec<PanelEvent>> {
        let shortcut = chord.canonical;
        let dropdown = self.repo_dropdown_open || self.branch_dropdown_open;
        let is_search = self.hotkeys.matches("search", &shortcut);
        if self.find_bar.is_none() || dropdown {
            if is_search && !dropdown {
                self.open_find();
                return Some(vec![PanelEvent::NeedsRedraw]);
            }
            return None;
        }
        if self.find_input {
            // The query is typed: the bar takes the raw key.
            return Some(self.find_input_key(chord.raw));
        }
        if is_search || matches!(shortcut.code, KeyCode::Tab | KeyCode::BackTab) {
            self.find_input = true;
            return Some(vec![PanelEvent::NeedsRedraw]);
        }
        if shortcut.code == KeyCode::Esc {
            self.close_find();
            return Some(vec![PanelEvent::NeedsRedraw]);
        }
        None
    }

    fn find_input_key(&mut self, key: KeyEvent) -> Vec<PanelEvent> {
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            self.find_input = false;
            return vec![PanelEvent::NeedsRedraw];
        }
        let Some(bar) = self.find_bar.as_mut() else {
            return vec![];
        };
        match bar.handle_key(key) {
            Some(action) => self.find_action(action),
            None => vec![PanelEvent::NeedsRedraw],
        }
    }

    /// Act on what the bar asked for, by key or by mouse.
    pub(crate) fn find_action(&mut self, action: FindBarAction) -> Vec<PanelEvent> {
        match action {
            FindBarAction::QueryChanged => self.rerun_search(),
            FindBarAction::Refresh => self.refresh(),
            FindBarAction::Submit | FindBarAction::Next => self.find_input = false,
            FindBarAction::Close => self.close_find(),
            _ => {}
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// While the bar's input holds the keys, the clipboard commands — routed
    /// to the panel before the bar sees `Ctrl+C/X/V` — and a terminal paste
    /// edit its field instead of copying the selected commit's hash.
    pub(crate) fn find_clipboard(&mut self, cmd: &PanelCommand<'_>) -> Option<CommandResult> {
        if !self.find_input {
            return None;
        }
        let bar = self.find_bar.as_mut()?;
        let action = match cmd {
            PanelCommand::Copy => {
                bar.copy_selection();
                None
            }
            PanelCommand::Cut => bar.cut_selection(),
            PanelCommand::Paste => bar.paste_clipboard(),
            PanelCommand::PasteText { text } => bar.paste(text),
            _ => return None,
        };
        if let Some(action) = action {
            self.find_action(action);
            self.sync_find_status();
        }
        Some(CommandResult::Handled(true))
    }

    /// The bar's status: how many commits the search found, and while it
    /// still reads, how far into the history it got.
    pub(crate) fn sync_find_status(&mut self) {
        let status = self.search.as_ref().map(|_| {
            let t = termide_i18n::t();
            match self.total_commits {
                Some(total) if self.has_more() => {
                    t.git_log_search_progress_fmt(self.loaded_commits, self.scanned, total)
                }
                _ => t.git_log_search_found_fmt(self.loaded_commits),
            }
        });
        if let Some(bar) = self.find_bar.as_mut() {
            bar.set_info_text(status);
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use termide_config::Config;
    use termide_core::{KeyChord, Panel};

    use crate::refresh::tests::{idle, panel, repo, settle};
    use crate::GitLogPanel;

    fn press(panel: &mut GitLogPanel, code: KeyCode, modifiers: KeyModifiers) {
        panel.handle_key(KeyChord::identity(KeyEvent::new(code, modifiers)));
    }

    fn type_text(panel: &mut GitLogPanel, text: &str) {
        for c in text.chars() {
            press(panel, KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    fn messages(panel: &GitLogPanel) -> Vec<String> {
        panel.commits.iter().map(|c| c.message.clone()).collect()
    }

    /// A panel on a repository of `n` commits, "commit 0" the oldest, with
    /// the default keys, settled on its first rows.
    fn ready(n: usize) -> (tempfile::TempDir, GitLogPanel) {
        let dir = repo(n);
        let mut panel = panel(dir.path());
        let mut config = Config::default();
        config.normalize();
        panel.hotkeys = crate::build_git_log_hotkey_table(&config);
        settle(&mut panel, |p| idle(p) && p.log.is_some());
        (dir, panel)
    }

    #[test]
    fn typing_in_the_find_bar_filters_the_commits() {
        let (_dir, mut panel) = ready(30);
        press(&mut panel, KeyCode::Char('f'), KeyModifiers::CONTROL);
        assert!(panel.find_bar.is_some());
        type_text(&mut panel, "commit 2");
        settle(&mut panel, |p| idle(p) && !p.has_more());
        let mut expected = vec!["commit 2".to_string()];
        expected.extend((20..30).rev().map(|i| format!("commit {i}")));
        expected.sort();
        let mut found = messages(&panel);
        found.sort();
        assert_eq!(found, expected);
        assert!(panel.commits.iter().all(|c| c.graph.is_none()));
    }

    #[test]
    fn closing_the_bar_shows_the_history_on_the_commit_found() {
        let (_dir, mut panel) = ready(1200);
        press(&mut panel, KeyCode::Char('f'), KeyModifiers::CONTROL);
        // "commit 3" is the third oldest, far below the first page.
        type_text(&mut panel, "commit 3");
        settle(&mut panel, |p| idle(p) && !p.has_more());
        // Enter moves to the list, where the arrows walk the found commits.
        press(&mut panel, KeyCode::Enter, KeyModifiers::NONE);
        assert!(!panel.find_input);
        press(&mut panel, KeyCode::End, KeyModifiers::NONE);
        assert_eq!(panel.selected_commit().unwrap().message, "commit 3");
        assert!(panel.find_bar.is_some(), "End did not close the bar");

        press(&mut panel, KeyCode::Esc, KeyModifiers::NONE);
        assert!(panel.find_bar.is_none());
        settle(&mut panel, |p| idle(p) && p.seek.is_none());
        assert_eq!(panel.selected_commit().unwrap().message, "commit 3");
        assert_eq!(panel.cursor.selected, 1196);
        assert!(panel.commits[0].graph.is_some(), "the graph is back");
    }

    #[test]
    fn tab_moves_between_the_bar_and_the_list_and_an_empty_query_shows_all() {
        let (_dir, mut panel) = ready(30);
        press(&mut panel, KeyCode::Char('f'), KeyModifiers::CONTROL);
        type_text(&mut panel, "commit 1");
        settle(&mut panel, |p| idle(p) && !p.has_more());
        assert_eq!(panel.commits.len(), 11);

        press(&mut panel, KeyCode::Tab, KeyModifiers::NONE);
        assert!(!panel.find_input);
        // In the list, letters are shortcuts, not typed into the query.
        press(&mut panel, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(panel.cursor.selected, 1);
        press(&mut panel, KeyCode::Tab, KeyModifiers::NONE);
        assert!(panel.find_input);

        for _ in "commit 1".chars() {
            press(&mut panel, KeyCode::Backspace, KeyModifiers::NONE);
        }
        assert!(panel.search.is_none());
        settle(&mut panel, |p| idle(p) && p.seek.is_none());
        assert_eq!(panel.commits.len(), 30);
        assert!(panel.find_bar.is_some(), "the bar stays open");
    }

    #[test]
    fn the_bar_tells_how_many_it_found() {
        let (_dir, mut panel) = ready(30);
        settle(&mut panel, |p| p.total_commits.is_some());
        press(&mut panel, KeyCode::Char('f'), KeyModifiers::CONTROL);
        type_text(&mut panel, "commit 2");
        settle(&mut panel, |p| idle(p) && !p.has_more());
        panel.sync_find_status();
        let bar = panel.find_bar.as_ref().unwrap();
        assert_eq!(bar.info_text(), Some("11 found"));
        assert_eq!(
            panel.total_commits,
            Some(30),
            "the count outlives the search"
        );
    }
}
