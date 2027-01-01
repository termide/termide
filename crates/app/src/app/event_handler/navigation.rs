//! Panel navigation, focus, paste, and cursor-position event handlers.

use anyhow::Result;

use crate::app::App;
use crate::PanelExt;
use termide_core::PanelCommand;

impl App {
    /// Handle bracketed paste event - paste text directly to active panel.
    /// An open menu or submenu takes the keys from the panel beneath, so it
    /// takes the paste too: dropped, as it has no field to put it in.
    pub fn handle_paste_event(&mut self, text: String) -> Result<()> {
        if self.state.is_menu_open() || self.any_menu_dropdown_open() {
            return Ok(());
        }
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            panel.handle_command(PanelCommand::PasteText { text });
        }
        Ok(())
    }

    /// Move the editor cursor to a 0-based line/column (status-bar Pos modal).
    pub(in crate::app) fn event_goto_position(&mut self, line: usize, column: usize) {
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                editor.goto_position(line, column);
            }
        }
    }

    /// Follow a link clicked in any panel, inside termide: an `http(s)`
    /// address fetched into a viewer (an `ftp://` one in the browser, as the
    /// viewer cannot fetch it); a file server's address in a file manager; a
    /// local path as Open… opens one — an image in
    /// the image preview. [`Self::event_open_link_external`] is the outside twin.
    pub(super) fn event_open_link(&mut self, link: termide_core::LinkTarget) -> Result<()> {
        use termide_core::LinkTarget;
        match link {
            LinkTarget::Url(url) => {
                if url.starts_with("http://") || url.starts_with("https://") {
                    self.start_url_fetch(url);
                } else {
                    self.open_external_detached(&url);
                }
            }
            LinkTarget::Remote(url) => {
                let mut fm = termide_panel_file_manager::FileManager::new();
                if let Err(e) = fm.follow_url(&url) {
                    self.show_error_modal(e.to_string());
                    return Ok(());
                }
                self.add_panel(Box::new(fm));
                self.auto_save_layout();
            }
            LinkTarget::Path(path) => {
                if !path.exists() {
                    self.show_error_modal(
                        termide_i18n::t().nav_no_such_path_fmt(&path.display().to_string()),
                    );
                    return Ok(());
                }
                self.open_local_path(path)?;
            }
        }
        Ok(())
    }

    /// Open a link outside termide: a web address in the browser, a file
    /// server's address in the system's handler, a local path in its system
    /// application.
    pub(super) fn event_open_link_external(
        &mut self,
        link: termide_core::LinkTarget,
    ) -> Result<()> {
        use termide_core::LinkTarget;
        match link {
            LinkTarget::Url(url) | LinkTarget::Remote(url) => self.open_external_detached(&url),
            LinkTarget::Path(path) => {
                if !path.exists() {
                    self.show_error_modal(
                        termide_i18n::t().nav_no_such_path_fmt(&path.display().to_string()),
                    );
                    return Ok(());
                }
                self.open_external_detached(&path.to_string_lossy());
            }
        }
        Ok(())
    }
}
