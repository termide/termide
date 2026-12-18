use super::*;

/// The title must name the directory the shell actually runs in — it used
/// to read the *application's* cwd, so every terminal was labelled with the
/// project root no matter where it was opened.
#[test]
fn title_shows_the_shell_start_directory() {
    let dir = std::env::temp_dir().join(format!("termide-title-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let spawned = Terminal::new_with_cwd(24, 80, Some(dir.clone()));
    let title = spawned.as_ref().ok().map(|t| t.title());
    let _ = std::fs::remove_dir_all(&dir);

    // No PTY available (sandboxed test runner) — nothing to assert.
    let Some(title) = title else {
        return;
    };
    let expected = format!("/{}", dir.file_name().unwrap().to_string_lossy());
    assert!(
        title.contains(&expected),
        "title {title:?} does not name the shell directory as {expected:?}"
    );
}

/// The status bar and the disk indicator read the shell's directory, not
/// termide's own working directory.
#[test]
fn status_info_names_the_shell_directory() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dunce::canonicalize(dir.path()).unwrap();
    let Ok(term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
        return; // No PTY available.
    };
    let info = term.get_terminal_info();
    assert_eq!(info.cwd, dir.display().to_string());
    assert!(info.user_host.contains('@'), "{}", info.user_host);
}

/// Reopening a project must land the shell where the user left off, so the
/// saved directory is the shell's live one, not the panel's starting one.
#[cfg(target_os = "linux")]
#[test]
fn layout_saves_the_directory_the_shell_ended_in() {
    let dir = std::env::temp_dir().join(format!("termide-layout-cd-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("subdir")).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let Ok(mut term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
        let _ = std::fs::remove_dir_all(&dir);
        return; // No PTY available.
    };
    term.send_input(b"cd subdir\n").unwrap();

    let expected = dir.join("subdir");
    let mut saved = None;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        saved = match term.to_state(std::path::Path::new("/tmp")) {
            Some(PanelState::Terminal { working_dir }) => Some(working_dir),
            other => panic!("terminal saved as {other:?}"),
        };
        if saved.as_ref() == Some(&expected) {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        saved.as_ref(),
        Some(&expected),
        "layout kept the directory the panel was opened in"
    );
}

/// A `cd` inside the shell must reach the panel's reported directory too:
/// the directory switcher, "open a panel here" and the git panels' repo
/// search all read it, and the app is told to re-sync through
/// `PanelEvent::WorkingDirectoryChanged`.
#[cfg(target_os = "linux")]
#[test]
fn working_directory_follows_a_cd_inside_the_shell() {
    let dir = std::env::temp_dir().join(format!("termide-cwd-cd-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("subdir")).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let Ok(mut term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
        let _ = std::fs::remove_dir_all(&dir);
        return; // No PTY available.
    };
    assert_eq!(term.get_working_directory().as_ref(), Some(&dir));
    // The first tick reports the starting directory; drain it so the
    // announcement below can only come from the `cd`.
    term.tick();
    term.send_input(b"cd subdir\n").unwrap();

    let expected = dir.join("subdir");
    let mut announced = false;
    let mut reported = None;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        announced |= term
            .tick()
            .iter()
            .any(|e| matches!(e, PanelEvent::WorkingDirectoryChanged));
        reported = term.get_working_directory();
        if reported.as_ref() == Some(&expected) {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        reported.as_ref(),
        Some(&expected),
        "panel still reports the directory it was opened in"
    );
    assert!(
        announced,
        "the directory change was never announced to the app"
    );
}

/// A `cd` inside the shell must reach the title: it is read from the live
/// process rather than captured once at spawn time.
#[cfg(target_os = "linux")]
#[test]
fn title_follows_a_cd_inside_the_shell() {
    let dir = std::env::temp_dir().join(format!("termide-title-cd-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("subdir")).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let Ok(mut term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
        let _ = std::fs::remove_dir_all(&dir);
        return; // No PTY available.
    };
    term.send_input(b"cd subdir\n").unwrap();

    // The shell needs a moment to run the builtin, and the title caches the
    // lookup for 500ms; poll instead of guessing a single sleep.
    let mut title = String::new();
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        title = term.title();
        if title.contains("subdir") {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        title.contains("subdir"),
        "title {title:?} did not follow the shell into subdir"
    );
}

/// Esc at an idle prompt goes to the shell — vi mode needs it — rather
/// than asking to close the panel.
#[test]
fn a_live_terminal_keeps_escape_even_at_an_idle_prompt() {
    let Ok(term) = Terminal::new_with_cwd(24, 80, None) else {
        return; // No PTY available.
    };
    assert!(term.is_alive());
    assert!(term.captures_escape());
}

/// A program that quits writes nothing more once its last screen is
/// drawn, so the title naming it is only caught up with if a change of
/// title asks for a frame of its own.
#[test]
fn a_title_change_asks_for_a_frame() {
    let Ok(term) = Terminal::new_with_cwd(24, 80, None) else {
        return; // No PTY available.
    };
    let set_foreground = |name: &str, at: std::time::Instant| {
        *term.cached_fg_command.lock().unwrap() = (name.to_string(), at);
    };
    set_foreground("less", std::time::Instant::now());
    assert!(term.title_changed(), "the first look sees a new title");
    assert!(term.title().contains("(less)"));
    assert!(!term.title_changed(), "an unchanged title asks nothing");
    // `less` has quit: the cached name runs out and the live one differs.
    set_foreground(
        "less",
        std::time::Instant::now() - std::time::Duration::from_secs(1),
    );
    assert!(term.title_changed());
    assert!(!term.title().contains("(less)"));
}

/// A full-screen program gets Ctrl+F (page-down in less and vim); the
/// shell's screen opens the find bar with it.
#[test]
fn ctrl_f_goes_to_a_full_screen_program() {
    let Ok(mut term) = Terminal::new_with_cwd(24, 80, None) else {
        return; // No PTY available.
    };
    let ctrl_f = || {
        termide_core::KeyChord::new(
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('f'),
                crossterm::event::KeyModifiers::CONTROL,
            ),
            &termide_core::KeyNormalizer::default(),
        )
    };
    let mut config = Config::default();
    config.normalize();
    term.hotkeys = build_terminal_hotkey_table(&config);
    term.write_screen().use_alt_screen = true;
    term.handle_key(ctrl_f());
    assert!(term.find_bar.is_none());
    term.write_screen().use_alt_screen = false;
    term.handle_key(ctrl_f());
    assert!(term.find_bar.is_some());
}

/// With the find bar focused, a terminal paste and Ctrl+V edit the query
/// rather than going to the shell, and Ctrl+X cuts from it.
#[test]
fn clipboard_commands_edit_the_focused_find_bar() {
    termide_ui::clipboard::use_fake_clipboard("needle");
    let Ok(mut term) = Terminal::new_with_cwd(24, 80, None) else {
        return; // No PTY available.
    };
    term.open_find_bar();
    let query = |term: &Terminal| term.find_bar.as_ref().unwrap().find_text().to_string();

    let result = term.handle_command(PanelCommand::PasteText {
        text: "ab\ncd".into(),
    });
    assert!(matches!(result, CommandResult::Handled(true)));
    assert_eq!(query(&term), "ab cd");

    term.handle_find_bar_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('a'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(matches!(
        term.handle_command(PanelCommand::Copy),
        CommandResult::Handled(true)
    ));
    assert_eq!(termide_ui::clipboard::paste().as_deref(), Some("ab cd"));
    assert!(matches!(
        term.handle_command(PanelCommand::Cut),
        CommandResult::Handled(true)
    ));
    assert_eq!(query(&term), "");

    termide_ui::clipboard::use_fake_clipboard("needle");
    term.handle_command(PanelCommand::Paste);
    assert_eq!(query(&term), "needle");
}

/// A drag that began in the find bar's field keeps selecting there when
/// the pointer leaves the bar upwards, instead of selecting terminal text.
#[test]
fn a_drag_from_the_find_bar_stays_in_it_above_the_bar() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use termide_modal::find_bar::FindField;
    termide_ui::clipboard::use_fake_clipboard("");
    let Ok(mut term) = Terminal::new_with_cwd(24, 80, None) else {
        return; // No PTY available.
    };
    term.open_find_bar();
    let panel_area = Rect::new(0, 0, 80, 24);
    let bar = term.find_bar.as_mut().unwrap();
    bar.set_text(FindField::Find, "needle".into());
    // Where the panel draws it: the last inner rows, above the border.
    let bar_area = Rect::new(1, 23 - bar.height(), 78, bar.height());
    let mut buf = Buffer::empty(panel_area);
    bar.render(bar_area, &mut buf, &termide_theme::Theme::default(), true);
    let (row, start) = (bar_area.y..bar_area.bottom())
        .find_map(|y| {
            let cells: Vec<String> = (0..80).map(|x| buf[(x, y)].symbol().to_string()).collect();
            (0..cells.len() - 6)
                .find(|&x| cells[x..x + 6].concat() == "needle")
                .map(|x| (y, x as u16))
        })
        .expect("the find field is drawn");
    let at = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    term.on_mouse(
        at(MouseEventKind::Down(MouseButton::Left), start + 1, row),
        panel_area,
    );
    term.on_mouse(
        at(MouseEventKind::Drag(MouseButton::Left), start + 4, 5),
        panel_area,
    );
    assert_eq!(
        term.find_bar.as_ref().unwrap().selected_text().as_deref(),
        Some("eed")
    );
    assert!(!term.selection_drag_active, "no terminal selection began");
    term.on_mouse(
        at(MouseEventKind::Up(MouseButton::Left), start + 4, 5),
        panel_area,
    );
    assert!(term.read_screen().selection_start.is_none());
}
