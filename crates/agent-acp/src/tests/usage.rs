//! The usage and context window the agent reports.

use super::*;

#[test]
fn the_reported_context_fill_and_size_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Codex).start();
    assert_eq!(runtime.context_usage(), None);
    runtime
        .shared
        .on_update(&json!({ "sessionUpdate": "usage_update", "used": 975, "size": 1_000_000 }));
    assert_eq!(runtime.context_usage(), Some((975, 1_000_000)));
    // Limited by the user, the window is shown no larger than the limit.
    runtime
        .shared
        .context_limit
        .store(200_000, Ordering::Release);
    runtime
        .shared
        .on_update(&json!({ "sessionUpdate": "usage_update", "used": 975, "size": 1_000_000 }));
    assert_eq!(runtime.context_usage(), Some((975, 200_000)));
}

/// Claude Code's rows by model count more than its turn's `usage`: what
/// they hold beyond it is told apart by model, the turn taken out of the
/// session's model's row; Codex's single row is the usage itself.
#[test]
fn what_a_turn_spent_beyond_its_usage_is_read_by_model() {
    let row = |model: &str, input: u64, output: u64, read: u64, write: u64| {
        json!({ "model": model, "token_count": {
                "inputTokens": input, "outputTokens": output,
                "cachedInputTokens": read, "cachedWriteTokens": write,
                "reasoningOutputTokens": 0,
            } })
    };
    let usage = Usage {
        input: 10,
        output: 20,
        cache_read: 300,
        cache_write: 40,
        thinking: 0,
    };
    let claude = json!({ "stopReason": "end_turn", "_meta": { "quota": { "model_usage": [
            row("claude-haiku-4-5", 5, 1, 0, 0),
            row("claude-opus-5[1m]", 15, 30, 300, 40),
        ] } } });
    assert_eq!(
        usage_beyond(&claude, &usage, "opus-5"),
        [
            (
                "claude-haiku-4-5".to_string(),
                Usage {
                    input: 5,
                    output: 1,
                    ..Usage::default()
                }
            ),
            (
                "claude-opus-5".to_string(),
                Usage {
                    input: 5,
                    output: 10,
                    ..Usage::default()
                }
            ),
        ]
    );
    let codex = json!({ "stopReason": "end_turn", "_meta": { "quota": { "model_usage": [{
            "model": "gpt-5.5", "token_count": {
                "inputTokens": 10, "outputTokens": 20, "cachedInputTokens": 300,
                "cacheWriteInputTokens": 40, "reasoningOutputTokens": 0,
            } }] } } });
    assert!(usage_beyond(&codex, &usage, "gpt-5.5").is_empty());
    assert!(usage_beyond(&json!({ "stopReason": "end_turn" }), &usage, "x").is_empty());
}

#[test]
fn a_turns_reported_usage_is_read() {
    let usage = usage_of(
        &json!({ "stopReason": "end_turn", "usage": {
            "inputTokens": 4, "outputTokens": 63, "cachedReadTokens": 919,
            "cachedWriteTokens": 1009, "totalTokens": 1995 } }),
        AcpFlavor::ClaudeCode,
    );
    assert_eq!(
        (
            usage.input,
            usage.output,
            usage.cache_read,
            usage.cache_write
        ),
        (4, 63, 919, 1009)
    );
    assert_eq!(
        usage_of(&json!({ "stopReason": "end_turn" }), AcpFlavor::Codex),
        Usage::default()
    );
}

/// Gemini CLI reports the Gemini API's counts: its prompt holds the
/// cached part, and its output leaves the thoughts out.
#[test]
fn gemini_clis_usage_is_read_as_the_others() {
    let usage = usage_of(
        &json!({ "stopReason": "end_turn", "usage": {
                "inputTokens": 56_200, "outputTokens": 1_870,
                "cachedReadTokens": 41_300, "thoughtTokens": 980,
                "totalTokens": 58_070 } }),
        AcpFlavor::GeminiCli,
    );
    assert_eq!(
        (usage.input, usage.output, usage.cache_read, usage.thinking),
        (14_900, 2_850, 41_300, 980)
    );
}

#[test]
fn a_window_the_agent_reports_is_remembered_for_its_next_run() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let windows = dir.path().join("acp-windows.json");
    runtime.shared.windows.set(windows.clone()).unwrap();
    *runtime.shared.current_model.lock().unwrap() = Some("opus".into());
    // Not reported yet: told from the model's name.
    assert_eq!(runtime.shared.known_window(), Some(200_000));
    runtime
        .shared
        .on_update(&json!({ "sessionUpdate": "usage_update", "used": 975, "size": 1_000_000 }));
    assert_eq!(
        windows::remembered(
            &windows,
            &windows::key(AcpFlavor::ClaudeCode, "any", "opus")
        ),
        Some(1_000_000)
    );
    // The user's limit applies to what is known.
    runtime
        .shared
        .context_limit
        .store(300_000, Ordering::Release);
    assert_eq!(runtime.shared.known_window(), Some(300_000));
}
