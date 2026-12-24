//! The find bar over the conversation.

use super::*;

/// A conversation: a request, a call that printed 200 rows (folded), and
/// `answers` rows of an answer after it.
fn talk(answers: usize) -> AgentPanel {
    let mut panel = panel(vec![]);
    let call = ToolCall {
        id: "t1".into(),
        name: "shell".into(),
        arguments: serde_json::json!({ "command": "ls" }),
        extra_content: None,
    };
    let output: Vec<_> = (1..=200).map(|n| format!("out {n}.")).collect();
    panel.transcript.push(Item::User {
        text: "list the files".into(),
        at: "12:00:00".into(),
        command: None,
        images: Vec::new(),
    });
    panel.transcript.push(Item::Tool {
        result: Some(ToolResultMessage::text(&call, output.join("\n"))),
        call,
        live: None,
        at: "12:00:00".into(),
        duration_ms: Some(10),
        waited_ms: None,
        waiting: false,
    });
    let answer: Vec<_> = (1..=answers).map(|n| format!("- point {n}.")).collect();
    panel.transcript.stream_answer(&answer.join("\n"));
    let config = Arc::new(Config::default());
    panel.prepare_render(&Theme::default(), &config);
    render_text(&mut panel, 60, 30);
    panel
}

fn press(panel: &mut AgentPanel, code: KeyCode) {
    panel.handle_key(chord(code, KeyModifiers::NONE));
}

fn ctrl_f(panel: &mut AgentPanel) {
    panel.handle_key(chord(KeyCode::Char('f'), KeyModifiers::CONTROL));
}

fn shows(panel: &mut AgentPanel, text: &str) -> bool {
    render_text(panel, 60, 30)
        .iter()
        .any(|row| row.contains(text))
}

#[test]
fn the_search_goes_to_a_match_in_folded_output_and_leaves_the_prompt_alone() {
    let mut panel = talk(60);
    type_text(&mut panel, "draft");
    ctrl_f(&mut panel);
    assert!(!shows(&mut panel, "out 150."));
    type_text(&mut panel, "OUT 150");
    assert!(shows(&mut panel, "out 150."), "unfolded and in view");
    assert!(shows(&mut panel, "1 of 1"));
    assert_eq!(panel.input_text(), "draft");

    // Closed, the bar leaves the view on the match.
    let top = panel.top;
    press(&mut panel, KeyCode::Esc);
    assert!(panel.find.is_none());
    assert!(shows(&mut panel, "out 150."));
    assert_eq!(panel.top, top);
    assert_eq!(panel.input_text(), "draft");
}

#[test]
fn a_running_answer_moves_the_counter_and_not_the_view() {
    let mut panel = talk(60);
    assert!(panel.follow);
    ctrl_f(&mut panel);
    type_text(&mut panel, "point 7.");
    assert!(shows(&mut panel, "1 of 1"));
    let top = panel.top;
    let more: String = (0..40).map(|_| "\n- point 7.").collect();
    panel.transcript.stream_answer(&more);
    assert!(shows(&mut panel, "1 of 41"));
    assert_eq!(panel.top, top);
}

#[test]
fn enter_and_f3_walk_the_matches_both_ways() {
    let mut panel = talk(5);
    ctrl_f(&mut panel);
    type_text(&mut panel, "point");
    assert!(shows(&mut panel, "1 of 5"));
    press(&mut panel, KeyCode::Enter);
    press(&mut panel, KeyCode::F(3));
    assert!(shows(&mut panel, "3 of 5"));
    for _ in 0..3 {
        panel.handle_key(chord(KeyCode::F(3), KeyModifiers::SHIFT));
    }
    assert!(shows(&mut panel, "5 of 5"));
}

#[test]
fn tab_goes_round_the_bar_the_conversation_and_the_prompt() {
    let mut panel = talk(5);
    ctrl_f(&mut panel);
    type_text(&mut panel, "point");
    press(&mut panel, KeyCode::Tab);
    assert!(!panel.find_typing() && panel.chat_focus);
    assert_eq!(panel.selected, 2, "on the block of the match");
    press(&mut panel, KeyCode::Tab);
    assert!(!panel.find_typing() && !panel.chat_focus);
    type_text(&mut panel, "hi");
    assert_eq!(panel.input_text(), "hi");
    press(&mut panel, KeyCode::Tab);
    assert!(panel.find_typing());
    // Esc from the prompt closes the bar before it clears what is typed.
    press(&mut panel, KeyCode::Tab);
    press(&mut panel, KeyCode::Tab);
    press(&mut panel, KeyCode::Esc);
    assert!(panel.find.is_none());
    assert_eq!(panel.input_text(), "hi");
}

#[test]
fn a_paste_goes_to_the_query() {
    let mut panel = talk(5);
    ctrl_f(&mut panel);
    panel.handle_command(PanelCommand::PasteText {
        text: "point 2".into(),
    });
    assert!(shows(&mut panel, "1 of 1"));
    assert_eq!(panel.input_text(), "");
    type_text(&mut panel, "(");
    assert!(shows(&mut panel, "0 of 0"));
}

#[test]
fn matches_are_lit_and_the_current_one_apart() {
    let mut panel = talk(3);
    ctrl_f(&mut panel);
    type_text(&mut panel, "point");
    let theme = Theme::default();
    let buf = render_buf(&mut panel, 60, 30);
    // Above the bar, whose cursor and toggles have colors of their own.
    let rows = panel.transcript_area;
    let count = |bg| {
        let cells = rows.positions().filter(|&at| buf[at].bg == bg);
        cells.count()
    };
    assert_eq!(count(theme.current_match_bg()), "point".len());
    assert_eq!(count(theme.warning), 2 * "point".len());
}

#[test]
fn an_empty_session_has_no_conversation_to_search() {
    let mut panel = panel(vec![]);
    ctrl_f(&mut panel);
    assert!(panel.find.is_none());
}
