//! The tasks that run on without a call waiting for them, and the parked
//! delegates that go again.

use std::sync::Arc;

use termide_agent_core::{now_secs, ToolContext, ToolUpdate};
use termide_agent_tools::{OwnTasks, SubagentOutcome, SubagentTask};
use termide_panel_agent::{AgentCatalog, AgentPanel, HandedDown};

use super::delegate_log::DelegateLog;
use crate::app::App;

/// What a panel's parked delegates go again with: its id, its agent, the
/// connection it is on, the runner behind it and what it hands down.
type WakingPanel = (u64, String, String, Arc<dyn AgentCatalog>, HandedDown);

impl App {
    /// The parked delegates whose wait is over go again: at the reset their
    /// limit named, when the panel that delegated them stands on another
    /// connection — which is how a spent subscription is got past — or when the
    /// user asks their row to. Each runs out of its own log, on the connection
    /// its panel is on now, and answers back there as any background task does.
    pub(in crate::app) fn wake_parked_delegates(&mut self) {
        if !termide_panel_agent::live::any_parked() {
            return;
        }
        let now = now_secs();
        // The panels are taken first: a restart reaches the runner behind the
        // panel, not the panel itself.
        let panels: Vec<WakingPanel> = self
            .layout_manager
            .iter_all_panels_mut()
            .filter_map(|panel| {
                let agent = panel.downcast_mut::<AgentPanel>()?;
                Some((
                    agent.panel_id(),
                    agent.agent_name().to_string(),
                    agent.connection_name().to_string(),
                    agent.catalog(),
                    agent.handed_down(),
                ))
            })
            .collect();
        let mut woke = false;
        for (panel, caller, connection, catalog, handed) in panels {
            for parked in termide_panel_agent::live::parked_of(panel) {
                let due = parked.wake_at <= now || parked.asked;
                // The panel moved off the connection it stopped on: waiting
                // for its reset would wait out a limit that no longer applies.
                let switched = parked.got_past_on(&connection);
                if !(due || switched) {
                    continue;
                }
                let Some(entry) = termide_panel_agent::live::launch(panel, &parked.call) else {
                    continue;
                };
                let Some(session) = entry.session else {
                    // Nothing was logged to go on from: the task ends here, and
                    // its parent has already been told the limit stopped it.
                    termide_panel_agent::live::abandon(panel, &parked.call);
                    continue;
                };
                let item = termide_core::DelegateRestart {
                    agent: entry.agent.clone(),
                    session,
                    call: entry.call.clone(),
                    task: entry.task.clone(),
                };
                if !catalog.restart_delegate(panel, &caller, &item, handed.clone()) {
                    // The log is open elsewhere or unreadable: it asks again
                    // shortly, rather than every tick.
                    termide_panel_agent::live::sleep_until(panel, &parked.call, now + 60);
                    continue;
                }
                log::info!("{}'s parked task goes again on {connection}", entry.agent);
                woke = true;
            }
        }
        if woke {
            self.state.needs_redraw = true;
        }
    }
}

/// The tasks a panel's agent handed over that run on without a call waiting
/// for them — in the background, or parked at a limit — for `jobs` to list
/// and stop. The task is the agent's own, so a stop asks nothing, and its
/// answer does not come.
pub(super) struct PanelTasks;

impl OwnTasks for PanelTasks {
    fn list(&self, ctx: &ToolContext) -> Vec<String> {
        use termide_agent_tools::jobs_text::{duration, first_line};
        let Some(panel) = ctx.panel else {
            return Vec::new();
        };
        let mut lines: Vec<String> = termide_panel_agent::live::background_of(panel)
            .into_iter()
            .map(|task| {
                let state = if task.paused {
                    "held at the panel's pause".to_string()
                } else {
                    format!("running {}", duration(task.started.elapsed()))
                };
                let last = if task.status.is_empty() {
                    String::new()
                } else {
                    format!(" · last: {}", first_line(&task.status, 80))
                };
                format!(
                    "- {} · background task · {}: {} · {state}{last}",
                    task.call,
                    task.agent,
                    first_line(&task.task, 100)
                )
            })
            .collect();
        let now = now_secs();
        lines.extend(
            termide_panel_agent::live::parked_of(panel)
                .into_iter()
                .filter(|parked| !parked.launching)
                .map(|parked| {
                    let wait = std::time::Duration::from_secs(parked.wake_at.saturating_sub(now));
                    format!(
                        "- {} · task waiting out a limit · {}: {} · goes again in {}",
                        parked.call,
                        parked.agent,
                        first_line(&parked.task, 100),
                        duration(wait)
                    )
                }),
        );
        if let Some(repeat) = termide_panel_agent::live::loop_of(panel) {
            lines.push(loop_line(&repeat));
        }
        lines
    }

    fn stop(&self, id: &str, ctx: &ToolContext) -> Option<String> {
        use termide_panel_agent::live::{withdraw, Withdrawn, LOOP_JOB};
        if id == LOOP_JOB {
            let repeat = termide_panel_agent::live::ask_loop_stop(ctx.panel?)?;
            return Some(format!(
                "Stopped the loop ({}); no further run of it will come. Tell the user why it was \
                 no longer needed.",
                termide_agent_tools::jobs_text::first_line(&repeat.prompt, 100)
            ));
        }
        match withdraw(ctx.panel?, id) {
            Withdrawn::Running(agent) => Some(format!(
                "Stopped {agent}'s task {id}; no answer will come from it."
            )),
            Withdrawn::Parked(agent) => Some(format!(
                "Gave up {agent}'s task {id}, which waited out a limit; no answer will come from it."
            )),
            Withdrawn::None => None,
        }
    }
}

/// The panel's `/loop` as `jobs` lists it: its prompt, how often it runs,
/// its stop condition and how far it has gone.
fn loop_line(repeat: &termide_panel_agent::live::LoopInfo) -> String {
    use termide_agent_tools::jobs_text::first_line;
    let every = match repeat.interval {
        Some(every) => format!("every {}", termide_agent_core::format_interval(every)),
        None => "back to back".to_string(),
    };
    let until = repeat
        .until
        .as_deref()
        .map(|until| format!(" · until: {}", first_line(until, 100)))
        .unwrap_or_default();
    format!(
        "- {} · the user's /loop {every} · {}{until} · run {} of at most {}",
        termide_panel_agent::live::LOOP_JOB,
        first_line(&repeat.prompt, 100),
        repeat.iterations,
        repeat.max
    )
}

/// The message a background task's answer reaches the delegating agent as:
/// which task it answers, then the delegate's last words or what went wrong.
pub(super) fn background_report(prompt: &str, agent: &str, outcome: &SubagentOutcome) -> String {
    let task: String = prompt
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect();
    let ellipsis = if task.len() < prompt.trim_end().len() {
        "…"
    } else {
        ""
    };
    let head = format!(
        "The background task you handed to {agent} is over (\"{task}{ellipsis}\"); \
         do not reply to this message."
    );
    match &outcome.answer {
        Ok(answer) => format!("{head}\n\nIts answer:\n\n{answer}"),
        Err(error) => format!("{head}\n\nIt failed: {error}"),
    }
}

/// Register the task `task` the agent `caller` of panel `panel` handed
/// over, logged in `log`, for as long as it runs.
pub(super) fn register_live(
    panel: Option<u64>,
    caller: &str,
    task: &SubagentTask,
    log: &DelegateLog,
) -> termide_panel_agent::live::Registration {
    termide_panel_agent::live::register(termide_panel_agent::live::LiveTask {
        panel,
        call: task.call,
        from: caller,
        agent: task.agent,
        task: task.prompt,
        session: log.path(),
        background: task.background,
        in_panel: task.panel,
    })
}

/// `on_update`, noting each update's last line in `live` for the task's row:
/// what the delegate did last.
pub(super) fn noting<'a>(
    live: &'a termide_panel_agent::live::Registration,
    on_update: &'a mut dyn FnMut(ToolUpdate),
) -> impl FnMut(ToolUpdate) + 'a {
    move |update| {
        let ToolUpdate::Output(text) = &update;
        if let Some(last) = text.lines().rev().find(|line| !line.trim().is_empty()) {
            live.set_status(last.trim());
        }
        on_update(update);
    }
}
