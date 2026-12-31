use super::*;
use tempfile::TempDir;
use termide_core::{CommandResult, Panel, PanelCommand};
use termide_test_support::wait_until;

/// How long a listing worker gets before a test gives up on it.
const WORKER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

fn create_file_manager_in_temp() -> (FileManager, TempDir) {
    let temp_dir = TempDir::new().unwrap();
    let fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    (fm, temp_dir)
}

/// The temp directory as the panel reports it.
///
/// `FileManager` canonicalizes the path it is given, and on macOS the
/// temp directory lives under `/var`, a symlink to `/private/var`. Compare
/// against the raw `TempDir::path()` and the assertion fails there while
/// passing on Linux, where `/tmp` is a real directory.
fn canonical_temp_path(temp_dir: &TempDir) -> std::path::PathBuf {
    dunce::canonicalize(temp_dir.path()).unwrap()
}

/// The row shown while a directory is still being listed stands for no
/// file: Enter, F3, F4 and Shift+Enter must not open it, and selection
/// and batch operations must not pick it up.
/// The unknown-key question names host, key type and fingerprint and
/// answers through `PendingAction::HostKey`; an answer for a key this
/// panel is not waiting on is left for another panel.
#[test]
fn an_unknown_host_key_is_put_to_the_user() {
    let temp_dir = TempDir::new().unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    let key = termide_vfs::HostKey {
        host: "example.com".to_string(),
        port: 2222,
        user: "u".to_string(),
        known_as: "[example.com]:2222".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: "SHA256:Zm9vYmFy".to_string(),
        openssh: String::new(),
    };
    fm.request_host_key_decision("sftp://example.com:2222/".to_string(), key);

    let (action, modal) = fm.modal_request.take().expect("a question");
    match action {
        PendingAction::HostKey { url, fingerprint } => {
            assert_eq!(url, "sftp://example.com:2222/");
            assert_eq!(fingerprint, "SHA256:Zm9vYmFy");
        }
        other => panic!("unexpected action {other:?}"),
    }
    let ActiveModal::InfoAction(modal) = modal else {
        panic!("an info modal with buttons");
    };
    let text = modal.message_text();
    for part in ["[example.com]:2222", "ssh-ed25519", "SHA256:Zm9vYmFy"] {
        assert!(text.contains(part), "{part} missing from {text}");
    }

    assert!(!fm.answer_host_key(
        "sftp://example.com:2222/",
        "SHA256:Zm9vYmFy",
        HostKeyAnswer::Remember
    ));
}

#[test]
fn the_listing_placeholder_is_no_file() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::create_dir(temp_dir.path().join("sub")).unwrap();
    std::fs::write(temp_dir.path().join("sub/a.txt"), "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    // The listing is read on a worker thread; apply it as `tick()` would.
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let sub = fm.find_entry_index("sub").unwrap();
    // Expanding lists on a worker thread too, and nothing applies that
    // listing here, so the placeholder stays.
    fm.expand_dir(sub);
    let placeholder = sub + 1;
    assert!(
        fm.tree_entry_at(placeholder)
            .is_some_and(|te| te.is_loading),
        "the listing is still pending"
    );

    fm.selected = placeholder;
    assert!(fm.enter().is_none());
    assert!(fm.edit_file().is_none());
    assert!(fm.view_file().is_none());
    assert!(fm.open_external().is_none());
    assert!(fm.get_selected_paths().is_empty());

    fm.select_all();
    assert!(!fm.selection.items.contains(&placeholder));
    assert!(fm
        .get_selected_paths()
        .iter()
        .all(|p| !p.ends_with("__loading__")));
}

/// The status bar is drawn every frame; what it shows of the file under
/// the cursor is read from the file system once, and again only with
/// the next listing.
#[test]
fn the_status_bar_reads_a_file_once_per_listing() {
    let temp_dir = TempDir::new().unwrap();
    let file = temp_dir.path().join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("a.txt").unwrap();
    let size = || {
        // A loaded machine may take longer than drawing waits.
        wait_until(WORKER_WAIT, "the file is read", || {
            fm.poll_local_info();
            fm.get_current_file_info().unwrap().mode != "…"
        });
        fm.get_current_file_info().unwrap().size
    };
    let first = size();

    std::fs::write(&file, "x".repeat(4096)).unwrap();
    assert_eq!(size(), first, "read again before the listing was");

    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("a.txt").unwrap();
    wait_until(WORKER_WAIT, "the file is read again", || {
        fm.poll_local_info();
        fm.get_current_file_info().unwrap().mode != "…"
    });
    assert_ne!(fm.get_current_file_info().unwrap().size, first);
}

/// A folder on a mount that does not answer holds neither the frame nor its
/// info window, and what it answers at last is not shown for another file.
#[test]
fn a_folder_that_does_not_answer_holds_nothing() {
    use file_info::{LocalInfoMemo, LocalRead};

    let temp_dir = TempDir::new().unwrap();
    std::fs::create_dir(temp_dir.path().join("hung")).unwrap();
    std::fs::write(temp_dir.path().join("a.txt"), "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("hung").unwrap();
    let path = fm.tree_entry_at(fm.selected).unwrap().full_path.clone();
    let (tx, answer) = std::sync::mpsc::channel();
    *fm.local_info_memo.borrow_mut() = Some(LocalInfoMemo {
        path,
        read: LocalRead::Pending {
            answer,
            outdated: false,
        },
    });

    let info = fm.get_current_file_info().unwrap();
    assert_eq!((info.name.as_str(), info.mode.as_str()), ("hung", "…"));
    assert!(info.target_is_dir);
    fm.show_file_info();
    assert!(matches!(
        fm.modal_request.take(),
        Some((_, ActiveModal::Info(_)))
    ));
    // A listing read again waits for the same answer, not for another.
    fm.forget_file_info_memo();
    assert!(!fm.poll_local_info());
    assert_eq!(fm.get_current_file_info().unwrap().mode, "…");

    fm.selected = fm.find_entry_index("a.txt").unwrap();
    assert_eq!(fm.get_current_file_info().unwrap().name, "a.txt");
    assert!(tx.send(None).is_err(), "nobody waits for the folder now");
}

fn wait_for_local_listing(fm: &mut FileManager) {
    wait_until(WORKER_WAIT, "the listing arrives", || {
        fm.check_async_reload()
    });
}

fn wait_for_vfs(fm: &mut FileManager) {
    wait_until(WORKER_WAIT, "the VFS answers", || {
        !fm.vfs.has_pending_operation() || {
            fm.on_tick();
            false
        }
    });
}

fn names(fm: &FileManager) -> Vec<String> {
    (0..fm.visible_count())
        .filter_map(|i| fm.entry_at(i).map(|e| e.name.clone()))
        .collect()
}

/// A symlink in the selection keeps the copy on the text path: the file
/// flavor resolves to the real path, so publishing it would deliver the
/// target under the target's name. A plain selection takes the flavor.
#[cfg(unix)]
#[test]
fn a_selected_symlink_keeps_the_copy_as_text() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join("real.txt"), "x").unwrap();
    std::fs::write(temp_dir.path().join("plain.txt"), "y").unwrap();
    std::os::unix::fs::symlink(
        temp_dir.path().join("real.txt"),
        temp_dir.path().join("link.txt"),
    )
    .unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    // Cursor on a plain file: no link in play, the flavor is taken.
    fm.selected = fm.find_entry_index("plain.txt").unwrap();
    assert!(!fm.selection_has_symlink());

    // Cursor on the link: the panel sees it as a link, not its target.
    fm.selected = fm.find_entry_index("link.txt").unwrap();
    assert!(fm.selection_has_symlink(), "the cursor sits on a symlink");

    // A multi-selection holding the link reports it too.
    fm.clear_selection();
    fm.selection
        .select(fm.find_entry_index("plain.txt").unwrap());
    fm.selection
        .select(fm.find_entry_index("link.txt").unwrap());
    assert!(fm.selection_has_symlink());

    // Without the link, the multi-selection takes the flavor.
    fm.clear_selection();
    fm.selection
        .select(fm.find_entry_index("plain.txt").unwrap());
    fm.selection
        .select(fm.find_entry_index("real.txt").unwrap());
    assert!(!fm.selection_has_symlink());
}

/// `Cmd+V` reaches the panel as a bracketed paste, not as `Paste`: the
/// terminal emulator answers the key and types the clipboard's text. When
/// that text names real files the panel must offer the copy, and say
/// which files — the count alone left the confirmation nameless.
#[test]
fn a_pasted_path_copies_the_file_and_names_it() {
    let temp_dir = TempDir::new().unwrap();
    let dir = canonical_temp_path(&temp_dir);
    std::fs::write(dir.join("report.pdf"), "x").unwrap();

    let mut fm = FileManager::new_with_path(dir.clone());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    let pasted = dir.join("report.pdf").display().to_string();
    let result = fm.handle_command(PanelCommand::PasteText {
        text: pasted.clone(),
    });
    assert!(
        matches!(result, CommandResult::Handled(true)),
        "a pasted path must be taken as a file paste"
    );

    let (action, modal) = fm.modal_request.take().expect("a confirmation");
    match action {
        PendingAction::CopyPath {
            sources,
            target_directory,
            ..
        } => {
            assert_eq!(sources, [dir.join("report.pdf")]);
            assert_eq!(target_directory, Some(dir.clone()));
        }
        other => panic!("expected a copy, got {other:?}"),
    }

    let message = match modal {
        ActiveModal::Confirm(m) => m.message().to_string(),
        other => panic!("expected a confirmation, got {other:?}"),
    };
    assert!(
        message.contains("report.pdf"),
        "the confirmation must name the file, got {message:?}"
    );
}

/// Prose pasted into the panel is not a file: the key falls through
/// untouched, so it stays available to whatever handles keys next.
#[test]
fn pasted_prose_is_not_taken_as_a_file() {
    let temp_dir = TempDir::new().unwrap();
    let dir = canonical_temp_path(&temp_dir);
    let mut fm = FileManager::new_with_path(dir.clone());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    let result = fm.handle_command(PanelCommand::PasteText {
        text: "a sentence, not a path".to_string(),
    });
    assert!(
        matches!(result, CommandResult::Handled(false)),
        "prose must fall through"
    );
    assert!(fm.modal_request.is_none(), "no copy was offered");
}

/// A cut that is still on the clipboard pastes as a move, and the
/// confirmation has to say so — Yes deletes the sources here, so a dialog
/// reading "Copy" would be asking about the wrong operation.
#[test]
fn a_pasted_cut_moves_and_the_confirmation_says_move() {
    let temp_dir = TempDir::new().unwrap();
    let dir = canonical_temp_path(&temp_dir);
    std::fs::write(dir.join("report.pdf"), "x").unwrap();

    let mut fm = FileManager::new_with_path(dir.clone());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    let path = dir.join("report.pdf");
    termide_ui::clipboard::mark_cut(std::slice::from_ref(&path));

    let result = fm.handle_command(PanelCommand::PasteText {
        text: path.display().to_string(),
    });
    assert!(
        matches!(result, CommandResult::Handled(true)),
        "the paste must be taken"
    );

    let (action, modal) = fm.modal_request.take().expect("a confirmation");
    match action {
        PendingAction::MovePath {
            sources,
            target_directory,
            ..
        } => {
            assert_eq!(sources, std::slice::from_ref(&path));
            assert_eq!(target_directory, Some(dir.clone()));
        }
        other => panic!("expected a move, got {other:?}"),
    }

    let message = match modal {
        ActiveModal::Confirm(m) => m.message().to_string(),
        other => panic!("expected a confirmation, got {other:?}"),
    };
    assert!(
        message.contains("report.pdf"),
        "the confirmation must name the file, got {message:?}"
    );
    let t = termide_i18n::t();
    assert_eq!(
        message,
        t.fm_paste_move_confirm(1, "report.pdf", &dir.display().to_string()),
        "the confirmation must carry the move wording"
    );
}

/// A cut inside an archive cannot move anything — `MovePath` takes local
/// paths — so it must refuse rather than hand back a cut that pastes as a
/// copy. Refusing also means no marker survives: a stale marker over paths
/// the panel cannot move would delete local files that merely share them.
#[test]
fn cutting_inside_an_archive_refuses_and_marks_nothing() {
    use std::io::Write;
    let temp_dir = TempDir::new().unwrap();
    let archive = temp_dir.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file("inner.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    zip.finish().unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    fm.selected = fm.find_entry_index("pack.zip").unwrap();
    assert!(fm.enter().is_none());
    wait_for_vfs(&mut fm);
    assert!(fm.vfs.at_archive_root(), "the panel is inside the archive");

    fm.selected = fm.find_entry_index("inner.txt").unwrap();
    // What the cut would have published — an in-archive path that also
    // names a plausible local file, which is exactly the danger.
    let would_cut = fm.get_selected_paths();
    assert_eq!(would_cut, [PathBuf::from("/inner.txt")]);
    fm.handle_command(PanelCommand::Cut);

    // The refusal has to name the reason. An empty or generic modal would
    // look like a refusal and still leave the user guessing.
    let (action, modal) = fm.modal_request.take().expect("the refusal is said");
    assert!(matches!(action, PendingAction::VfsMessage));
    match modal {
        ActiveModal::InfoAction(m) => assert_eq!(
            m.message_text(),
            termide_i18n::t().fm_archive_read_only(),
            "the refusal must carry the archive read-only text"
        ),
        other => panic!("expected an info modal, got {other:?}"),
    }
    assert!(
        !termide_ui::clipboard::is_cut(&would_cut),
        "a refused cut must leave no marker over the paths it would publish"
    );
}

/// Inside an archive `current_path` is `/` plus the inner path: a search
/// there would walk the local disk from `/`, and a replace rewrite it.
#[test]
fn searching_inside_an_archive_refuses_and_opens_no_bar() {
    use std::io::Write;
    let temp_dir = TempDir::new().unwrap();
    let archive = temp_dir.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file("inner.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    zip.finish().unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("pack.zip").unwrap();
    assert!(fm.enter().is_none());
    wait_for_vfs(&mut fm);
    assert!(fm.vfs.at_archive_root(), "the panel is inside the archive");

    for command in [
        keyboard::FmCommand::Search,
        keyboard::FmCommand::SearchContent,
        keyboard::FmCommand::SearchReplace,
    ] {
        let name = format!("{command:?}");
        fm.execute_command(command);
        assert!(fm.search_bar.is_none(), "{name} opened a search bar");
        let (_, modal) = fm.modal_request.take().expect("the refusal is said");
        // A replace is refused earlier, as a change to a read-only archive.
        let expected = if name == "SearchReplace" {
            termide_i18n::t().fm_archive_read_only()
        } else {
            termide_i18n::t().fm_search_local_only()
        };
        match modal {
            ActiveModal::InfoAction(m) => assert_eq!(m.message_text(), expected),
            other => panic!("expected an info modal, got {other:?}"),
        }
    }
}

/// A relative path resolves against the process working directory, not
/// the panel's, so `exists()` can match some unrelated file and paste it
/// under the wrong name. Only absolute paths are taken as files.
#[test]
fn a_pasted_relative_path_is_not_taken_as_a_file() {
    let temp_dir = TempDir::new().unwrap();
    let dir = canonical_temp_path(&temp_dir);

    let mut fm = FileManager::new_with_path(dir.clone());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    // The bug this guards is silent unless the relative name really does
    // resolve somewhere: assert that it does, and that the panel still
    // refuses it. `Cargo.toml` exists in the crate directory the test
    // runs from, but not in the panel's directory.
    let relative = "Cargo.toml";
    assert!(
        std::path::Path::new(relative).exists(),
        "precondition: this name must resolve outside the panel"
    );
    assert!(!dir.join(relative).exists());

    let result = fm.handle_command(PanelCommand::PasteText {
        text: relative.to_string(),
    });
    assert!(
        matches!(result, CommandResult::Handled(false)),
        "a relative path must fall through rather than resolve elsewhere"
    );
    assert!(fm.modal_request.is_none(), "no copy was offered");
}

/// With the search bar open the same keystroke is query text, so the
/// panel must not spend it on a copy even when it names a real file.
#[test]
fn a_pasted_path_goes_into_the_open_search_bar() {
    let temp_dir = TempDir::new().unwrap();
    let dir = canonical_temp_path(&temp_dir);
    std::fs::write(dir.join("report.pdf"), "x").unwrap();

    let mut fm = FileManager::new_with_path(dir.clone());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    fm.open_name_bar();
    let pasted = dir.join("report.pdf").display().to_string();
    let result = fm.handle_command(PanelCommand::PasteText {
        text: pasted.clone(),
    });
    assert!(
        matches!(result, CommandResult::Handled(true)),
        "the search bar owns the paste"
    );
    assert_eq!(fm.search_bar.as_ref().unwrap().find_text(), pasted);
    assert!(fm.modal_request.is_none(), "no copy was offered");
}

/// While the bar's field is focused, Ctrl+C/X/V edit the query and the
/// search follows; they leave the file clipboard alone.
#[test]
fn clipboard_commands_edit_the_focused_search_bar() {
    termide_ui::clipboard::use_fake_clipboard("report");
    let temp_dir = TempDir::new().unwrap();
    let dir = canonical_temp_path(&temp_dir);
    std::fs::write(dir.join("report.pdf"), "x").unwrap();

    let mut fm = FileManager::new_with_path(dir.clone());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.open_name_bar();

    let result = fm.handle_command(PanelCommand::Paste);
    assert!(matches!(result, CommandResult::Handled(true)));
    assert_eq!(fm.search_bar.as_ref().unwrap().find_text(), "report");
    assert!(fm.file_search.is_some(), "the paste ran the search");
    assert!(fm.modal_request.is_none(), "no file paste was offered");

    fm.handle_search_bar_key(termide_core::KeyChord::identity(
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('a'),
            crossterm::event::KeyModifiers::CONTROL,
        ),
    ));
    let result = fm.handle_command(PanelCommand::Cut);
    assert!(matches!(result, CommandResult::Handled(true)));
    assert_eq!(fm.search_bar.as_ref().unwrap().find_text(), "");
    assert!(
        fm.file_search.is_none(),
        "an empty query clears the results"
    );
    assert_eq!(termide_ui::clipboard::paste().as_deref(), Some("report"));
}

/// Enter on an archive browses it like a directory; `..` at its root
/// comes back with the cursor on the archive; nothing inside can be
/// changed.
#[test]
fn an_archive_opens_like_a_directory_and_is_read_only() {
    use std::io::Write;
    let temp_dir = TempDir::new().unwrap();
    let archive = temp_dir.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file("docs/readme.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"hi").unwrap();
    zip.finish().unwrap();
    std::fs::write(temp_dir.path().join("other.txt"), "x").unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    fm.selected = fm.find_entry_index("pack.zip").unwrap();
    assert!(fm.enter().is_none(), "an archive is not opened as a file");
    wait_for_vfs(&mut fm);
    assert!(fm.vfs.at_archive_root());
    assert_eq!(names(&fm), ["..", "docs"]);

    fm.execute_command(keyboard::FmCommand::DeleteFiles);
    assert!(
        matches!(
            fm.modal_request.take(),
            Some((PendingAction::VfsMessage, ActiveModal::InfoAction(_)))
        ),
        "a read-only notice, not a delete confirmation"
    );

    fm.selected = fm.find_entry_index("..").unwrap();
    assert!(fm.enter().is_none());
    assert!(fm.vfs.is_local());
    wait_for_local_listing(&mut fm);
    assert_eq!(fm.current_path, canonical_temp_path(&temp_dir));
    assert_eq!(
        fm.entry_at(fm.selected).map(|e| e.name.as_str()),
        Some("pack.zip"),
        "the cursor comes back to the archive"
    );
}

/// `delete` asks to move the selection to the trash and starts on "Yes";
/// `delete_permanently` asks to delete it for good and starts on "No".
#[test]
fn delete_goes_to_the_trash_and_delete_permanently_does_not() {
    use termide_modal::{Modal, ModalResult};
    let enter = || {
        termide_core::KeyChord::identity(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ))
    };
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join("a.txt"), "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("a.txt").unwrap();

    fm.execute_command(keyboard::FmCommand::DeleteFiles);
    let Some((PendingAction::TrashPath { paths }, ActiveModal::Confirm(mut modal))) =
        fm.modal_request.take()
    else {
        panic!("a trash confirmation");
    };
    assert_eq!(paths.len(), 1);
    assert!(paths[0].ends_with("a.txt"));
    assert!(matches!(
        modal.handle_key(enter()).unwrap(),
        Some(ModalResult::Confirmed(true))
    ));

    fm.execute_command(keyboard::FmCommand::DeletePermanently);
    let Some((PendingAction::DeletePath { .. }, ActiveModal::Confirm(mut modal))) =
        fm.modal_request.take()
    else {
        panic!("a delete confirmation");
    };
    assert!(matches!(
        modal.handle_key(enter()).unwrap(),
        Some(ModalResult::Confirmed(false))
    ));
}

/// An archive inside an archive opens with Enter too, and `..` walks
/// back out one level at a time, the cursor landing on what was left.
#[test]
fn a_nested_archive_opens_and_is_left_level_by_level() {
    use std::io::Write;
    fn zip_with(path: &std::path::Path, name: &str, data: &[u8]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
        zip.finish().unwrap();
    }
    let temp_dir = TempDir::new().unwrap();
    let inner = temp_dir.path().join("inner.zip");
    zip_with(&inner, "deep/readme.md", b"hi");
    let outer = temp_dir.path().join("outer.zip");
    zip_with(&outer, "inner.zip", &std::fs::read(&inner).unwrap());
    std::fs::remove_file(&inner).unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);

    fm.selected = fm.find_entry_index("outer.zip").unwrap();
    fm.enter();
    wait_for_vfs(&mut fm);
    assert_eq!(names(&fm), ["..", "inner.zip"]);

    fm.selected = fm.find_entry_index("inner.zip").unwrap();
    fm.enter();
    wait_for_vfs(&mut fm);
    assert_eq!(names(&fm), ["..", "deep"]);
    assert!(fm.vfs.current_path().container().unwrap().is_archive());

    fm.selected = fm.find_entry_index("..").unwrap();
    fm.enter();
    wait_for_vfs(&mut fm);
    assert_eq!(names(&fm), ["..", "inner.zip"]);
    assert_eq!(
        fm.entry_at(fm.selected).map(|e| e.name.as_str()),
        Some("inner.zip")
    );

    fm.selected = fm.find_entry_index("..").unwrap();
    fm.enter();
    wait_for_local_listing(&mut fm);
    assert!(fm.vfs.is_local());
    assert_eq!(
        fm.entry_at(fm.selected).map(|e| e.name.as_str()),
        Some("outer.zip")
    );
}

/// An encrypted archive asks for its password, asks again after a wrong
/// one, and opens with the right one.
#[test]
fn an_encrypted_archive_asks_for_its_password() {
    use std::io::Write;
    let temp_dir = TempDir::new().unwrap();
    let archive = temp_dir.path().join("locked.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file(
        "secret.txt",
        zip::write::SimpleFileOptions::default()
            .with_aes_encryption(zip::AesMode::Aes256, "hunter2"),
    )
    .unwrap();
    zip.write_all(b"x").unwrap();
    zip.finish().unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let asked = |fm: &mut FileManager| match fm.modal_request.take() {
        Some((PendingAction::ArchivePassword { archive }, ActiveModal::Input(_))) => archive,
        other => panic!(
            "expected a password prompt, got {:?}",
            other.map(|(a, _)| a)
        ),
    };

    fm.selected = fm.find_entry_index("locked.zip").unwrap();
    fm.enter();
    wait_for_vfs(&mut fm);
    fm.on_tick();
    let root = asked(&mut fm);
    assert!(fm.vfs.is_local(), "the panel stays in the directory");
    // The answer is routed to the panel that asked, whichever has the
    // focus when a waiting question finally shows.
    assert!(fm.awaits_archive_password(&root));

    fm.open_archive_with_password(root.clone(), "wrong".to_string());
    assert!(!fm.awaits_archive_password(&root), "answered");
    wait_for_vfs(&mut fm);
    fm.on_tick();
    let root = asked(&mut fm);

    fm.open_archive_with_password(root, "hunter2".to_string());
    wait_for_vfs(&mut fm);
    assert_eq!(names(&fm), ["..", "secret.txt"]);
}

/// P offers an archive next to the selection in every writable format;
/// inside an archive it is refused instead.
#[test]
fn pack_prompts_for_an_archive_next_to_the_selection() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::create_dir(temp_dir.path().join("docs")).unwrap();
    std::fs::write(temp_dir.path().join("report.pdf"), "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let dir = canonical_temp_path(&temp_dir);

    fm.selected = fm.find_entry_index("report.pdf").unwrap();
    fm.execute_command(keyboard::FmCommand::Pack);
    match fm.modal_request.take() {
        Some((PendingAction::PackPaths { sources, level }, ActiveModal::EditableSelect(modal))) => {
            assert_eq!(sources, [dir.join("report.pdf")]);
            assert_eq!(modal.value(), dir.join("report.zip").display().to_string());
            // The compression row starts at the level the action holds.
            assert_eq!(level, termide_vfs::archive::pack::CompressionLevel::Normal);
            assert_eq!(
                modal
                    .choice_index()
                    .map(|i| termide_vfs::archive::pack::CompressionLevel::ALL[i]),
                Some(level)
            );
        }
        other => panic!("expected the pack prompt, got {:?}", other.map(|(a, _)| a)),
    }

    fm.selected = fm.find_entry_index("docs").unwrap();
    fm.execute_command(keyboard::FmCommand::Pack);
    match fm.modal_request.take() {
        Some((PendingAction::PackPaths { .. }, ActiveModal::EditableSelect(modal))) => {
            assert_eq!(modal.value(), dir.join("docs.zip").display().to_string());
        }
        other => panic!("expected the pack prompt, got {:?}", other.map(|(a, _)| a)),
    }

    fm.vfs.set_path(termide_vfs::VfsPath::archive(
        termide_vfs::VfsPath::local(dir.join("a.zip")),
        "/",
    ));
    fm.execute_command(keyboard::FmCommand::Pack);
    assert!(matches!(
        fm.modal_request.take(),
        Some((PendingAction::VfsMessage, ActiveModal::InfoAction(_)))
    ));
}

/// Each connection-lost dialog carries a ticket only the panel that
/// raised it answers to, so a dialog answered after the focus moved
/// still reaches it; answering clears it.
#[test]
fn a_connection_lost_dialog_names_the_panel_that_raised_it() {
    let temp_dir = TempDir::new().unwrap();
    let mut first = FileManager::new_with_path(temp_dir.path().to_path_buf());
    let mut second = FileManager::new_with_path(temp_dir.path().to_path_buf());
    let ticket_of = |fm: &mut FileManager| match fm.take_modal_request() {
        Some((PendingAction::ConnectionLost { ticket }, ActiveModal::InfoAction(_))) => ticket,
        other => panic!(
            "expected the recovery dialog, got {:?}",
            other.map(|(a, _)| a)
        ),
    };

    first.show_connection_error_modal("gone");
    let a = ticket_of(&mut first);
    second.show_connection_error_modal("gone");
    let b = ticket_of(&mut second);

    assert_ne!(a, b);
    assert!(first.raised_connection_question(a));
    assert!(!first.raised_connection_question(b));
    assert!(second.raised_connection_question(b));
    assert!(!second.raised_connection_question(a));

    second.switch_to_local_home();
    assert!(!second.raised_connection_question(b), "answered");
    assert!(first.raised_connection_question(a));
}

/// Alt+F9 hands the app the archives in the selection, leaving the rest
/// out, and says so when there is none.
#[test]
fn unpack_asks_for_the_selected_archives_only() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::write(temp_dir.path().join("a.zip"), "x").unwrap();
    std::fs::write(temp_dir.path().join("b.tar.gz"), "x").unwrap();
    std::fs::write(temp_dir.path().join("notes.txt"), "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let dir = canonical_temp_path(&temp_dir);

    fm.apply_selection_mask("*", true);
    fm.execute_command(keyboard::FmCommand::Unpack);
    match fm.modal_request.take() {
        Some((PendingAction::UnpackArchives { mut archives }, _)) => {
            archives.sort();
            assert_eq!(archives, [dir.join("a.zip"), dir.join("b.tar.gz")]);
        }
        other => panic!(
            "expected an unpack request, got {:?}",
            other.map(|(a, _)| a)
        ),
    }

    fm.clear_selection();
    fm.selected = fm.find_entry_index("notes.txt").unwrap();
    fm.execute_command(keyboard::FmCommand::Unpack);
    assert!(matches!(
        fm.modal_request.take(),
        Some((PendingAction::VfsMessage, ActiveModal::InfoAction(_)))
    ));
}

/// A name that is not valid UTF-8 is shown lossily but its path keeps
/// the real bytes, so operations reach the file and not `a\u{FFFD}`.
#[cfg(unix)]
#[test]
fn non_utf8_names_keep_their_real_path() {
    use std::os::unix::ffi::OsStrExt;
    let raw = std::ffi::OsStr::from_bytes(b"a\xff").to_os_string();
    let fm = FileManager::new_with_path(PathBuf::from("/base"));
    let entry = FileEntry {
        name: raw.to_string_lossy().into_owned(),
        os_name: Some(raw.clone()),
        is_dir: false,
        is_symlink: false,
        is_executable: false,
        is_readonly: false,
        git_status: GitStatus::Unmodified,
        size: None,
        modified: None,
    };
    let tree = fm.build_top_level_tree(vec![entry]);
    assert_eq!(tree[0].file_entry.name, "a\u{FFFD}");
    assert_eq!(tree[0].full_path, PathBuf::from("/base").join(&raw));
}

/// End to end on a filesystem that stores arbitrary bytes (APFS does
/// not, so macOS cannot create such a file).
#[cfg(target_os = "linux")]
#[test]
fn listing_a_non_utf8_name_selects_the_real_file() {
    use std::os::unix::ffi::OsStrExt;
    let temp_dir = TempDir::new().unwrap();
    let raw = std::ffi::OsStr::from_bytes(b"a\xff");
    std::fs::write(temp_dir.path().join(raw), "x").unwrap();
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("a\u{FFFD}").unwrap();
    assert_eq!(fm.get_selected_paths(), [temp_dir.path().join(raw)]);
}

/// `+` / `-` select and unselect by mask, files and `dir/` patterns
/// apart; `*` inverts.
#[test]
fn mask_selection_and_inversion() {
    let temp_dir = TempDir::new().unwrap();
    std::fs::create_dir(temp_dir.path().join("src")).unwrap();
    for name in ["a.rs", "b.RS", "c.md"] {
        std::fs::write(temp_dir.path().join(name), "x").unwrap();
    }
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let selected = |fm: &FileManager| {
        let mut names: Vec<String> = fm
            .get_selected_paths()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    assert_eq!(fm.apply_selection_mask("*.rs", true), 2);
    assert_eq!(selected(&fm), ["a.rs", "b.RS"]);
    fm.apply_selection_mask("*/", true);
    assert_eq!(selected(&fm), ["a.rs", "b.RS", "src"]);
    fm.apply_selection_mask("b*", false);
    assert_eq!(selected(&fm), ["a.rs", "src"]);
    fm.execute_command(keyboard::FmCommand::InvertSelection);
    assert_eq!(selected(&fm), ["b.RS", "c.md"]);
}

/// A scrollbar drag must not be undone by the next render: the panel pulls
/// `scroll_offset` back toward `selected` while drawing, so the command has
/// to move the cursor into the new viewport as wheel scrolling does.
#[test]
fn set_scroll_offset_survives_the_next_render() {
    use ratatui::buffer::Buffer;

    let temp_dir = TempDir::new().unwrap();
    for i in 0..80 {
        std::fs::write(temp_dir.path().join(format!("f{i:03}.txt")), "x").unwrap();
    }
    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    let colors = termide_core::ThemeColors::from(&fm.cached_theme);
    let panel_config = termide_core::PanelConfig {
        tab_size: 4,
        word_wrap: false,
        show_line_numbers: false,
        show_hidden_files: false,
    };
    let area = Rect::new(0, 0, 30, 10);
    let ctx = RenderContext {
        theme: &colors,
        config: &panel_config,
        is_focused: true,
        panel_index: 0,
        terminal_width: 30,
        terminal_height: 12,
        border_right_x: Some(29),
        border_left_x: None,
        border_bottom_y: Some(11),
    };
    let mut buf = Buffer::empty(Rect::new(0, 0, 30, 12));
    fm.render(area, &mut buf, &ctx);

    fm.handle_command(PanelCommand::SetScrollOffset {
        axis: termide_core::ScrollAxis::Vertical,
        offset: 40,
    });
    assert_eq!(fm.scroll_offset, 40);
    assert!(
        fm.selected >= 40 && fm.selected < 40 + fm.visible_height.max(1),
        "cursor left outside the new viewport: selected={}, offset=40",
        fm.selected
    );

    fm.render(area, &mut buf, &ctx);
    assert_eq!(
        fm.scroll_offset, 40,
        "render pulled the scroll back to the cursor"
    );
}

/// Creating on an expanded directory must land inside it: its children
/// are what the tree shows under the cursor. A collapsed directory at
/// the same level keeps the "alongside the cursor" rule.
#[test]
fn create_directory_on_expanded_dir_lands_inside_it() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    std::fs::create_dir(temp_dir.path().join("sub")).unwrap();
    std::fs::create_dir(temp_dir.path().join("other")).unwrap();
    // The listing is read on a worker thread; apply it before looking
    // rows up, as `tick()` would.
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let vis_of = |fm: &FileManager, name: &str| {
        (0..fm.visible_indices.len())
            .find(|&i| fm.tree_entry_at(i).unwrap().file_entry.name == name)
            .unwrap()
    };

    let sub = vis_of(&fm, "sub");
    fm.expand_dir(sub);
    fm.selected = sub;
    fm.create_directory("inside".to_string()).unwrap();
    assert!(canonical_temp_path(&temp_dir).join("sub/inside").is_dir());
    wait_for_local_listing(&mut fm);

    fm.selected = vis_of(&fm, "other");
    fm.create_directory("beside".to_string()).unwrap();
    assert!(canonical_temp_path(&temp_dir).join("beside").is_dir());
}

#[test]
fn test_file_manager_new() {
    let (fm, temp_dir) = create_file_manager_in_temp();
    assert_eq!(fm.current_path(), canonical_temp_path(&temp_dir));
}

#[test]
fn test_handle_command_get_fs_watch_info() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();

    let result = fm.handle_command(PanelCommand::GetFsWatchInfo);
    if let CommandResult::FsWatchInfo {
        current_path,
        is_git_repo,
        ..
    } = result
    {
        assert_eq!(current_path, canonical_temp_path(&temp_dir));
        assert!(!is_git_repo);
    } else {
        panic!("Expected FsWatchInfo result");
    }
}

#[test]
fn test_handle_command_set_fs_watch_root() {
    let (mut fm, _temp_dir) = create_file_manager_in_temp();

    let root = PathBuf::from("/some/root");
    let result = fm.handle_command(PanelCommand::SetFsWatchRoot {
        root: Some(root.clone()),
        is_git_repo: true,
    });
    assert!(matches!(result, CommandResult::None));

    // Verify the root was set
    let info = fm.handle_command(PanelCommand::GetFsWatchInfo);
    if let CommandResult::FsWatchInfo {
        watched_root,
        is_git_repo,
        ..
    } = info
    {
        assert_eq!(watched_root, Some(root));
        assert!(is_git_repo);
    }
}

#[test]
fn test_handle_command_reload() {
    let (mut fm, _temp_dir) = create_file_manager_in_temp();

    let result = fm.handle_command(PanelCommand::Reload);
    assert!(result.needs_redraw());
}

#[test]
fn test_handle_command_not_applicable() {
    let (mut fm, _temp_dir) = create_file_manager_in_temp();

    // Commands not applicable to FileManager should return None
    let result = fm.handle_command(PanelCommand::GetModificationStatus);
    assert!(matches!(result, CommandResult::None));
}

#[test]
fn test_file_manager_panel_trait_title() {
    let (fm, temp_dir) = create_file_manager_in_temp();
    let title = fm.title();
    // Title may shorten home prefix to ~, so compare against both forms
    let full_path = temp_dir.path().display().to_string();
    let shortened = termide_core::util::shorten_home_path(&full_path);
    assert!(
        title.contains(&full_path) || title.contains(&shortened),
        "title {:?} should contain {:?} or {:?}",
        title,
        full_path,
        shortened,
    );
}

/// Lists every expanded folder still in flight, as `tick()` would.
fn wait_for_expansions(fm: &mut FileManager) {
    wait_until(WORKER_WAIT, "the expansions land", || {
        fm.pending_expansions.is_empty() || {
            fm.poll_pending_expansions();
            false
        }
    });
}

/// A watcher-driven reload, past the debounce window.
fn watcher_reload(fm: &mut FileManager) {
    fm.navigation.last_reload_time = None;
    fm.start_async_reload();
    wait_for_local_listing(fm);
    wait_for_expansions(fm);
}

fn cursor_path(fm: &FileManager) -> PathBuf {
    fm.path_at(fm.selected).cloned().unwrap()
}

/// A file appearing above the marked ones must not shift the marks onto
/// other files: F8 would delete those.
#[test]
fn marks_stay_on_their_files_when_a_watcher_reload_adds_one_above() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    let root = canonical_temp_path(&temp_dir);
    for name in ["b.txt", "c.txt", "d.txt"] {
        std::fs::write(root.join(name), "x").unwrap();
    }
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    let c = fm.find_entry_index("c.txt").unwrap();
    fm.selection.select(c);
    fm.selected = fm.find_entry_index("d.txt").unwrap();

    std::fs::write(root.join("a.txt"), "x").unwrap();
    watcher_reload(&mut fm);

    assert_eq!(names(&fm)[1], "a.txt", "the new file is listed first");
    assert_eq!(fm.get_selected_paths(), vec![root.join("c.txt")]);
    assert_eq!(cursor_path(&fm), root.join("d.txt"));
}

/// Inside an expanded folder, cursor and marks wait for the folder's
/// listing after a reload and land on their own entries, not on a
/// top-level entry of the same name nor on whatever row took their place.
#[test]
fn nested_cursor_and_marks_survive_reloads_of_an_expanded_tree() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    let root = canonical_temp_path(&temp_dir);
    std::fs::create_dir(root.join("sub")).unwrap();
    for name in ["sub/inner.txt", "sub/z.txt", "inner.txt", "zz.txt"] {
        std::fs::write(root.join(name), "x").unwrap();
    }
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.expand_dir(fm.find_entry_index("sub").unwrap());
    wait_for_expansions(&mut fm);

    let inner = fm
        .visible_index_of_path(&root.join("sub/inner.txt"))
        .unwrap();
    fm.selection.select(inner);
    fm.selected = fm.visible_index_of_path(&root.join("sub/z.txt")).unwrap();

    // A folder sorting above `sub` shifts every row below it.
    std::fs::create_dir(root.join("a_dir")).unwrap();
    watcher_reload(&mut fm);
    assert_eq!(cursor_path(&fm), root.join("sub/z.txt"));
    assert_eq!(fm.get_selected_paths(), vec![root.join("sub/inner.txt")]);

    // Ctrl+R keeps them by path too.
    fm.navigation.last_reload_time = None;
    fm.reload_directory().unwrap();
    wait_for_local_listing(&mut fm);
    wait_for_expansions(&mut fm);
    assert_eq!(cursor_path(&fm), root.join("sub/z.txt"));
    assert_eq!(fm.get_selected_paths(), vec![root.join("sub/inner.txt")]);
}

/// A reload (Ctrl+R, a watcher rescan) keeps the listing and the cursor
/// while the directory is read again, so keys pressed meanwhile act on
/// the rows shown; a cursor the user moves meanwhile stays where it went.
#[test]
fn a_reload_keeps_the_listing_while_the_directory_is_read() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    let root = canonical_temp_path(&temp_dir);
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(name), "x").unwrap();
    }
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("b.txt").unwrap();
    let listed = names(&fm);

    std::fs::write(root.join("0.txt"), "x").unwrap();
    fm.navigation.last_reload_time = None;
    fm.reload_directory().unwrap();
    assert_eq!(names(&fm), listed);
    assert_eq!(cursor_path(&fm), root.join("b.txt"));

    fm.selected = fm.find_entry_index("c.txt").unwrap();
    wait_for_local_listing(&mut fm);
    assert!(names(&fm).contains(&"0.txt".to_string()));
    assert_eq!(cursor_path(&fm), root.join("c.txt"));

    // The reload at the end of an operation drops the marks at once.
    fm.selection.select(fm.find_entry_index("a.txt").unwrap());
    fm.force_reload_directory().unwrap();
    assert!(fm.save_selection_paths().is_empty());
    assert_eq!(cursor_path(&fm), root.join("c.txt"));
    wait_for_local_listing(&mut fm);
    assert_eq!(cursor_path(&fm), root.join("c.txt"));
}

/// Rows a folder's listing inserts above the cursor push it down with
/// its entry.
#[test]
fn an_expansion_landing_above_the_cursor_keeps_it_on_its_entry() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    let root = canonical_temp_path(&temp_dir);
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/a.txt"), "x").unwrap();
    std::fs::write(root.join("sub/b.txt"), "x").unwrap();
    std::fs::write(root.join("top.txt"), "x").unwrap();
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.expand_dir(fm.find_entry_index("sub").unwrap());
    fm.selected = fm.find_entry_index("top.txt").unwrap();
    wait_for_expansions(&mut fm);
    assert_eq!(cursor_path(&fm), root.join("top.txt"));
}

/// A local change at the path a remote panel (here an archive, rooted at
/// `/`) shows must not replace its listing with the local directory.
#[test]
fn a_remote_panel_ignores_local_changes_at_its_path() {
    use std::io::Write;
    let temp_dir = TempDir::new().unwrap();
    let archive = temp_dir.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file("inner.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    zip.add_directory("folder/", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();

    let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
    fm.load_directory().unwrap();
    wait_for_local_listing(&mut fm);
    fm.selected = fm.find_entry_index("pack.zip").unwrap();
    assert!(fm.enter().is_none());
    wait_for_vfs(&mut fm);
    assert!(fm.vfs.at_archive_root());
    let listed = names(&fm);

    let changed_path = fm.current_path.join("some-local-file");
    let result = fm.handle_command(PanelCommand::OnFsUpdate {
        changed_path: &changed_path,
    });
    assert!(!result.needs_redraw());
    fm.navigation.last_reload_time = None;
    fm.start_async_reload();
    assert!(fm.async_reload_receiver.is_none(), "no local read started");

    // A local result landing for the same path is dropped too.
    let (tx, rx) = mpsc::channel();
    tx.send(dir_load::AsyncDirReloadResult::new(
        fm.current_path.clone(),
        vec![FileEntry {
            name: "local.txt".to_string(),
            os_name: None,
            is_dir: false,
            is_symlink: false,
            is_executable: false,
            is_readonly: false,
            git_status: GitStatus::Unmodified,
            size: Some(1),
            modified: None,
        }],
    ))
    .unwrap();
    fm.async_reload_receiver = Some(rx);
    assert!(!fm.check_async_reload());
    assert_eq!(names(&fm), listed);

    // Nor are folder sizes walked on the local disk under its paths.
    fm.cached_config.dir_size_in_wide_view = true;
    fm.cached_config.dir_size_budget_ms = 100;
    fm.on_tick();
    assert!(fm.dir_size_pending.is_none());
    assert!(fm.dir_size_queue.is_empty());
}

/// A panel marked stale while collapsed or in a parked project re-reads
/// its directory on return even right after another reload: the
/// debounce defers that read instead of dropping it.
#[test]
fn refresh_if_stale_reloads_despite_a_recent_reload() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    let root = canonical_temp_path(&temp_dir);
    wait_for_local_listing(&mut fm);
    assert!(fm.handle_command(PanelCommand::MarkStale).needs_redraw());
    std::fs::write(root.join("added.txt"), "x").unwrap();

    fm.navigation.last_reload_time = Some(std::time::Instant::now());
    assert!(fm
        .handle_command(PanelCommand::RefreshIfStale)
        .needs_redraw());
    assert!(!fm.is_stale);
    assert!(fm.reload_dirty, "the debounced read waits for a retry");

    fm.navigation.last_reload_time = None;
    wait_until(WORKER_WAIT, "the folder is re-read", || {
        names(&fm).iter().any(|name| name == "added.txt") || {
            fm.check_async_reload();
            false
        }
    });
}

/// Going to a file (Go to path, a search result) lands the cursor on it
/// once the listing, read on a worker, arrives.
#[test]
fn navigate_to_file_puts_the_cursor_on_the_file() {
    let (mut fm, temp_dir) = create_file_manager_in_temp();
    let root = canonical_temp_path(&temp_dir);
    std::fs::create_dir(root.join("dir")).unwrap();
    for name in ["dir/a.txt", "dir/b.txt", "dir/target.txt"] {
        std::fs::write(root.join(name), "x").unwrap();
    }
    fm.navigate_to_file(&root.join("dir/target.txt"));
    wait_for_local_listing(&mut fm);
    assert_eq!(cursor_path(&fm), root.join("dir/target.txt"));
}

#[test]
fn test_file_manager_panel_trait_needs_close_confirmation() {
    let (fm, _temp_dir) = create_file_manager_in_temp();
    // FileManager doesn't need close confirmation by default
    assert!(fm.needs_close_confirmation().is_none());
}

/// A panel on `folder/` of an archive, as a cloned remote panel opens, with
/// `sub/` expanded and the cursor on `inner.txt` in it.
fn panel_inside_an_expanded_remote_folder(dir: &TempDir) -> FileManager {
    let archive = dir.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.add_directory("folder/", options).unwrap();
    zip.add_directory("folder/sub/", options).unwrap();
    zip.start_file("folder/sub/inner.txt", options).unwrap();
    zip.finish().unwrap();

    let folder = termide_vfs::VfsPath::archive(termide_vfs::VfsPath::local(&archive), "/folder");
    let manager = std::sync::Arc::new(termide_vfs::VfsManager::new());
    manager
        .connect_archive(&folder, Default::default())
        .recv()
        .unwrap();
    let mut fm = FileManager::new_with_vfs_url(&folder.to_url_string(), manager).unwrap();
    wait_for_vfs(&mut fm);
    fm.expand_dir(fm.find_entry_index("sub").unwrap());
    wait_until(WORKER_WAIT, "the folder's listing", || {
        fm.on_tick();
        fm.find_entry_index("inner.txt").is_some()
    });
    fm.selected = fm.find_entry_index("inner.txt").unwrap();
    fm
}

/// A link to a remote file opens its directory with the cursor on it, a link
/// to a directory opens that directory. An archive stands in for the server.
#[test]
fn a_followed_link_opens_a_file_in_its_directory() {
    let dir = TempDir::new().unwrap();
    let archive = dir.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.add_directory("folder/", options).unwrap();
    for name in ["folder/a.txt", "folder/b.txt", "folder/c.txt"] {
        zip.start_file(name, options).unwrap();
    }
    zip.finish().unwrap();
    let at =
        |inner: &str| termide_vfs::VfsPath::archive(termide_vfs::VfsPath::local(&archive), inner);

    for (link, cursor) in [("/folder/b.txt", "b.txt"), ("/folder", "..")] {
        let mut fm = FileManager::new_with_path(dir.path().to_path_buf());
        fm.follow_url(&at(link).to_url_string()).unwrap();
        wait_until(WORKER_WAIT, "the linked directory", || {
            fm.on_tick();
            fm.find_entry_index("c.txt").is_some()
        });
        assert_eq!(fm.vfs.current_path(), &at("/folder"), "{link}");
        assert_eq!(fm.entry_at(fm.selected).unwrap().name, cursor, "{link}");
    }
}

/// The request names the whole path on the server and the connection it is
/// on, whatever is open or focused when the prompt is answered.
#[test]
fn a_remote_copy_names_its_own_connection_and_the_full_path() {
    let dir = TempDir::new().unwrap();
    let mut fm = panel_inside_an_expanded_remote_folder(&dir);
    fm.execute_command(keyboard::FmCommand::CopyFiles);
    let (action, _) = fm.modal_request.take().expect("a copy request");
    let PendingAction::CopyPath {
        sources,
        source_location,
        ..
    } = action
    else {
        panic!("expected a copy, got {action:?}");
    };
    assert_eq!(sources, [PathBuf::from("/folder/sub/inner.txt")]);
    let termide_state::SourceLocation::Vfs { manager, directory } = source_location else {
        panic!("expected the panel's connection, got {source_location:?}");
    };
    assert!(std::sync::Arc::ptr_eq(&manager, &fm.vfs_manager_arc()));
    assert_eq!(&directory, fm.vfs.current_path());

    // A remote delete takes the same path.
    let paths = fm.get_selected_vfs_paths();
    assert_eq!(paths, [directory.with_path("/folder/sub/inner.txt")]);

    // So does a paste, in whichever panel.
    clipboard_origin::record(sources.clone(), fm.source_location());
    assert!(matches!(
        clipboard_origin::of(&sources),
        termide_state::SourceLocation::Vfs { directory: from, .. } if from == directory
    ));
    assert!(matches!(
        clipboard_origin::of(&[PathBuf::from("/folder/other.txt")]),
        termide_state::SourceLocation::Unknown
    ));
}
