use super::*;
use std::io::Write;
use termide_core::Searchable;

/// A program that stops reading its input (here the holder, which reads
/// nothing) must not freeze the UI: typing and pasting far past the PTY
/// buffer return at once, and so does closing the panel.
#[test]
fn input_to_a_program_that_does_not_read_never_blocks() {
    let Ok((mut term, _device)) = Terminal::new_for_device(10, 40, "app") else {
        return; // No PTY available.
    };
    let start = std::time::Instant::now();
    let text = "x".repeat(64 * 1024);
    for _ in 0..16 {
        term.paste_text(&text).unwrap();
        term.send_input(b"typed").unwrap();
    }
    assert!(
        start.elapsed() < std::time::Duration::from_secs(1),
        "input waited for the program: {:?}",
        start.elapsed()
    );
    let start = std::time::Instant::now();
    drop(term);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(2),
        "closing waited for the program: {:?}",
        start.elapsed()
    );
}

/// A background job (`sleep 999 &`) holds the terminal open after the
/// shell is gone; closing the panel hangs it up, as closing a terminal
/// window does, so neither the job nor the panel's reader lives on.
#[test]
fn closing_ends_a_background_job_of_the_shell() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("job.pid");
    let Ok(mut term) = Terminal::new_with_shell(10, 40, "/bin/bash", None) else {
        return; // No PTY or no bash.
    };
    term.send_input(format!("sleep 999 & echo $! > '{}'\r", pid_file.display()).as_bytes())
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let job = loop {
        let pid = std::fs::read_to_string(&pid_file).ok();
        if let Some(pid) = pid.and_then(|p| p.trim().parse::<i32>().ok()) {
            break Pid::from_raw(pid);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the job never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let reader_alive = Arc::clone(&term.is_alive);
    drop(term);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while (signal::kill(job, None).is_ok() || *reader_alive.lock().unwrap())
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let job_left = signal::kill(job, None).is_ok();
    if job_left {
        let _ = signal::kill(job, Signal::SIGKILL);
    }
    assert!(!job_left, "the background job outlived the panel");
    assert!(
        !*reader_alive.lock().unwrap(),
        "the reader outlived the panel"
    );
}

/// A program that ignores the hang-up keeps the closing panel waiting
/// for none of it: the later signals and the wait run on their own
/// thread, and the program still ends and is reaped.
#[test]
fn closing_waits_on_its_own_thread_for_a_program_ignoring_the_hang_up() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "trap '' HUP; echo ready; sleep 999".into(),
    ];
    let Ok(term) = Terminal::new_with_program(10, 40, &argv, None, &[]) else {
        return; // No PTY available.
    };
    let pid = Pid::from_raw(term.child_pid().unwrap() as i32);
    // The trap is set once the program says so.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let first_line = |term: &Terminal| -> String {
        term.screen
            .read()
            .unwrap()
            .get_line_by_absolute(0)
            .map(|cells| cells.iter().map(|c| c.ch).collect())
            .unwrap_or_default()
    };
    while !first_line(&term).contains("ready") {
        assert!(std::time::Instant::now() < deadline, "never started");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let start = std::time::Instant::now();
    drop(term);
    assert!(
        start.elapsed() < std::time::Duration::from_millis(50),
        "closing waited for the program: {:?}",
        start.elapsed()
    );

    wait_for_closing_terminals(std::time::Duration::from_secs(5));
    assert_eq!(signal::kill(pid, None), Err(nix::errno::Errno::ESRCH));
}

/// A command line holding a control character is never typed, so a
/// name the quoting of the shell could not escape cannot press keys.
#[test]
fn a_command_with_control_characters_is_not_typed() {
    let Ok((mut term, device)) = Terminal::new_for_device(10, 40, "app") else {
        return; // No PTY available.
    };
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&device)
        .unwrap();
    assert!(term.send_command("cd 'x\u{15}touch /tmp/pwned\r'").is_err());
    // The user is told, not left wondering why nothing happened.
    let refused = termide_i18n::t().terminal_control_chars_refused_fmt("sh");
    let events = term.tick();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, PanelEvent::ShowError(m) if *m == refused))
            .count(),
        1,
        "{events:?}"
    );
    assert!(!term
        .tick()
        .iter()
        .any(|e| matches!(e, PanelEvent::ShowError(_))));
    term.send_command("echo ok").unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(tty), &mut line).unwrap();
    assert_eq!(line.trim_end(), "echo ok");
    term.kill_processes();
}

/// A program that exits on its own is reaped while the panel is still
/// open, instead of lingering as a zombie until the panel is dropped.
#[test]
fn a_program_that_exits_is_reaped() {
    let argv = ["/bin/sh".to_string(), "-c".into(), "exit 0".into()];
    let Ok(term) = Terminal::new_with_program(10, 40, &argv, None, &[]) else {
        return; // No PTY available.
    };
    let pid = Pid::from_raw(term.child_pid().unwrap() as i32);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    // `kill(pid, 0)` still succeeds for a zombie; ESRCH means reaped.
    while signal::kill(pid, None).is_ok() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(signal::kill(pid, None), Err(nix::errno::Errno::ESRCH));
    assert!(!term.is_alive());
    drop(term);
}

/// What another process writes to the device shows in the panel, and the
/// panel's input goes to whoever reads the device — the holder reads none.
#[test]
fn a_device_terminal_shows_what_is_written_to_its_device() {
    let Ok((mut term, device)) = Terminal::new_for_device(10, 40, "app") else {
        return; // No PTY available.
    };
    assert!(device.to_string_lossy().starts_with("/dev/"), "{device:?}");
    assert!(term.child_pid().is_some());
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&device)
        .unwrap();
    tty.write_all(b"from the program\r\n").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let shown = loop {
        let text: String = term
            .screen
            .read()
            .unwrap()
            .get_line_by_absolute(0)
            .map(|cells| cells.iter().map(|c| c.ch).collect())
            .unwrap_or_default();
        if text.contains("from the program") || std::time::Instant::now() > deadline {
            break text;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(shown.contains("from the program"), "{shown:?}");

    term.send_input(b"typed\n").unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(tty), &mut line).unwrap();
    assert_eq!(line.trim_end(), "typed");
    term.kill_processes();
}

/// A synchronized update that never ends (the program died mid-frame)
/// holds the previous frame only until its time limit, then the panel
/// asks for one redraw and shows what the program wrote.
#[test]
fn a_stalled_synchronized_update_is_shown_after_its_timeout() {
    let Ok((mut term, _device)) = Terminal::new_for_device(5, 20, "app") else {
        return; // No PTY available.
    };
    let theme = termide_theme::Theme::default();
    let asks_redraw = |term: &mut Terminal| {
        term.tick()
            .iter()
            .any(|e| matches!(e, PanelEvent::NeedsRedraw))
    };
    let first_row = |term: &mut Terminal| -> String {
        let (lines, _, _) = term.get_display_lines(false, &theme);
        lines[0].spans.iter().map(|s| s.content.as_ref()).collect()
    };
    assert!(!first_row(&mut term).contains("frame"));

    {
        let mut screen = term.screen.write().unwrap();
        screen.sync_output = true;
        screen.sync_output_since = Some(std::time::Instant::now());
        for ch in "frame".chars() {
            screen.put_char(ch);
        }
        screen.dirty = true;
    }
    assert!(!first_row(&mut term).contains("frame"), "frame shown early");
    assert!(!asks_redraw(&mut term));

    term.screen.write().unwrap().sync_output_since =
        std::time::Instant::now().checked_sub(terminal::SYNC_OUTPUT_TIMEOUT);
    assert!(asks_redraw(&mut term));
    assert!(!asks_redraw(&mut term), "redraw asked twice");
    assert!(first_row(&mut term).contains("frame"));
    term.kill_processes();
}

/// The terminal's rows as drawn.
fn drawn(term: &mut Terminal) -> Vec<String> {
    let (lines, _, _) = term.get_display_lines(false, &termide_theme::Theme::default());
    lines
        .iter()
        .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect()
}

/// A 5-row terminal that printed `line 0` to `line 49`.
fn after_fifty_lines() -> Option<(Terminal, std::path::PathBuf)> {
    let (mut term, device) = Terminal::new_for_device(5, 20, "app").ok()?;
    let mut config = Config::default();
    config.normalize();
    term.hotkeys = build_terminal_hotkey_table(&config);
    {
        let mut screen = term.screen.write().unwrap();
        for n in 0..50 {
            for ch in format!("line {n}").chars() {
                screen.put_char(ch);
            }
            screen.newline();
            screen.carriage_return();
        }
        screen.dirty = true;
    }
    Some((term, device))
}

/// Presses Shift with `code`.
fn shift(term: &mut Terminal, code: crossterm::event::KeyCode) {
    let key = crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::SHIFT);
    term.handle_key(termide_core::KeyChord::identity(key));
}

/// Jumping to the top of the history and back shows it at once, though the
/// program wrote nothing meanwhile.
#[test]
fn jumping_to_either_end_of_the_history_redraws() {
    let Some((mut term, _device)) = after_fifty_lines() else {
        return; // No PTY available.
    };
    let bottom = drawn(&mut term);
    assert!(bottom[0].starts_with("line 46"), "{bottom:?}");
    shift(&mut term, crossterm::event::KeyCode::Home);
    let top = drawn(&mut term);
    assert!(top[0].starts_with("line 0"), "{top:?}");
    shift(&mut term, crossterm::event::KeyCode::End);
    assert_eq!(drawn(&mut term), bottom);
}

/// A frame looks only at the matches on its rows, and keeps which of them is
/// the current one.
#[test]
fn a_frame_takes_only_the_matches_on_its_rows() {
    let search = TerminalSearchState {
        matches: vec![(1, 0, 4), (3, 0, 4), (3, 6, 2), (4, 1, 1), (9, 0, 4)],
        current_match: Some(2),
    };
    let on = search.matches_on(2..5);
    assert_eq!(on.len(), 2);
    assert_eq!(on[&3], [(0, 4, false), (6, 8, true)]);
    assert_eq!(on[&4], [(1, 2, false)]);
    assert!(search.matches_on(5..9).is_empty());
}

/// With a search open an unchanged frame is reused, and a step to another
/// match, a scroll and closing the search each draw a new one.
#[test]
fn an_open_search_reuses_an_unchanged_frame() {
    let Some((mut term, _device)) = after_fifty_lines() else {
        return; // No PTY available.
    };
    // The default theme draws the current match like the others.
    let theme = termide_theme::Theme {
        accented_fg: ratatui::style::Color::Red,
        ..Default::default()
    };
    let frame = |term: &mut Terminal| term.get_display_lines(false, &theme).0;
    term.start_search("line".to_string(), false, false);
    let first = frame(&mut term);
    assert!(Arc::ptr_eq(&first, &frame(&mut term)));

    term.search_prev();
    let stepped = frame(&mut term);
    assert_ne!(first, stepped, "the current match moved");

    shift(&mut term, crossterm::event::KeyCode::Home);
    let top = frame(&mut term);
    assert_ne!(stepped, top, "the view moved");

    term.close_search();
    assert_ne!(top, frame(&mut term), "the highlight went");
}
