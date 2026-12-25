//! Backups of unsaved changes made while termide runs, so that an end it
//! cannot see coming (`SIGKILL`, a power cut) loses a few seconds of typing
//! and not everything since the last save.
//!
//! They are the backups an end by a signal leaves (see
//! [`App::keep_unsaved_changes`]): files in the project's `buffers/`, named
//! by its layout, so the next start brings them back the same way. A file
//! that is saved drops its backup within a tick, or an end right after would
//! bring older text back over it, and so does a quit whose question about
//! unsaved changes was answered with yes.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use termide_layout::LayoutManager;
use termide_panel_editor::Editor;

use super::project_layout::save_layout_of;
use super::App;
use crate::PanelExt;

/// How long after the last key or click changes are backed up.
const AFTER_INPUT: Duration = Duration::from_secs(3);

/// How long they wait while the input goes on.
const AT_MOST: Duration = Duration::from_secs(30);

/// The largest buffer backed up while termide runs. Writing one happens
/// between two frames; a larger one is kept by the ends termide sees.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// What was backed up last.
#[derive(Default)]
pub(super) struct UnsavedBackups {
    /// Since when there have been changes not backed up.
    waiting: Option<Instant>,
    /// The changes of each open project then, see [`changes_in`].
    written: HashMap<PathBuf, u64>,
}

fn editors(layout: &mut LayoutManager) -> impl Iterator<Item = &mut Editor> {
    layout
        .iter_all_panels_mut()
        .filter_map(|panel| panel.as_editor_mut())
}

fn backed_up_while_running(editor: &Editor) -> bool {
    editor.buffer_is_modified() && editor.buffer().len_bytes() <= MAX_BYTES
}

/// A number that differs once there are other changes to back up in
/// `layout`; `None` when there are none.
fn changes_in(layout: &mut LayoutManager) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    let mut any = false;
    for (position, editor) in editors(layout).enumerate() {
        if backed_up_while_running(editor) {
            any = true;
            (position, editor.file_path(), editor.edit_version()).hash(&mut hasher);
        }
    }
    any.then(|| hasher.finish())
}

/// Drop the backups of the files in `layout` that have been saved since;
/// whether there were any, so that the layout is to be saved.
fn drop_saved(layout: &mut LayoutManager) -> bool {
    let mut any = false;
    for editor in editors(layout) {
        if editor.has_file_path()
            && !editor.buffer_is_modified()
            && editor.unsaved_buffer_file().is_some()
        {
            editor.set_unsaved_buffer_file(None);
            any = true;
        }
    }
    any
}

/// Name a backup for every change in `layout`; saving the layout writes them.
fn name_backups(layout: &mut LayoutManager) {
    for editor in editors(layout) {
        if backed_up_while_running(editor) {
            editor.ensure_unsaved_changes_backup();
        }
    }
}

/// Forget the backups of the files in `layout`, their changes being
/// discarded: the next save of the layout deletes them. Unnamed buffers stay,
/// as they do when termide quits.
pub(super) fn discard(layout: &mut LayoutManager) {
    for editor in editors(layout) {
        if editor.has_file_path() {
            editor.set_unsaved_buffer_file(None);
        }
    }
}

impl App {
    /// [`discard`] in every open project, for a quit.
    pub(super) fn discard_file_backups(&mut self) {
        discard(&mut self.layout_manager);
        for (_, parked) in self.open_projects.parked_mut() {
            discard(&mut parked.layout);
        }
    }

    /// Back up what has changed since the last time, once the input rests or
    /// has gone on for long enough. Polled on the tick.
    ///
    /// Not as `$EDITOR`: with no layout to name them, a backup left there
    /// would come up as an editor of its own in the project later.
    pub(super) fn back_up_unsaved_changes(&mut self) {
        if !self.persist_layout {
            return;
        }
        let backups = &mut self.unsaved_backups;
        let due = self.state.last_activity.elapsed() >= AFTER_INPUT
            || backups.waiting.is_some_and(|at| at.elapsed() >= AT_MOST);
        let mut waiting = false;
        let vacated = self.vacated_root.as_deref();
        let mut back_up = |root: &Path, layout: &mut LayoutManager| {
            if vacated == Some(root) {
                return;
            }
            let saved = drop_saved(layout);
            let changes =
                changes_in(layout).filter(|changes| backups.written.get(root) != Some(changes));
            waiting |= changes.is_some() && !due;
            let changes = changes.filter(|_| due);
            if !saved && changes.is_none() {
                return;
            }
            if let Some(changes) = changes {
                name_backups(layout);
                backups.written.insert(root.to_path_buf(), changes);
            }
            if let Err(e) = save_layout_of(root, layout) {
                log::error!("Failed to back up the unsaved changes in {root:?}: {e:#}");
            }
        };
        back_up(&self.project_root, &mut self.layout_manager);
        for (root, parked) in self.open_projects.parked_mut() {
            back_up(root, &mut parked.layout);
        }
        backups.waiting = waiting.then(|| backups.waiting.unwrap_or_else(Instant::now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termide_panel_editor::EditorConfig;

    fn layout_with(editor: Editor) -> LayoutManager {
        let mut layout = LayoutManager::new();
        layout.add_panel(Box::new(editor), &termide_config::Config::default(), 80);
        layout
    }

    fn editor(layout: &mut LayoutManager) -> &mut Editor {
        editors(layout).next().unwrap()
    }

    #[test]
    fn a_files_changes_are_backed_up_until_it_is_saved_or_they_are_discarded() {
        use crate::LayoutPersistence;

        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "disk\n").unwrap();
        let mut layout =
            layout_with(Editor::open_file_with_config(file, EditorConfig::default()).unwrap());
        assert_eq!(changes_in(&mut layout), None);

        editor(&mut layout).insert_text("typed ").unwrap();
        let first = changes_in(&mut layout);
        assert!(first.is_some());
        name_backups(&mut layout);
        layout.to_state(&state);
        let name = editor(&mut layout)
            .unsaved_buffer_file()
            .unwrap()
            .to_string();
        let backup = || termide_project::load_unsaved_buffer(&state, &name).unwrap();
        assert_eq!(backup(), "typed disk\n");
        assert_eq!(changes_in(&mut layout), first, "nothing new to write");
        assert!(!drop_saved(&mut layout));

        editor(&mut layout).insert_text("more ").unwrap();
        assert_ne!(changes_in(&mut layout), first);
        layout.to_state(&state);
        assert_eq!(backup(), "more typed disk\n");

        editor(&mut layout).save().unwrap();
        assert_eq!(changes_in(&mut layout), None);
        assert!(drop_saved(&mut layout));
        assert!(!drop_saved(&mut layout));

        // "Quit anyway" throws them away.
        editor(&mut layout).insert_text("last ").unwrap();
        name_backups(&mut layout);
        discard(&mut layout);
        assert_eq!(editor(&mut layout).unsaved_buffer_file(), None);
    }

    #[test]
    fn an_unnamed_buffer_keeps_its_backup_through_a_quit() {
        let mut layout = layout_with(Editor::with_config(EditorConfig::default()));
        editor(&mut layout).insert_text("a note").unwrap();
        name_backups(&mut layout);
        discard(&mut layout);
        assert!(editor(&mut layout).unsaved_buffer_file().is_some());
    }
}
