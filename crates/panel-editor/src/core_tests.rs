//! Tests for `Editor`'s Panel-trait command handling and large-file behavior.

use super::*;
use std::io::Write;
use tempfile::NamedTempFile;
use termide_core::{CommandResult, Panel, PanelCommand};

fn create_editor_with_content(content: &str) -> (Editor, NamedTempFile) {
    let mut file = NamedTempFile::new().unwrap();
    write!(file, "{}", content).unwrap();
    let editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();
    (editor, file)
}

#[test]
fn test_handle_command_get_modification_status_new_editor() {
    let mut editor = Editor::new();
    let result = editor.handle_command(PanelCommand::GetModificationStatus);

    if let CommandResult::ModificationStatus {
        is_modified,
        has_external_change,
    } = result
    {
        assert!(!is_modified);
        assert!(!has_external_change);
    } else {
        panic!("Expected ModificationStatus result");
    }
}

#[test]
fn test_handle_command_get_modification_status_after_edit() {
    let (mut editor, _file) = create_editor_with_content("hello");

    // Insert text to modify buffer
    let _ = editor.insert_char('x');

    let result = editor.handle_command(PanelCommand::GetModificationStatus);
    if let CommandResult::ModificationStatus {
        is_modified,
        has_external_change,
    } = result
    {
        assert!(is_modified);
        assert!(!has_external_change);
    } else {
        panic!("Expected ModificationStatus result");
    }
}

#[test]
fn test_handle_command_save_new_editor() {
    let mut editor = Editor::new();
    // New editor without file path should fail to save
    assert!(editor.save().is_err());
}

#[test]
fn test_handle_command_save_with_file() {
    let (mut editor, _file) = create_editor_with_content("original");

    // Modify and save
    let _ = editor.insert_char('!');
    assert!(matches!(editor.save(), Ok(None)));

    // Check modification status after save
    let result = editor.handle_command(PanelCommand::GetModificationStatus);
    if let CommandResult::ModificationStatus { is_modified, .. } = result {
        assert!(!is_modified);
    }
}

#[test]
fn test_handle_command_reload() {
    let (mut editor, mut file) = create_editor_with_content("original");

    // Modify file externally
    write!(file, "modified content").unwrap();

    let result = editor.handle_command(PanelCommand::Reload);
    assert!(result.needs_redraw());
}

#[test]
fn test_handle_command_not_applicable() {
    let mut editor = Editor::new();

    // Commands not applicable to Editor should return None
    let result = editor.handle_command(PanelCommand::SetFsWatchRoot {
        root: None,
        is_git_repo: false,
    });
    assert!(matches!(result, CommandResult::None));
}

#[test]
fn test_editor_panel_trait_title() {
    let editor = Editor::new();
    assert_eq!(editor.title(), termide_i18n::t().editor_untitled());

    let (editor, _file) = create_editor_with_content("test");
    // Title should be the filename
    assert!(editor.title().ends_with(".tmp") || !editor.title().is_empty());
}

#[test]
fn test_editor_panel_trait_needs_close_confirmation() {
    let editor = Editor::new();
    // New unmodified editor doesn't need confirmation
    assert!(editor.needs_close_confirmation().is_none());

    let (mut editor, _file) = create_editor_with_content("hello");
    let _ = editor.insert_char('x');
    // Modified editor needs confirmation
    assert!(editor.needs_close_confirmation().is_some());
}

// === Large file handling tests ===

fn create_large_file(line_count: usize) -> (Editor, NamedTempFile) {
    let mut file = NamedTempFile::new().unwrap();
    for i in 0..line_count {
        writeln!(
            file,
            "Line {}: content with some text for testing large file behavior",
            i + 1
        )
        .unwrap();
    }
    file.flush().unwrap();
    let editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();
    (editor, file)
}

#[test]
fn test_large_file_load_10k_lines() {
    let (editor, _file) = create_large_file(10_000);
    // writeln! adds trailing newline, so we get one extra empty line
    assert!(editor.buffer.line_count() >= 10_000);
    assert_eq!(editor.cursor.line, 0);
    assert_eq!(editor.cursor.column, 0);
}

#[test]
fn test_large_file_viewport_navigation() {
    let (mut editor, _file) = create_large_file(10_000);
    editor.viewport.resize(80, 24);

    // Initial state
    assert_eq!(editor.viewport().top_line, 0);
    assert!(editor.viewport().is_line_visible(0));
    assert!(!editor.viewport().is_line_visible(30));

    // Navigate to middle of file
    editor.cursor.line = 4999;
    editor.cursor.column = 0;
    editor
        .viewport
        .ensure_cursor_visible(&editor.cursor, editor.buffer.line_count());
    assert!(editor.viewport().is_cursor_visible(&editor.cursor));
    assert_eq!(editor.cursor.line, 4999);

    // Navigate to end
    editor.cursor.line = 9999;
    editor.cursor.column = 0;
    editor
        .viewport
        .ensure_cursor_visible(&editor.cursor, editor.buffer.line_count());
    assert_eq!(editor.cursor.line, 9999);
    assert!(editor.viewport().is_cursor_visible(&editor.cursor));
}

#[test]
fn test_large_file_cursor_movement() {
    let (mut editor, _file) = create_large_file(10_000);
    editor.viewport.resize(80, 24);

    // Move down page by page
    for _ in 0..100 {
        editor.page_down();
    }
    // Should be around line 2400+ (100 pages * ~24 lines)
    assert!(editor.cursor.line > 2000);

    // Move to end
    editor.move_to_document_end();
    // Should be at last line (buffer may have trailing empty line)
    assert_eq!(editor.cursor.line, editor.buffer.line_count() - 1);

    // Move to start
    editor.move_to_document_start();
    assert_eq!(editor.cursor.line, 0);
}

#[test]
fn test_large_file_edit_at_various_positions() {
    let (mut editor, _file) = create_large_file(1_000);
    editor.viewport.resize(80, 24);

    // Edit at beginning
    let _ = editor.insert_char('A');
    assert_eq!(editor.buffer.line(0).unwrap().chars().next().unwrap(), 'A');

    // Edit at middle
    editor.cursor.line = 499;
    editor.cursor.column = 0;
    let _ = editor.insert_char('M');
    assert!(editor.buffer.line(499).unwrap().starts_with('M'));

    // Edit at end
    editor.cursor.line = 999;
    editor.cursor.column = 0;
    let _ = editor.insert_char('Z');
    assert!(editor.buffer.line(999).unwrap().starts_with('Z'));

    // Verify buffer is modified
    assert!(editor.buffer.is_modified());
}

#[test]
fn test_large_file_undo_redo() {
    let (mut editor, _file) = create_large_file(1_000);

    // Make several edits
    let _ = editor.insert_char('X');
    editor.cursor.line = 499;
    editor.cursor.column = 0;
    let _ = editor.insert_char('Y');
    editor.cursor.line = 999;
    editor.cursor.column = 0;
    let _ = editor.insert_char('Z');

    // Undo all
    let _ = editor.buffer.undo();
    let _ = editor.buffer.undo();
    let _ = editor.buffer.undo();

    // Buffer should not be modified after full undo
    // (assuming we undid all changes)
    let first_line = editor.buffer.line(0).unwrap();
    assert!(first_line.starts_with("Line 1:"));
}

#[test]
fn test_large_file_search() {
    let (mut editor, _file) = create_large_file(1_000);

    // Search for a line in the middle
    editor.start_search("Line 500:".to_string(), false, false);
    editor.search_next();

    // Cursor should move to line 500 (0-indexed: line 499)
    assert_eq!(editor.cursor.line, 499);
}

#[test]
fn test_large_file_scroll_performance() {
    let (mut editor, _file) = create_large_file(50_000);
    editor.viewport.resize(80, 24);

    // Rapid scrolling should be efficient
    let start = std::time::Instant::now();
    for _ in 0..1000 {
        editor.viewport.scroll_down(10, editor.buffer.line_count());
    }
    let scroll_time = start.elapsed();

    // Should complete in reasonable time (< 100ms for 50K lines)
    assert!(
        scroll_time.as_millis() < 100,
        "Scrolling took too long: {:?}",
        scroll_time
    );

    // Verify we actually scrolled
    assert!(editor.viewport().top_line > 0);
}

#[test]
fn open_php_file_renders_with_colors() {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;
    use std::collections::HashSet;

    // Real file-manager path: a .php file on disk opened via
    // `open_file_with_config` (which sets syntax from the extension), then
    // rendered through `render_content` under a light theme.
    let src =
        "<!DOCTYPE html>\n<html>\n<body>\n<?php\n$name = \"Ivan\";\necho $name;\n?>\n</body>\n";
    let file = tempfile::Builder::new().suffix(".php").tempfile().unwrap();
    std::fs::write(file.path(), src).unwrap();

    let mut editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();
    assert_eq!(
        editor.render_cache.highlight.current_syntax(),
        Some("php"),
        "open path should detect php from the .php extension"
    );

    let theme = *termide_theme::Theme::get_by_name("github-light");
    editor
        .render_cache
        .highlight
        .set_palette(termide_highlight::syntax_palette(
            theme.syntax,
            theme.is_light_theme(),
        ));
    editor.render_cache.highlight.set_default_fg(theme.fg);

    let config = termide_config::Config::default();
    let area = Rect::new(0, 0, 80, 20);
    let mut buf = Buffer::empty(area);
    editor.render_content(area, &mut buf, &theme, &config, true, None);

    let mut colors: HashSet<Color> = HashSet::new();
    for y in 0..area.height {
        for x in 0..area.width {
            if let Some(c) = buf.cell((x, y)) {
                if c.symbol() != " " {
                    colors.insert(c.fg);
                }
            }
        }
    }
    assert!(
        colors.len() > 1,
        "expected highlighting via the real open path, saw {colors:?}"
    );
}

#[test]
fn count_virtual_rows_counts_deletion_markers() {
    let (mut editor, _file) = create_editor_with_content("a\nb\nc\n");

    // Seed an in-memory HEAD where two lines were later deleted (after line 0
    // and after line 1), producing two deletion markers, without touching git.
    let mut cache = termide_git::GitDiffCache::new();
    cache.set_original_content(Some("a\nx\nb\ny\nc\n".to_string()));
    cache.update_from_buffer("a\nb\nc\n").unwrap();
    assert_eq!(
        cache.deletion_marker_count(),
        2,
        "setup: two markers expected"
    );
    editor.git.diff_cache = Some(cache);

    // The helper only counts markers when git diff is enabled in the config.
    let mut cfg = termide_config::Config::default();
    cfg.editor.show_git_diff = true;
    editor.render_cache.config = std::sync::Arc::new(cfg);

    // Markers sit after lines 0 and 1; the range [0, 3) covers both → 2 rows,
    // which is the offset the blame annotation must add to land on the cursor
    // line. A range past the marker lines counts nothing.
    assert_eq!(editor.count_virtual_rows_between(0, 3, 80), 2);
    assert_eq!(editor.count_virtual_rows_between(2, 3, 80), 0);
}

#[test]
fn a_base_text_marks_the_lines_changed_outside_git() {
    // A temp file lies outside any repository: git has no original for it.
    let (mut editor, _file) = create_editor_with_content("a\nB\nc\nd\n");
    editor.set_base_text(Some("a\nb\nc\n".to_string()));
    let cache = editor.git.diff_cache.as_ref().unwrap();
    assert_eq!(cache.get_line_status(1), termide_git::LineStatus::Modified);
    assert_eq!(cache.get_line_status(3), termide_git::LineStatus::Added);

    editor.set_base_text(None);
    let cache = editor.git.diff_cache.as_ref().unwrap();
    assert_eq!(
        cache.get_line_status(1),
        termide_git::LineStatus::Unchanged,
        "taken back"
    );
}

#[test]
fn backspace_word_deletes_previous_word() {
    let (mut editor, _f) = create_editor_with_content("hello world");
    editor.cursor = termide_buffer::Cursor::at(0, 11); // end of "world"
    editor.handle_delete_key(|e| e.backspace_word()).unwrap();
    assert_eq!(editor.buffer.text(), "hello ");
}

#[test]
fn backspace_word_at_start_is_noop() {
    let (mut editor, _f) = create_editor_with_content("abc");
    editor.cursor = termide_buffer::Cursor::at(0, 0);
    editor.handle_delete_key(|e| e.backspace_word()).unwrap();
    assert_eq!(editor.buffer.text(), "abc");
}

#[test]
fn delete_word_forward_deletes_next_word() {
    let (mut editor, _f) = create_editor_with_content("hello world");
    editor.cursor = termide_buffer::Cursor::at(0, 0); // start of "hello"
    editor.handle_delete_key(|e| e.delete_word()).unwrap();
    // Forward word delete removes up to the start of the next word.
    assert_eq!(editor.buffer.text(), "world");
}

#[test]
fn select_line_spans_whole_line() {
    let (editor, _f) = create_editor_with_content("hello world\nsecond");
    let cur = termide_buffer::Cursor::at(0, 3);
    let (sel, new_cur) = crate::selection::select_line(&editor.buffer, &cur).unwrap();
    assert_eq!(sel.start().column, 0);
    assert_eq!(new_cur.column, 11); // end of "hello world"
}

/// Dragging the scrollbar thumb must move the *content*, not just the thumb.
/// The viewport snaps back to the cursor on every render unless the scroll is
/// detached from it — wheel scrolling detaches, so the thumb drag must too.
#[test]
fn set_scroll_offset_moves_the_content_not_just_the_thumb() {
    use ratatui::{buffer::Buffer, layout::Rect};

    let content: String = (0..200).map(|i| format!("line{i}\n")).collect();
    let (mut editor, _f) = create_editor_with_content(&content);
    let theme = *termide_theme::Theme::get_by_name("github-light");
    let config = termide_config::Config::default();
    let area = Rect::new(0, 0, 40, 10);

    let mut buf = Buffer::empty(area);
    editor.render_content(area, &mut buf, &theme, &config, true, None);

    editor.handle_command(PanelCommand::SetScrollOffset {
        axis: termide_core::ScrollAxis::Vertical,
        offset: 50,
    });
    editor.render_content(area, &mut buf, &theme, &config, true, None);

    assert_eq!(
        editor.viewport.top_line, 50,
        "render snapped the viewport back to the cursor"
    );
    let first_row: String = (0..area.width)
        .map(|x| buf[(x, 0)].symbol().to_string())
        .collect();
    assert!(
        first_row.contains("line50"),
        "content did not follow the scroll offset: {first_row:?}"
    );
}

/// Push the file's mtime past what the editor recorded, so a rewrite within
/// the same clock tick still counts as newer.
fn rewrite_later(file: &NamedTempFile, content: &str) {
    std::fs::write(file.path(), content).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    file.as_file().set_modified(later).unwrap();
}

/// A git fetch, pull or push reloads every panel; unsaved work must survive it.
#[test]
fn reload_keeps_unsaved_work_and_flags_a_changed_file() {
    let (mut editor, file) = create_editor_with_content("hello");
    let _ = editor.insert_char('x');
    let edited = editor.buffer().text();

    let _ = editor.handle_command(PanelCommand::Reload);
    assert_eq!(editor.buffer().text(), edited);
    assert!(editor.buffer().is_modified());
    assert!(!editor.has_external_change());

    rewrite_later(&file, "pulled");
    let _ = editor.handle_command(PanelCommand::Reload);
    assert_eq!(editor.buffer().text(), edited);
    assert!(editor.buffer().is_modified());
    assert!(editor.has_external_change());
}

#[test]
fn reload_brings_a_clean_buffer_up_to_the_file() {
    let (mut editor, file) = create_editor_with_content("hello");
    rewrite_later(&file, "pulled");
    let result = editor.handle_command(PanelCommand::Reload);
    assert!(result.needs_redraw());
    assert_eq!(editor.buffer().text(), "pulled");
    assert!(!editor.buffer().is_modified());
}

#[test]
fn a_clean_buffer_follows_the_file_on_disk_and_keeps_its_place() {
    let (mut editor, file) = create_editor_with_content("a\nb\nc\nd\ne\nf\n");
    editor.cursor.line = 4;
    editor.cursor.column = 1;
    editor.viewport.top_line = 3;

    rewrite_later(&file, "a\nb\nc2\n");
    let result = editor.handle_command(PanelCommand::OnFsUpdate {
        changed_path: file.path(),
    });
    assert!(result.needs_redraw());

    assert_eq!(editor.buffer().text(), "a\nb\nc2\n");
    assert!(!editor.has_external_change());
    assert!(!editor.buffer().is_modified());
    // Clamped to the shorter file rather than reset to the top.
    let last = editor.buffer().line_count() - 1;
    assert_eq!(editor.cursor.line, last);
    assert!(editor.viewport.top_line <= last);

    // A rewrite that keeps the line leaves the cursor exactly where it was.
    editor.cursor.line = 1;
    editor.cursor.column = 1;
    rewrite_later(&file, "a\nbb\nc3\n");
    editor.handle_command(PanelCommand::OnFsUpdate {
        changed_path: file.path(),
    });
    assert_eq!(editor.buffer().text(), "a\nbb\nc3\n");
    assert_eq!((editor.cursor.line, editor.cursor.column), (1, 1));
}

#[test]
fn a_buffer_with_unsaved_work_keeps_it_and_flags_the_conflict() {
    let (mut editor, file) = create_editor_with_content("a\nb\n");
    editor.insert_text("x").unwrap();
    assert!(editor.buffer().is_modified());

    rewrite_later(&file, "a\nb\nc\n");
    editor.handle_command(PanelCommand::OnFsUpdate {
        changed_path: file.path(),
    });

    assert!(editor.has_external_change());
    assert!(editor.buffer().text().starts_with("xa\nb\n"));
    assert!(editor.buffer().is_modified());
}

fn set_read_only(file: &NamedTempFile, read_only: bool) {
    let mut permissions = file.as_file().metadata().unwrap().permissions();
    permissions.set_readonly(read_only);
    std::fs::set_permissions(file.path(), permissions).unwrap();
}

fn permission_changed(editor: &mut Editor, file: &NamedTempFile) {
    editor.handle_command(PanelCommand::OnFsUpdate {
        changed_path: file.path(),
    });
}

/// `p4 edit` makes a file writable and `p4 revert` read-only again, without
/// touching its contents: the editor follows, and `Ctrl+E` holds until the
/// permission changes next.
#[test]
fn an_editor_follows_the_file_write_permission() {
    let file = NamedTempFile::new().unwrap();
    set_read_only(&file, true);
    let mut editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();
    assert!(editor.is_read_only());

    set_read_only(&file, false);
    permission_changed(&mut editor, &file);
    assert!(!editor.is_read_only());

    set_read_only(&file, true);
    permission_changed(&mut editor, &file);
    assert!(editor.is_read_only());

    // Made editable by hand, it stays so while the permission does not move.
    editor.config.read_only = false;
    permission_changed(&mut editor, &file);
    assert!(!editor.is_read_only());
    set_read_only(&file, false);
}

/// With plugins that open files for edit, `Ctrl+E` on a file that is
/// read-only on disk, or back off on a writable one, saved or not, is handed
/// to the app instead of toggling; without them it toggles as ever.
#[test]
fn ctrl_e_goes_to_the_plugins_behind_the_gate() {
    let file = NamedTempFile::new().unwrap();
    set_read_only(&file, true);
    let mut editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();

    editor.set_edit_gate(true);
    assert!(!editor.toggle_read_only());
    assert!(editor.is_read_only(), "left to the plugins");
    assert_eq!(editor.take_gated_edit(), Some(true));
    assert_eq!(editor.take_gated_edit(), None, "taken once");

    // No plugin made it writable: the app turns editing on as Ctrl+E would.
    editor.set_editable(true);
    assert!(!editor.is_read_only());
    // Still read-only on disk: back to viewing is the editor's own business.
    assert!(!editor.toggle_read_only());
    assert!(editor.is_read_only());
    assert_eq!(editor.take_gated_edit(), None);

    // Writable on disk: turning editing off asks the plugins.
    set_read_only(&file, false);
    editor.set_editable(true);
    assert!(!editor.toggle_read_only());
    assert!(!editor.is_read_only(), "left to the plugins");
    assert_eq!(editor.take_gated_edit(), Some(false));
    editor.set_editable(false);
    assert!(editor.is_read_only());

    // Unsaved work too: they ask what to do with it.
    editor.set_editable(true);
    let _ = editor.insert_char('x');
    assert!(!editor.toggle_read_only());
    assert!(!editor.is_read_only());
    assert_eq!(editor.take_gated_edit(), Some(false));
    editor.set_editable(false);

    editor.set_edit_gate(false);
    set_read_only(&file, true);
    assert!(!editor.toggle_read_only());
    assert!(!editor.is_read_only());
    assert_eq!(editor.take_gated_edit(), None);
    set_read_only(&file, false);
}

/// Turning editing off over unsaved work in a file is the app's to ask
/// about: the editor stays editable until it is answered. A saved file, or
/// a buffer without a file, switches at once.
#[test]
fn ctrl_e_over_unsaved_work_asks_first() {
    let file = NamedTempFile::new().unwrap();
    let mut editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();
    assert!(!editor.is_read_only());
    let _ = editor.insert_char('x');
    assert!(editor.toggle_read_only(), "the app asks");
    assert!(!editor.is_read_only());
    assert_eq!(editor.take_gated_edit(), None);

    editor.set_editable(false);
    assert!(
        !editor.toggle_read_only(),
        "back to editing needs no question"
    );
    assert!(!editor.is_read_only());

    let mut scratch = Editor::new();
    let _ = scratch.insert_char('x');
    assert!(!scratch.toggle_read_only());
    assert!(scratch.is_read_only());
}

#[test]
fn unsaved_work_is_not_made_read_only() {
    let (mut editor, file) = create_editor_with_content("a\n");
    editor.insert_text("x").unwrap();

    set_read_only(&file, true);
    permission_changed(&mut editor, &file);
    assert!(!editor.is_read_only());
    set_read_only(&file, false);
}

#[test]
fn a_view_only_editor_stays_read_only_when_the_file_becomes_writable() {
    let file = NamedTempFile::new().unwrap();
    set_read_only(&file, true);
    let mut editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::view_only())
            .unwrap();

    set_read_only(&file, false);
    permission_changed(&mut editor, &file);
    assert!(editor.is_read_only());
}

/// A TAB (or any control character) in a line must not reach a cell: the
/// host terminal would move its cursor to the next tab stop and every cell
/// written after it would land off by the difference (#55). A TAB is drawn
/// as blanks up to its tab stop, any other control character as one blank.
#[test]
fn control_characters_never_reach_the_frame() {
    use ratatui::{buffer::Buffer, layout::Rect};

    for word_wrap in [false, true] {
        let (mut editor, _file) = create_editor_with_content("\tname = 1,\r\nx\u{1b}y\r\n");
        editor.config.word_wrap = word_wrap;
        let theme = *termide_theme::Theme::get_by_name("github-light");
        let config = termide_config::Config::default();
        let area = Rect::new(0, 0, 40, 5);
        let mut buf = Buffer::empty(area);
        editor.render_content(area, &mut buf, &theme, &config, true, None);

        let row = |y: u16| -> String { (0..area.width).map(|x| buf[(x, y)].symbol()).collect() };
        for y in 0..area.height {
            assert!(
                !row(y).contains(char::is_control),
                "word_wrap={word_wrap}: row {y} carries a control character: {:?}",
                row(y)
            );
        }
        let first = row(0);
        let name_col = first.find("name").expect("line text rendered");
        assert_eq!(
            &first[name_col - 1..name_col],
            " ",
            "word_wrap={word_wrap}: the TAB is drawn blank: {first:?}"
        );
        assert!(
            row(1).contains("x y"),
            "word_wrap={word_wrap}: ESC becomes a blank: {:?}",
            row(1)
        );
    }
}

#[test]
fn a_click_in_the_find_bar_places_its_cursor_and_a_drag_selects() {
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::{buffer::Buffer, layout::Rect};
    use termide_core::RenderContext;

    let (mut editor, _file) = create_editor_with_content("hello\n");
    editor.open_find_bar(false);
    let typed = |editor: &mut Editor, c| {
        editor.handle_find_bar_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    };
    for c in "needle".chars() {
        typed(&mut editor, c);
    }
    let colors = termide_core::ThemeColors::default();
    let ctx = RenderContext {
        theme: &colors,
        config: &termide_core::PanelConfig {
            tab_size: 4,
            word_wrap: false,
            show_line_numbers: false,
            show_hidden_files: false,
        },
        is_focused: true,
        panel_index: 0,
        terminal_width: 60,
        terminal_height: 12,
        border_right_x: Some(59),
        border_left_x: None,
        border_bottom_y: Some(11),
    };
    let area = Rect::new(0, 0, 60, 12);
    let mut buf = Buffer::empty(area);
    Panel::render(&mut editor, area, &mut buf, &ctx);
    let (row, start) = (0..area.height)
        .find_map(|y| {
            // Cells, not bytes: the row holds multi-byte glyphs such as `›`.
            let cells: Vec<String> = (0..area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect();
            (0..cells.len().saturating_sub(6))
                .find(|&x| cells[x..x + 6].concat() == "needle")
                .map(|x| (y, x as u16))
        })
        .expect("the find field is drawn");
    let at = |kind, column| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let panel_area = Rect::new(0, 0, 62, 14);

    // A click after the "n" places the cursor there.
    Panel::handle_mouse(
        &mut editor,
        at(MouseEventKind::Down(MouseButton::Left), start + 1),
        panel_area,
    );
    Panel::handle_mouse(
        &mut editor,
        at(MouseEventKind::Up(MouseButton::Left), start + 1),
        panel_area,
    );
    typed(&mut editor, 'X');
    assert_eq!(editor.find_bar.as_ref().unwrap().find_text(), "nXeedle");

    // A drag back over "Xee" selects it, and typing replaces the selection.
    // (It starts at the other end: a quick second press where the first
    // landed would be a double click.)
    Panel::handle_mouse(
        &mut editor,
        at(MouseEventKind::Down(MouseButton::Left), start + 4),
        panel_area,
    );
    Panel::handle_mouse(
        &mut editor,
        at(MouseEventKind::Drag(MouseButton::Left), start + 1),
        panel_area,
    );
    Panel::handle_mouse(
        &mut editor,
        at(MouseEventKind::Up(MouseButton::Left), start + 1),
        panel_area,
    );
    typed(&mut editor, 'Y');
    assert_eq!(editor.find_bar.as_ref().unwrap().find_text(), "nYdle");
}

/// Render `content` into a `width`-column frame and return its rows with the
/// line-number gutter cut off.
fn rendered_text_rows(editor: &mut Editor, width: u16, height: u16) -> Vec<String> {
    use ratatui::{buffer::Buffer, layout::Rect};

    let theme = *termide_theme::Theme::get_by_name("github-light");
    let config = termide_config::Config::default();
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    editor.render_content(area, &mut buf, &theme, &config, true, None);
    let gutter = crate::rendering::line_number_width(editor.buffer.line_count()) as u16;
    (0..height)
        .map(|y| (gutter..width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

/// A TAB reaches the next multiple of the tab size, with and without word
/// wrap, and follows a per-editor tab size change.
#[test]
fn tabs_expand_to_the_next_tab_stop() {
    for word_wrap in [false, true] {
        let (mut editor, _file) = create_editor_with_content("\tname\nab\tc\n");
        editor.config.word_wrap = word_wrap;
        editor.config.tab_size = 4;
        let rows = rendered_text_rows(&mut editor, 30, 4);
        assert!(
            rows[0].starts_with("    name "),
            "word_wrap={word_wrap}: {rows:?}"
        );
        assert!(
            rows[1].starts_with("ab  c "),
            "word_wrap={word_wrap}: {rows:?}"
        );

        editor.config.tab_size = 8;
        let rows = rendered_text_rows(&mut editor, 30, 4);
        assert!(
            rows[0].starts_with("        name "),
            "word_wrap={word_wrap}: {rows:?}"
        );
        assert!(
            rows[1].starts_with("ab      c "),
            "word_wrap={word_wrap}: {rows:?}"
        );
    }
}

/// Wrap points are measured with tabs expanded, and a tab size change
/// re-wraps lines whose rows were cached with the old one.
#[test]
fn a_tab_size_change_rewraps_the_line() {
    let (mut editor, _file) = create_editor_with_content("ab\tcdefgh\nz\n");
    editor.config.word_wrap = true;
    editor.config.tab_size = 4;
    let gutter = crate::rendering::line_number_width(editor.buffer.line_count()) as u16;
    // Ten content columns: "ab" + a two-column tab + "cdefgh" fill one row.
    let rows = rendered_text_rows(&mut editor, gutter + 10, 4);
    assert_eq!(rows[0], "ab  cdefgh");
    assert!(rows[1].starts_with('z'), "{rows:?}");

    // With tab stops every 8 columns the tab takes six, so the row wraps.
    editor.config.tab_size = 8;
    let rows = rendered_text_rows(&mut editor, gutter + 10, 4);
    assert!(rows[0].starts_with("ab      "), "{rows:?}");
    assert!(rows[1].starts_with("cdefgh"), "{rows:?}");
    assert!(rows[2].starts_with('z'), "{rows:?}");
}

/// Without word wrap the view scrolls by display columns: a cursor past a
/// few tabs is scrolled into view even though its grapheme index is small.
#[test]
fn horizontal_scroll_counts_tab_columns() {
    let (mut editor, _file) = create_editor_with_content("\t\t\t\tabc\n");
    editor.config.word_wrap = false;
    editor.config.tab_size = 4;
    editor.cursor = termide_buffer::Cursor::at(0, 5); // on the "b", column 17
    let gutter = crate::rendering::line_number_width(editor.buffer.line_count()) as u16;
    let rows = rendered_text_rows(&mut editor, gutter + 10, 2);
    assert_eq!(editor.cursor_in_display_columns().column, 17);
    assert_eq!(editor.viewport().left_column, 8);
    // Columns 8..18: the last two tabs, then "ab" with the cursor on "b".
    assert_eq!(rows[0], "        ab");
}

/// Up and down keep the cursor in its screen column across lines indented
/// differently, with and without word wrap: from column 8 on a line indented
/// with spaces the cursor lands on the grapheme drawn there on a tab line.
#[test]
fn vertical_movement_keeps_the_screen_column_across_tabs() {
    for word_wrap in [false, true] {
        let (mut editor, _file) = create_editor_with_content("        xy\n\t\txy\n        xy\n");
        editor.config.word_wrap = word_wrap;
        editor.config.tab_size = 4;
        let gutter = crate::rendering::line_number_width(editor.buffer.line_count()) as u16;
        rendered_text_rows(&mut editor, gutter + 30, 5);
        editor.cursor = termide_buffer::Cursor::at(0, 9); // on "y", column 9

        if word_wrap {
            editor.move_cursor_down_visual();
        } else {
            editor.move_cursor_down();
        }
        assert_eq!(
            (editor.cursor.line, editor.cursor.column),
            (1, 3),
            "word_wrap={word_wrap}: \"y\" after two tabs"
        );

        if word_wrap {
            editor.move_cursor_down_visual();
        } else {
            editor.move_cursor_down();
        }
        assert_eq!(
            (editor.cursor.line, editor.cursor.column),
            (2, 9),
            "word_wrap={word_wrap}: back on the spaces line"
        );
    }
}

/// A diagnostic's underline sits under the text as drawn: its LSP range
/// counts UTF-16 units (an emoji is two), and the tab before it is expanded.
#[test]
fn a_diagnostic_underline_follows_tabs_and_wide_text() {
    use lsp_types::{Diagnostic, Position, Range};

    for word_wrap in [false, true] {
        // "😀" is two columns and two UTF-16 units; the tab then reaches
        // column 4, so "foo" (UTF-16 3..6) is drawn in columns 4..7.
        let (mut editor, _file) = create_editor_with_content("😀\tfoo bar\n");
        editor.config.word_wrap = word_wrap;
        editor.config.tab_size = 4;
        editor.lsp.diagnostics = vec![Diagnostic {
            range: Range::new(Position::new(0, 3), Position::new(0, 6)),
            message: "boom".to_string(),
            ..Default::default()
        }];
        let rows = rendered_text_rows(&mut editor, 40, 4);
        assert!(rows[0].starts_with("😀"), "word_wrap={word_wrap}: {rows:?}");
        assert!(
            rows[1].starts_with("    ~~~ boom"),
            "word_wrap={word_wrap}: {rows:?}"
        );
    }
}

/// The completion popup opens on the row under the cursor, starting at the
/// cursor's column, as drawn: after tabs and with the view scrolled sideways.
#[test]
fn the_completion_popup_opens_under_the_drawn_cursor() {
    use lsp_types::{CompletionItem, CompletionResponse};

    let (mut editor, _file) = create_editor_with_content("\t\tfoo\nbar\n");
    editor.config.word_wrap = false;
    editor.config.tab_size = 4;
    editor.cursor = termide_buffer::Cursor::at(0, 3); // on "o", column 9
    editor.lsp.completion_popup = Some(crate::completion_popup::CompletionPopup::from_response(
        CompletionResponse::Array(vec![CompletionItem::new_simple(
            "food".into(),
            String::new(),
        )]),
    ));
    let gutter = crate::rendering::line_number_width(editor.buffer.line_count()) as u16;

    rendered_text_rows(&mut editor, 40, 10);
    let rect = editor.lsp.popup_rect.expect("popup drawn");
    assert_eq!((rect.x, rect.y), (gutter + 9, 1));

    // Six content columns: the view scrolls so column 9 is the last one.
    rendered_text_rows(&mut editor, gutter + 6, 10);
    assert_eq!(editor.viewport().left_column, 4);
    let rect = editor.lsp.popup_rect.expect("popup drawn");
    assert_eq!(rect.y, 1);
    assert!(rect.x <= gutter + 5, "{rect:?}");
}

/// A diagnostic repeated on a line is drawn once, and the rows the cursor
/// and blame are shifted by count it once too.
#[test]
fn a_repeated_diagnostic_is_counted_as_drawn() {
    use lsp_types::{Diagnostic, Position, Range};

    let (mut editor, _file) = create_editor_with_content("foo\nbar\n");
    let diag = Diagnostic {
        range: Range::new(Position::new(0, 0), Position::new(0, 3)),
        message: "boom".to_string(),
        ..Default::default()
    };
    editor.lsp.diagnostics = vec![diag.clone()];
    let once = editor.count_virtual_rows_between(0, 1, 40);
    assert_eq!(once, 1);

    editor.lsp.diagnostics = vec![diag.clone(), diag];
    assert_eq!(editor.count_virtual_rows_between(0, 1, 40), once);
    let rows = rendered_text_rows(&mut editor, 40, 4);
    assert!(rows[1].starts_with("~~~ boom"), "{rows:?}");
    assert!(rows[2].starts_with("bar"), "{rows:?}");
}

/// Without word wrap too, passing through a short line keeps the screen
/// column: the cursor comes back to it on the next long line. A cursor set
/// by anything else (a click, a jump) starts from its own column.
#[test]
fn a_short_line_does_not_lose_the_column() {
    let (mut editor, _file) = create_editor_with_content("abcdefgh\nab\n\tefgh\nabcdefgh\n");
    editor.config.word_wrap = false;
    editor.config.tab_size = 4;
    rendered_text_rows(&mut editor, 40, 6);
    editor.cursor = termide_buffer::Cursor::at(0, 6);

    editor.move_cursor_down();
    assert_eq!((editor.cursor.line, editor.cursor.column), (1, 2));
    editor.move_cursor_down();
    // Column 6 on "\tefgh" is the "g" (the tab spans columns 0..4).
    assert_eq!((editor.cursor.line, editor.cursor.column), (2, 3));
    editor.move_cursor_down();
    assert_eq!((editor.cursor.line, editor.cursor.column), (3, 6));

    // Placed elsewhere, the cursor keeps its own column from there.
    editor.cursor = termide_buffer::Cursor::at(3, 1);
    editor.move_cursor_up();
    assert_eq!((editor.cursor.line, editor.cursor.column), (2, 0));
}

#[test]
fn clipboard_commands_edit_the_focused_find_bar_not_the_buffer() {
    termide_ui::clipboard::use_fake_clipboard("ell");
    let (mut editor, _file) = create_editor_with_content("hello\n");
    editor.open_find_bar(false);

    // A terminal paste lands in the query and re-runs the search.
    let result = editor.handle_command(PanelCommand::PasteText { text: "he".into() });
    assert!(matches!(result, CommandResult::Handled(true)));
    assert_eq!(editor.find_bar.as_ref().unwrap().find_text(), "he");
    assert_eq!(editor.buffer.line(0).as_deref(), Some("hello\n"));
    let matches = |editor: &Editor| editor.search.state.as_ref().map(|s| s.matches.len());
    assert_eq!(matches(&editor), Some(1));

    // Ctrl+A in the bar, then Ctrl+V replaces the query with the clipboard.
    editor.handle_find_bar_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('a'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(matches!(
        editor.handle_command(PanelCommand::Paste),
        CommandResult::Handled(true)
    ));
    assert_eq!(editor.find_bar.as_ref().unwrap().find_text(), "ell");
    assert_eq!(editor.buffer.line(0).as_deref(), Some("hello\n"));

    // Ctrl+X takes the query's selection out and the search follows it.
    editor.handle_find_bar_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('a'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(matches!(
        editor.handle_command(PanelCommand::Cut),
        CommandResult::Handled(true)
    ));
    assert_eq!(editor.find_bar.as_ref().unwrap().find_text(), "");
    assert_eq!(termide_ui::clipboard::paste().as_deref(), Some("ell"));
    assert_eq!(editor.buffer.line(0).as_deref(), Some("hello\n"));

    // With focus on the buffer the paste goes into the text again.
    editor.find_bar_focus_buffer = true;
    editor.handle_command(PanelCommand::PasteText { text: "X".into() });
    assert_eq!(editor.find_bar.as_ref().unwrap().find_text(), "");
    assert!(editor.buffer.line(0).unwrap().contains('X'));
}

/// Changes to a file that termide has to end on without asking are kept in
/// a backup the layout names beside the file's path, empty content included;
/// a file without changes gets none.
#[test]
fn unsaved_changes_to_a_file_are_backed_up_with_its_path() {
    use termide_project::PanelState;
    let project_dir = tempfile::tempdir().unwrap();
    let (mut editor, file) = create_editor_with_content("on disk");
    assert!(!editor.ensure_unsaved_changes_backup());
    assert_eq!(
        editor.to_state(project_dir.path()),
        Some(PanelState::Editor {
            path: Some(file.path().to_path_buf()),
            unsaved_buffer_file: None,
            remote: None,
            base: None,
        })
    );

    editor.restore_unsaved_changes("").unwrap();
    assert!(editor.ensure_unsaved_changes_backup());
    let Some(PanelState::Editor {
        path,
        unsaved_buffer_file: Some(backup),
        ..
    }) = editor.to_state(project_dir.path())
    else {
        panic!("the changes were not backed up");
    };
    assert_eq!(path.as_deref(), Some(file.path()));
    assert_eq!(
        termide_project::load_unsaved_buffer(project_dir.path(), &backup).unwrap(),
        ""
    );
}

/// When a newer backup cannot be written, the layout keeps naming the
/// older one, so the cleanup after it does not delete the changes it holds.
#[cfg(unix)]
#[test]
fn a_backup_that_cannot_be_rewritten_keeps_the_older_one() {
    use std::os::unix::fs::PermissionsExt as _;
    use termide_project::PanelState;
    let project_dir = tempfile::tempdir().unwrap();
    let (mut editor, _file) = create_editor_with_content("on disk");
    editor.restore_unsaved_changes("first").unwrap();
    assert!(editor.ensure_unsaved_changes_backup());
    let Some(PanelState::Editor {
        unsaved_buffer_file: Some(backup),
        ..
    }) = editor.to_state(project_dir.path())
    else {
        panic!("the changes were not backed up");
    };

    // Neither a new file beside it nor the old one may be written.
    let buffers = project_dir.path().join("buffers");
    std::fs::set_permissions(
        buffers.join(&backup),
        std::fs::Permissions::from_mode(0o400),
    )
    .unwrap();
    std::fs::set_permissions(&buffers, std::fs::Permissions::from_mode(0o500)).unwrap();
    editor.restore_unsaved_changes("second").unwrap();
    let state = editor.to_state(project_dir.path());
    std::fs::set_permissions(&buffers, std::fs::Permissions::from_mode(0o700)).unwrap();
    let Some(PanelState::Editor {
        unsaved_buffer_file: Some(kept),
        ..
    }) = state
    else {
        panic!("the older backup was dropped from the layout");
    };
    assert_eq!(kept, backup);
    assert_eq!(
        termide_project::load_unsaved_buffer(project_dir.path(), &backup).unwrap(),
        "first"
    );
}

/// A backup put back over the file it was taken from makes the buffer
/// modified, with the file on disk untouched.
#[test]
fn restoring_unsaved_changes_modifies_the_buffer_not_the_file() {
    let (mut editor, file) = create_editor_with_content("line one\nline two\n");
    editor.restore_unsaved_changes("edited\n").unwrap();
    assert!(editor.buffer_is_modified());
    assert_eq!(editor.buffer.text(), "edited\n");
    assert_eq!(
        std::fs::read_to_string(file.path()).unwrap(),
        "line one\nline two\n"
    );
}

/// Once a file's changes are saved its backup name goes, so changes made
/// later are not backed up unasked and the stale backup is cleaned up.
#[test]
fn a_saved_file_drops_its_backup_name() {
    let (mut editor, _file) = create_editor_with_content("text");
    editor.set_unsaved_buffer_file(Some("unsaved-1.txt".into()));
    editor.ensure_unsaved_buffer_file();
    assert_eq!(editor.unsaved_buffer_file(), None);
}

/// With the bar focused, its own `Ctrl+R` re-run took the key from the
/// editor's `replace_current`, though the docs promise that key acts with or
/// without the bar.
#[test]
fn the_replace_key_replaces_while_the_bar_has_focus() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let (mut editor, _file) = create_editor_with_content("hello\n");
    let mut config = termide_config::Config::default();
    config.normalize();
    editor.hotkeys = build_editor_hotkey_table(&config);
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    editor.open_find_bar(false);
    editor.handle_find_bar_key(key(KeyCode::Char('l')));
    // The replace bar keeps the query and focuses its Replace field.
    editor.open_find_bar(true);
    editor.handle_find_bar_key(key(KeyCode::Char('x')));
    assert_eq!(editor.find_bar.as_ref().unwrap().replace_text(), "x");
    editor.handle_find_bar_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    // One `l` is replaced, the current match, the other kept.
    assert_eq!(editor.buffer.text().matches('x').count(), 1);
    assert_eq!(editor.buffer.text().matches('l').count(), 1);
}

/// A replacement that adds lines moves the matches below it; the next
/// Replace must still hit a real match, not a stale position.
#[test]
fn replace_current_after_a_line_adding_replacement_targets_the_next_real_match() {
    let mut editor = Editor::from_text("a,b\nx a,c\n", "t.txt".to_string());
    editor.start_replace(",".to_string(), "\n".to_string(), true, false);
    editor.replace_current().unwrap();
    assert_eq!(editor.buffer.text(), "a\nb\nx a,c\n");
    editor.replace_current().unwrap();
    assert_eq!(editor.buffer.text(), "a\nb\nx a\nc\n");
    assert!(editor.search.state.as_ref().unwrap().matches.is_empty());
}

/// Undo drops the selection: it named text that undo just moved.
#[test]
fn undo_clears_the_selection() {
    let mut editor = Editor::from_text("hello world", "t.txt".to_string());
    editor.goto_position(0, 11);
    editor.insert_char('x').unwrap();
    editor.select_all();
    editor.handle_undo_redo(|b| b.undo()).unwrap();
    assert_eq!(editor.buffer.text(), "hello world");
    assert!(editor.selection.is_none());
    editor.insert_char('!').unwrap();
    assert_eq!(editor.buffer.text(), "hello world!");
}

/// A file that is not UTF-8 opens with its invalid bytes shown as U+FFFD,
/// read-only whatever the config asked, and stays so: Ctrl+E says why, the
/// app cannot turn editing on, and a writable permission is not followed.
#[test]
fn a_file_that_is_not_utf8_is_shown_and_never_edited() {
    let mut file = NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut file, b"before\n\x1f\x8b\x08\0\nafter\n").unwrap();
    let mut editor =
        Editor::open_file_with_config(file.path().to_path_buf(), EditorConfig::default()).unwrap();

    assert!(editor.is_not_utf8());
    assert!(editor.is_read_only());
    let text = editor.buffer.to_string();
    assert!(text.starts_with("before\n\u{1f}\u{FFFD}\u{8}"), "{text:?}");
    assert!(text.ends_with("after\n"), "{text:?}");

    assert!(!editor.toggle_read_only());
    assert!(editor.is_read_only());
    assert!(editor.status_message.take().is_some(), "Ctrl+E says why");

    editor.set_editable(true);
    assert!(editor.is_read_only());

    set_read_only(&file, false);
    assert!(!editor.follow_disk_permissions());
    assert!(editor.is_read_only());

    // A valid file is untouched by all this.
    let plain = NamedTempFile::new().unwrap();
    std::fs::write(plain.path(), "plain\n").unwrap();
    let plain_editor =
        Editor::open_file_with_config(plain.path().to_path_buf(), EditorConfig::default()).unwrap();
    assert!(!plain_editor.is_not_utf8());
    assert!(!plain_editor.is_read_only());
}

/// `Ctrl` over an address lights it whole, across the rows it wraps over;
/// `Ctrl+Click` follows it inside, `Ctrl+Alt+Click` outside. Its fragment is
/// no color, and a template's placeholder stays code.
#[test]
fn ctrl_lights_and_follows_an_address() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};
    use termide_core::{LinkTarget, PanelEvent};

    let url = "https://x.y/some/long/path#abcdef";
    let content = format!("\u{44f} // see {url}, ok\nget(\"https://{{host}}/z\")\n");
    let theme = *termide_theme::Theme::get_by_name("github-light");
    let config = termide_config::Config::default();
    for word_wrap in [false, true] {
        let (mut editor, _file) = create_editor_with_content(&content);
        editor.config.word_wrap = word_wrap;
        let width = if word_wrap { 30 } else { 60 };
        let area = Rect::new(0, 0, width, 8);
        let draw = |editor: &mut Editor| {
            let mut buf = Buffer::empty(area);
            editor.render_content(area, &mut buf, &theme, &config, true, None);
            buf
        };
        let underlined = |buf: &Buffer| -> String {
            (0..area.height)
                .flat_map(|y| (0..area.width).map(move |x| (x, y)))
                .map(|at| &buf[at])
                .filter(|cell| cell.modifier.contains(Modifier::UNDERLINED))
                .map(|cell| cell.symbol())
                .collect()
        };
        let buf = draw(&mut editor);
        let find = |symbol: &str| {
            (0..area.height)
                .flat_map(|y| (0..area.width).map(move |x| (x, y)))
                .find(|&at| buf[at].symbol() == symbol)
                .unwrap()
        };
        let mouse = |editor: &mut Editor, kind, (x, y): (u16, u16), modifiers| {
            let event = MouseEvent {
                kind,
                column: x + 1,
                row: y + 1,
                modifiers,
            };
            Panel::handle_mouse(editor, event, Rect::new(0, 0, width + 2, 10))
        };
        let ctrl = KeyModifiers::CONTROL;
        let down = MouseEventKind::Down(MouseButton::Left);
        let on_fragment = find("#");

        let events = mouse(&mut editor, MouseEventKind::Moved, on_fragment, ctrl);
        assert!(matches!(events.as_slice(), [PanelEvent::NeedsRedraw]));
        assert_eq!(underlined(&draw(&mut editor)), url, "word_wrap={word_wrap}");

        let events = mouse(
            &mut editor,
            MouseEventKind::Moved,
            on_fragment,
            KeyModifiers::NONE,
        );
        assert!(matches!(events.as_slice(), [PanelEvent::NeedsRedraw]));
        assert_eq!(underlined(&draw(&mut editor)), "");

        let link = LinkTarget::Url(url.into());
        let events = mouse(&mut editor, down, on_fragment, ctrl);
        assert!(matches!(events.as_slice(), [PanelEvent::OpenLink(to)] if *to == link));
        let events = mouse(&mut editor, down, on_fragment, ctrl | KeyModifiers::ALT);
        assert!(matches!(events.as_slice(), [PanelEvent::OpenLinkExternal(to)] if *to == link));
        assert!(editor.lsp.pending_definition_request.is_none());

        assert!(mouse(&mut editor, down, find("{"), ctrl).is_empty());
        assert!(editor.lsp.pending_definition_request.is_some());
    }
}
