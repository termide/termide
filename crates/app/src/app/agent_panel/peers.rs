//! `sessions`, `send_message` and the forks `start_session` makes, for the
//! agents in the panels: the calls run on the agents' threads, the panels
//! live on the UI thread, so a call sends its request down a process-wide
//! channel and the app answers it on its tick.
//!
//! A message goes to a session, not a panel: to the panel the session is
//! open in when it arrives, or, when it is open in none, into its log, to go
//! with its next request once the user opens it again — but for a task the
//! sender handed over, which `continue` carries on instead. It goes in as the
//! sending agent's, headed with its name and panel, and counts how many messages agents have passed one another since the user
//! last wrote: past `ai.max_agent_messages` the agent asks the user whether
//! to allow as many more, and without a yes the next is refused, so two
//! agents cannot keep each other going without anyone watching.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use termide_agent_core::{
    MessageOrigin, OriginKind, Question, QuestionOption, QuestionReply, Session, Tool, ToolContext,
    UserMessage,
};
use termide_agent_tools::{PeerInfo, SendMessageTool, SessionReply, SessionRequest, SessionsTool};
use termide_panel_agent::AgentPanel;

use super::port::Port;
use super::Handover;
use crate::app::App;

/// How many messages agents may pass one another before the user writes
/// again, until the settings say otherwise.
pub(super) const MAX_HOPS: u32 = 100;

/// The applied `ai.max_agent_messages`; zero sets no limit.
static HOP_LIMIT: AtomicU32 = AtomicU32::new(MAX_HOPS);

/// Apply `ai.max_agent_messages`: open panels take it at once.
pub(super) fn set_hop_limit(limit: u32) {
    HOP_LIMIT.store(limit, Ordering::Relaxed);
}

/// How many messages agents may pass one another before the user writes
/// again; `None` for no limit.
fn hop_limit() -> Option<u32> {
    match HOP_LIMIT.load(Ordering::Relaxed) {
        0 => None,
        limit => Some(limit),
    }
}

/// How long a call waits for the app to answer.
const REPLY_WAIT: Duration = Duration::from_secs(10);

/// What a call asks of the app.
enum Request {
    List {
        /// The panel the call comes from.
        from: Option<u64>,
        project_root: PathBuf,
        reply: Sender<Result<Vec<PeerInfo>, String>>,
    },
    Send {
        from: Option<u64>,
        /// The sending session.
        session: Option<String>,
        agent: String,
        project_root: PathBuf,
        /// The session written to.
        to: String,
        kind: OriginKind,
        text: String,
        reply: Sender<Result<String, String>>,
    },
    /// A background task's answer, for the panel that handed it over.
    Report {
        /// The project of the panel.
        project_root: PathBuf,
        /// The panel that handed it over.
        to: u64,
        /// The session that handed it over, which the answer is for
        /// wherever it is by then; `None` leaves it to the panel.
        parent: Option<String>,
        /// The delegate.
        agent: String,
        text: String,
        /// The task was stopped with the panel's run: its answer waits for
        /// the panel's next request rather than start one.
        held: bool,
    },
    /// A fork opened in a panel: copy the session of panel `from` into a
    /// panel of its own, which takes `prompt` up as the sending agent's
    /// message.
    Fork {
        from: Option<u64>,
        /// The forking session.
        session: Option<String>,
        agent: String,
        project_root: PathBuf,
        /// The `start_session` call's id.
        call: String,
        prompt: String,
        focus: Option<String>,
        /// The name the agent gave the fork, if any.
        title: Option<String>,
        /// What the call answers, and — when the copy branches off the
        /// agent's session — what is dropped once it has.
        reply: Sender<Result<Forked, String>>,
    },
    /// A fork run out of sight: copy the session of panel `from` into a log
    /// of its own, for the delegate that runs it.
    Copy {
        from: Option<u64>,
        /// The forking session.
        session: Option<String>,
        agent: String,
        project_root: PathBuf,
        /// The `start_session` call's id.
        call: String,
        /// The name the copy takes.
        title: String,
        /// Its answer goes back to the forking session.
        report: bool,
        reply: Sender<Result<PathBuf, String>>,
    },
    /// How many messages agents passed one another to get the run of a
    /// panel going.
    Hops {
        project_root: PathBuf,
        panel: u64,
        reply: Sender<Result<u32, String>>,
    },
    /// The user allowed the agents more: start the count of panel `panel`
    /// again.
    Renew {
        project_root: PathBuf,
        panel: u64,
        reply: Sender<Result<(), String>>,
    },
}

static PORT: Port<Request> = Port::new();

/// Send `request` and wait for the answer `answer` brings.
fn ask<T>(request: Request, answer: &Receiver<Result<T, String>>) -> Result<T, String> {
    ask_if_served(PORT.served(), request, answer)
}

/// [`ask`] with whether an app answers given: the flag is process-wide, and
/// other tests in the same process set it.
fn ask_if_served<T>(
    served: bool,
    request: Request,
    answer: &Receiver<Result<T, String>>,
) -> Result<T, String> {
    if !served {
        return Err("no agent panels are open to message here".into());
    }
    if !PORT.send(request) {
        return Err("the panels cannot be reached".into());
    }
    match answer.recv_timeout(REPLY_WAIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
            Err("the panels did not answer".into())
        }
    }
}

/// `sessions` and `send_message` for the agent `caller` of a panel in the
/// project at `project_root`.
pub(super) fn peer_tools(caller: &str, project_root: &Path) -> [Arc<dyn Tool>; 2] {
    let root = project_root.to_path_buf();
    let list = Arc::new(move |ctx: &ToolContext| {
        let (reply, answer) = mpsc::channel();
        ask(
            Request::List {
                from: ctx.panel,
                project_root: root.clone(),
                reply,
            },
            &answer,
        )
    });
    let root = project_root.to_path_buf();
    let agent = caller.to_string();
    let send = Arc::new(
        move |ctx: &ToolContext, to: &str, kind: OriginKind, text: &str| {
            clear_to_pass(ctx, &root, "send no more")?;
            let (reply, answer) = mpsc::channel();
            ask(
                Request::Send {
                    from: ctx.panel,
                    session: ctx.session.as_ref().and_then(|session| session.id.clone()),
                    agent: agent.clone(),
                    project_root: root.clone(),
                    to: to.to_string(),
                    kind,
                    text: text.to_string(),
                    reply,
                },
                &answer,
            )
        },
    );
    [
        Arc::new(SessionsTool::new(list)),
        Arc::new(SendMessageTool::new(send)),
    ]
}

/// A fork's answer, and what is dropped once its copy has branched off the
/// agent's session.
type Forked = (String, Option<Receiver<()>>);

/// How long a fork waits, at most, for its copy to branch off the agent's
/// session: the agent's start and one request.
const FORK_BRANCH_WAIT: Duration = Duration::from_secs(60);

/// Open the fork `request` asks the agent `caller` of the panel `ctx` comes
/// from for, in the project at `project_root`, in a panel of its own: what to
/// tell the model once it is open, or why it was not.
pub(super) fn fork_in_panel(
    ctx: &ToolContext,
    project_root: &Path,
    caller: &str,
    request: &SessionRequest,
) -> Result<String, String> {
    clear_to_pass(ctx, project_root, "fork no more")?;
    let (reply, answer) = mpsc::channel();
    let (text, branched) = ask(
        Request::Fork {
            from: ctx.panel,
            session: ctx.session.as_ref().and_then(|session| session.id.clone()),
            agent: caller.to_string(),
            project_root: project_root.to_path_buf(),
            call: request.call.to_string(),
            prompt: request.prompt.to_string(),
            focus: request.focus.map(str::to_string),
            title: request.title.map(str::to_string),
            reply,
        },
        &answer,
    )?;
    // The agent branches its session at its last message, which this call
    // is part of: its run goes on, past this answer, only once the copy has
    // branched off. A copy that cannot branch drops it at once.
    if let Some(branched) = branched {
        let _ = branched.recv_timeout(FORK_BRANCH_WAIT);
    }
    Ok(text)
}

/// Copy the session of the panel `ctx` comes from into a log of its own, for
/// the delegate that runs the fork `request` of the agent `caller` asks for
/// out of sight: the copy's path, or why there is none.
pub(super) fn copy_for_delegate(
    ctx: &ToolContext,
    project_root: &Path,
    caller: &str,
    request: &SessionRequest,
) -> Result<PathBuf, String> {
    let (reply, answer) = mpsc::channel();
    ask(
        Request::Copy {
            from: ctx.panel,
            session: ctx.session.as_ref().and_then(|session| session.id.clone()),
            agent: caller.to_string(),
            project_root: project_root.to_path_buf(),
            call: request.call.to_string(),
            title: super::fork_title(request.title, request.prompt),
            report: request.reply != SessionReply::None,
            reply,
        },
        &answer,
    )
}

/// How many messages agents passed one another to get the run of panel
/// `panel` going.
fn hops_of(project_root: &Path, panel: u64) -> Result<u32, String> {
    let (reply, answer) = mpsc::channel();
    ask(
        Request::Hops {
            project_root: project_root.to_path_buf(),
            panel,
            reply,
        },
        &answer,
    )
}

/// Whether panel `panel` may hand a task over in the background without
/// asking anyone: its answer is one more message passed without the user.
pub(super) fn may_hand_over(project_root: &Path, panel: u64) -> Result<(), String> {
    next_hops(hops_of(project_root, panel)?).map(drop)
}

/// Before the agent of the panel `ctx` comes from passes one more message
/// without the user — `refused` says what it is to stop doing otherwise:
/// past the limit, the user is asked whether to allow as many more, which
/// starts the count again as a message of theirs would. With no one to ask,
/// or no yes, the message is refused.
pub(super) fn clear_to_pass(
    ctx: &ToolContext,
    project_root: &Path,
    refused: &str,
) -> Result<(), String> {
    let (Some(panel), Some(limit)) = (ctx.panel, hop_limit()) else {
        return Ok(());
    };
    if hops_of(project_root, panel)? < limit {
        return Ok(());
    }
    let refusal = |why: &str| format!("{}{why}", spent(limit, refused));
    let Some(asker) = &ctx.asker else {
        return Err(refusal(""));
    };
    let t = termide_i18n::t();
    let allow = t.agent_hop_limit_allow_fmt(limit as usize);
    let question = Question {
        header: t.agent_hop_limit_header().to_string(),
        question: t.agent_hop_limit_question_fmt(limit as usize),
        options: vec![
            QuestionOption {
                label: allow.clone(),
                description: t.agent_hop_limit_allow_description().to_string(),
            },
            QuestionOption {
                label: t.agent_hop_limit_stop().to_string(),
                description: t.agent_hop_limit_stop_description().to_string(),
            },
        ],
        multi_select: false,
    };
    match asker.ask_for_call(vec![question], ctx.withdrawn.as_ref()) {
        QuestionReply::Answered(answers) => {
            let answer = answers.into_iter().next().unwrap_or_default();
            if answer.chosen.contains(&allow) {
                let (reply, answer) = mpsc::channel();
                return ask(
                    Request::Renew {
                        project_root: project_root.to_path_buf(),
                        panel,
                        reply,
                    },
                    &answer,
                );
            }
            match answer.custom {
                Some(words) => Err(refusal(&format!(" The user answered: {words}"))),
                None => Err(refusal(" The user chose to stop here.")),
            }
        }
        QuestionReply::Declined => Err(refusal(" The user dismissed the question.")),
    }
}

/// Why one more message may not go: `limit` were passed without the user,
/// and the agent is to stop doing what `refused` says.
fn spent(limit: u32, refused: &str) -> String {
    format!(
        "the agents have passed {limit} messages to one another without the user \
         (`ai.max_agent_messages`): {refused}, finish what you can and tell the user where \
         things stand."
    )
}

/// Hand the answer of a background task the delegate `agent` ran to the
/// session `parent` that handed it over from panel `to`; the app delivers
/// it on its tick. Nobody waits for it: one that cannot be delivered is
/// logged. `held`: the task was stopped with the panel's run, so its answer
/// waits for the next request.
pub(super) fn report(
    project_root: &Path,
    to: u64,
    parent: Option<String>,
    agent: &str,
    text: String,
    held: bool,
) {
    let request = Request::Report {
        project_root: project_root.to_path_buf(),
        to,
        parent,
        agent: agent.to_string(),
        text,
        held,
    };
    if !PORT.served() || !PORT.send(request) {
        log::warn!("the answer of {agent}'s background task found no panel to go to");
    }
}

/// Whether `a` and `b` name one directory.
pub(in crate::app) fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || dunce::canonicalize(a)
            .ok()
            .zip(dunce::canonicalize(b).ok())
            .is_some_and(|(a, b)| a == b)
}

impl App {
    /// Answer what the agents asked of the panels. Called on every tick.
    pub(in crate::app) fn serve_peers(&mut self) {
        for request in PORT.take() {
            match request {
                Request::List {
                    from,
                    project_root,
                    reply,
                } => {
                    let listed = self
                        .in_project(&project_root, |app| app.list_peers(from))
                        .and_then(|listed| listed);
                    let _ = reply.send(listed);
                }
                Request::Send {
                    from,
                    session,
                    agent,
                    project_root,
                    to,
                    kind,
                    text,
                    reply,
                } => {
                    let message = Outgoing {
                        from,
                        session,
                        agent,
                        to,
                        kind,
                        text,
                    };
                    let result = self
                        .in_project(&project_root, |app| app.send_to_peer(message))
                        .and_then(|sent| sent);
                    if result.is_ok() {
                        self.state.needs_redraw = true;
                    }
                    let _ = reply.send(result);
                }
                Request::Fork {
                    from,
                    session,
                    agent,
                    project_root,
                    call,
                    prompt,
                    focus,
                    title,
                    reply,
                } => {
                    let fork = Fork {
                        from,
                        session,
                        agent,
                        call,
                        prompt,
                        focus,
                        title,
                    };
                    let result = self
                        .in_project(&project_root, |app| app.fork_for_agent(fork))
                        .and_then(|forked| forked);
                    if result.is_ok() {
                        self.state.needs_redraw = true;
                    }
                    let _ = reply.send(result);
                }
                Request::Copy {
                    from,
                    session,
                    agent,
                    project_root,
                    call,
                    title,
                    report,
                    reply,
                } => {
                    let parent = termide_agent_core::SessionParent {
                        session,
                        agent,
                        call,
                        silent: !report,
                    };
                    let copied = self
                        .in_project(&project_root, |app| {
                            app.copy_for_agent(from, parent, &title, report)
                        })
                        .and_then(|copied| copied);
                    let _ = reply.send(copied);
                }
                Request::Hops {
                    project_root,
                    panel,
                    reply,
                } => {
                    let hops = self.in_project(&project_root, |app| app.agent_hops_of(panel));
                    let _ = reply.send(hops);
                }
                Request::Renew {
                    project_root,
                    panel,
                    reply,
                } => {
                    let renewed = self
                        .in_project(&project_root, |app| app.renew_agent_hops(panel))
                        .and_then(|renewed| renewed);
                    let _ = reply.send(renewed);
                }
                Request::Report {
                    project_root,
                    to,
                    parent,
                    agent,
                    text,
                    held,
                } => match self
                    .in_project(&project_root, |app| {
                        app.report_to_session(to, parent.as_deref(), agent, text, held)
                    })
                    .and_then(|delivered| delivered)
                {
                    Ok(()) => self.state.needs_redraw = true,
                    Err(error) => log::warn!("a background task's answer was lost: {error}"),
                },
            }
        }
    }

    /// The agent panels of the current project, or of the one
    /// [`App::in_project`] stands in for it.
    fn agent_panels(&mut self) -> impl Iterator<Item = &mut AgentPanel> {
        self.layout_manager
            .iter_all_panels_mut()
            .filter_map(|panel| panel.downcast_mut::<AgentPanel>())
    }

    fn list_peers(&mut self, from: Option<u64>) -> Result<Vec<PeerInfo>, String> {
        Ok(self
            .agent_panels()
            .filter_map(|panel| {
                Some(PeerInfo {
                    session: panel.session_id()?,
                    panel: panel.panel_id(),
                    agent: panel.agent_name().to_string(),
                    state: panel.peer_state().label(),
                    cwd: panel.cwd().to_path_buf(),
                    own: Some(panel.panel_id()) == from,
                })
            })
            .collect())
    }

    /// The panel the session `id` is open in.
    pub(in crate::app) fn panel_of_session(&mut self, id: &str) -> Option<&mut AgentPanel> {
        self.agent_panels()
            .find(|panel| panel.session_id().as_deref() == Some(id))
    }

    /// Leave `message` in the log of the session `id`, which no panel has
    /// open: the project's own sessions are looked through first, then
    /// those of directories outside it that its panels worked in.
    fn leave_in_log(&self, id: &str, message: UserMessage) -> Result<(), String> {
        leave_in_log(self.log_dirs(), id, message)
    }

    /// Where a session's log is looked for: the project's own sessions, then
    /// those of directories outside it.
    fn log_dirs(&self) -> impl Iterator<Item = PathBuf> {
        let own = super::session_dir_of(&self.state.project_root);
        own.into_iter().chain(crate::state::ai_sessions_root())
    }

    /// How many messages agents passed one another to get the run of panel
    /// `id` going; none for a panel that is not open.
    pub(super) fn agent_hops_of(&mut self, id: u64) -> u32 {
        self.agent_panels()
            .find(|panel| panel.panel_id() == id)
            .map_or(0, |panel| panel.agent_hops())
    }

    /// The user allowed the agents more: start the count of panel `id`
    /// again, as a message of theirs would.
    fn renew_agent_hops(&mut self, id: u64) -> Result<(), String> {
        self.agent_panels()
            .find(|panel| panel.panel_id() == id)
            .map(AgentPanel::renew_agent_hops)
            .ok_or_else(|| "the panel this call comes from is gone".to_string())
    }

    /// Deliver to the session `id` the message `message` makes from the
    /// count of messages the run of the panel it is open in got going on —
    /// `None` when no panel has it open, and it waits in its log for the
    /// session's next request. `refuse` says why the panel it is open in may
    /// not take it, if it may not. `held`: it waits in the panel for the
    /// next request too, rather than starting a run. The one way a message
    /// reaches a session, whether an agent sent it or a delegate's answer
    /// goes back.
    fn deliver_to_session(
        &mut self,
        id: &str,
        message: impl FnOnce(Option<u32>) -> UserMessage,
        held: bool,
        refuse: impl FnOnce(&AgentPanel) -> Result<(), String>,
    ) -> Result<Delivered, String> {
        let Some(target) = self.panel_of_session(id) else {
            // The user left the session: it is not the one any panel shows
            // now, so the message waits in the session's log.
            self.leave_in_log(id, message(None))?;
            return Ok(Delivered::Log);
        };
        refuse(target)?;
        let message = message(Some(target.agent_hops()));
        if held {
            target.deliver_held(message)?;
        } else {
            target.deliver(message)?;
        }
        Ok(Delivered::Panel {
            panel: target.panel_id(),
            agent: target.agent_name().to_string(),
            state: target.peer_state().label(),
        })
    }

    /// Deliver a background task's answer to the session `parent` that
    /// handed it over from panel `to`, as the delegate's reply: one more
    /// message passed without the user. The session may show in another
    /// panel by then, or in none: its log keeps the answer then. Without a
    /// session it goes to the panel.
    fn report_to_session(
        &mut self,
        to: u64,
        parent: Option<&str>,
        agent: String,
        text: String,
        held: bool,
    ) -> Result<(), String> {
        // In a log, the count it started on is gone with the panel's run.
        let message = |hops: Option<u32>| {
            UserMessage::text(text).with_origin(MessageOrigin {
                session: String::new(),
                agent,
                kind: OriginKind::Reply,
                panel: None,
                hops: hops.map_or(1, |hops| hops + 1),
            })
        };
        if let Some(id) = parent {
            return self
                .deliver_to_session(id, message, held, |_| Ok(()))
                .map(drop);
        }
        let target = self
            .agent_panels()
            .find(|p| p.panel_id() == to)
            .ok_or_else(|| format!("panel {to} that handed it over is closed"))?;
        let message = message(Some(target.agent_hops()));
        if held {
            target.deliver_held(message)
        } else {
            target.deliver(message)
        }
    }

    /// A delegated task carried on in a panel of its own after termide closed
    /// is over: its answer goes back to the panel that delegated it, which is
    /// what the `start_session` call was made for. Panel numbers are born anew each
    /// start of termide, so the delegating session names its panel here; with
    /// no panel holding that session, the delegate's own panel says the
    /// answer has nowhere to go, and it stays in its log.
    pub(in crate::app) fn delegate_answer_to_parent(
        &mut self,
        parent_session: String,
        from: PathBuf,
        agent: String,
        text: String,
    ) {
        let target = self
            .panel_of_session(&parent_session)
            .map(|panel| panel.panel_id());
        let missed = match target {
            // Reported: the panel takes it as a reply and works on it.
            Some(to) => self
                .report_to_session(to, Some(&parent_session), agent.clone(), text, false)
                .err(),
            None => Some(termide_i18n::t().agent_notice_no_parent_panel().to_string()),
        };
        if let Some(notice) = missed {
            log::warn!("a carried-on delegate's answer was lost: {notice}");
            if let Some(panel) = self
                .agent_panels()
                .find(|panel| panel.session_path() == Some(from.as_path()))
            {
                panel.notice(notice, termide_panel_agent::NoticeKind::Warn);
            }
        }
        self.state.needs_redraw = true;
    }

    /// Fork the session of the panel a `start_session` call came from into a panel of
    /// its own, which takes the part of the work handed over as the agent's
    /// message: one more passed without the user, so a chain of forks is cut
    /// off as one of messages is.
    fn fork_for_agent(&mut self, fork: Fork) -> Result<Forked, String> {
        let source = self
            .agent_panels()
            .find(|panel| Some(panel.panel_id()) == fork.from)
            .ok_or("the panel this call comes from is gone")?;
        // The reply that made this call may still wait among the runtime's
        // events: applied now, the copy holds it.
        source.flush_runtime();
        let session = source
            .session_path()
            .ok_or("this session keeps no log to copy")?
            .to_path_buf();
        let cwd = source.cwd().to_path_buf();
        let hops = next_hops(source.agent_hops())?;
        let title = super::fork_title(fork.title.as_deref(), &fork.prompt);
        let first = UserMessage::text(fork.prompt).with_origin(MessageOrigin {
            session: fork.session.unwrap_or_default(),
            agent: fork.agent,
            kind: OriginKind::Fork,
            panel: fork.from,
            hops,
        });
        let focused = fork.focus.is_some();
        let (opened, branched) = mpsc::channel();
        let (id, panel) = self.open_fork(
            &session,
            &cwd,
            fork.focus,
            Some(Handover {
                call: fork.call,
                first,
                title,
            }),
            Some(opened),
        )?;
        // Compacting a copy goes by its agent: the built-in loop always can,
        // an external one when the copy branched off its session.
        let context = if focused {
            "this conversation, compacted on your focus where its agent can"
        } else {
            "this conversation"
        };
        Ok((
            format!(
                "Forked into session {id} (panel {panel}). It holds {context} and takes your \
                 prompt as its first request; it works with the user from now on. Nothing comes \
                 back from it: leave the part you handed it to it."
            ),
            Some(branched),
        ))
    }

    fn send_to_peer(&mut self, message: Outgoing) -> Result<String, String> {
        let to = message.to;
        let from = message.from;
        if message.session.as_deref() == Some(to.as_str()) {
            return Err(format!("session {to} is this one"));
        }
        // A task of the sender's that is over: in its log the message would
        // wait for a user who has no reason to open it.
        if self.panel_of_session(&to).is_none() {
            let sender = (message.session.as_deref(), message.agent.as_str());
            if let Some(call) = task_handed_over(self.log_dirs(), &to, sender) {
                if from.is_some_and(|panel| termide_panel_agent::live::is_parked(panel, &call)) {
                    return Err(format!("not delivered: {}", parked_task_words(&call)));
                }
                return Err(format!(
                    "not delivered: session {to} is a task you handed over, and it is over. To \
                     have its agent go on, with all it did, call `start_session` with \
                     `continue` set to {call} and your message as the `prompt`"
                ));
            }
        }
        let sender = self
            .agent_panels()
            .find(|panel| Some(panel.panel_id()) == from)
            .map(|panel| (panel.agent_hops(), panel.delegated_by()));
        let hops = next_hops(sender.map_or(0, |(hops, _)| hops))?;
        let delivered = UserMessage::text(message.text).with_origin(MessageOrigin {
            session: message.session.unwrap_or_default(),
            agent: message.agent,
            kind: message.kind,
            panel: from,
            hops,
        });
        let refuse = |target: &AgentPanel| {
            let panel = target.panel_id();
            if Some(panel) == from {
                return Err(format!("session {to} is this one"));
            }
            // A task's answer goes back as the delegate's last message; one
            // sent as well would reach the delegating agent twice.
            if let Some((_, Some(by))) = sender {
                if by == panel {
                    return Err(format!(
                        "you run a task session {to} handed you: your answer goes back to it \
                         as your final message, so do not message it"
                    ));
                }
            }
            Ok(())
        };
        match self.deliver_to_session(&to, |_| delivered, false, refuse)? {
            Delivered::Log => Ok(format!(
                "Session {to} is open in no panel: the message waits in its log, and its agent \
                 reads it when the user opens the session again. Do not wait for an answer."
            )),
            Delivered::Panel {
                panel,
                agent,
                state,
            } => Ok(format!(
                "Delivered to session {to} ({agent}, {state}, panel {panel}). An answer, if any, \
                 comes as a message of its own."
            )),
        }
    }
}

/// Where [`App::deliver_to_session`] put a message.
enum Delivered {
    /// To the panel the session is open in.
    Panel {
        panel: u64,
        agent: String,
        state: &'static str,
    },
    /// In the session's log, for its next request.
    Log,
}

/// Why the task `id`, parked at a limit, is neither written to nor carried
/// on by hand.
pub(super) fn parked_task_words(id: &str) -> String {
    format!(
        "task {id} waits at a limit and goes on by itself; its answer comes to you then. Should \
         you no longer need it, stop it with `jobs`"
    )
}

/// The `start_session` call that handed the session `id` over, when it was
/// the session and agent `sender` that made it and the task runs no more. An
/// external agent's calls name no session, so its name tells them.
fn task_handed_over(
    dirs: impl IntoIterator<Item = PathBuf>,
    id: &str,
    sender: (Option<&str>, &str),
) -> Option<String> {
    let path = dirs
        .into_iter()
        .find_map(|dir| termide_agent_recall::find_log(&dir, id))?;
    let (header, _) = Session::read_branch(&path).ok()?;
    let lineage = header.parent?;
    let (session, agent) = sender;
    let ours =
        lineage.session.as_deref() == session && (session.is_some() || lineage.agent == agent);
    (ours && !Session::is_open(&path)).then_some(lineage.call)
}

/// Leave `message` in the log of the session `id`, found in the first of
/// `dirs` that has it: it goes with the session's next request once the user
/// opens it again, as the answers held for that request do. A session open
/// anywhere — a panel of this termide or another — is not written to.
fn leave_in_log(
    dirs: impl IntoIterator<Item = PathBuf>,
    id: &str,
    message: UserMessage,
) -> Result<(), String> {
    let path = dirs
        .into_iter()
        .find_map(|dir| termide_agent_recall::find_log(&dir, id))
        .ok_or_else(|| {
            format!("no session {id} is open in a panel or kept; `sessions` lists the open ones")
        })?;
    let mut session = Session::open_exclusive(&path)
        .map_err(|error| format!("session {id} cannot take the message: {error}"))?;
    let mut held = session.held_reports();
    held.push(message);
    session
        .append_held_reports(&held)
        .map(drop)
        .map_err(|error| format!("session {id} cannot take the message: {error}"))
}

/// The count a message from a panel whose run `sent` messages got going
/// carries, or why it may not go.
fn next_hops(sent: u32) -> Result<u32, String> {
    next_hops_within(sent, hop_limit())
}

/// [`next_hops`] under `limit`, `None` for none.
fn next_hops_within(sent: u32, limit: Option<u32>) -> Result<u32, String> {
    let hops = sent.saturating_add(1);
    match limit {
        Some(limit) if hops > limit => Err(spent(limit, "send no more")),
        _ => Ok(hops),
    }
}

/// A fork opened in a panel, on its way to the app.
struct Fork {
    from: Option<u64>,
    session: Option<String>,
    agent: String,
    call: String,
    prompt: String,
    focus: Option<String>,
    title: Option<String>,
}

/// A message on its way to another panel.
struct Outgoing {
    from: Option<u64>,
    session: Option<String>,
    agent: String,
    to: String,
    kind: OriginKind,
    text: String,
}

/// Answer the requests as an app would, until `stop`: the run of every panel
/// got going by `hops` messages, and each background answer's text handed to
/// `reports`.
#[cfg(test)]
pub(super) fn serve_for_test(
    hops: u32,
    reports: Sender<String>,
    stop: termide_agent_core::CancelToken,
) -> std::thread::JoinHandle<()> {
    PORT.mark_served();
    std::thread::spawn(move || {
        while !stop.is_cancelled() {
            let request = PORT.recv_timeout(Duration::from_millis(20));
            match request {
                Ok(Request::Hops { reply, .. }) => {
                    let _ = reply.send(Ok(hops));
                }
                Ok(Request::Renew { reply, .. }) => {
                    let _ = reply.send(Ok(()));
                }
                Ok(Request::Report { text, .. }) => {
                    let _ = reports.send(text);
                }
                Ok(_) | Err(_) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use termide_agent_core::CancelToken;

    #[test]
    fn a_chain_of_messages_without_the_user_is_cut_off() {
        let limit = Some(MAX_HOPS);
        assert_eq!(next_hops_within(0, limit), Ok(1));
        assert_eq!(next_hops_within(MAX_HOPS - 1, limit), Ok(MAX_HOPS));
        let refused = next_hops_within(MAX_HOPS, limit).unwrap_err();
        assert!(refused.contains("without the user"), "{refused}");
        assert!(refused.contains("ai.max_agent_messages"), "{refused}");
        assert!(next_hops_within(40, Some(50)).is_ok());
        // No limit: the chain goes on.
        assert_eq!(next_hops_within(u32::MAX, None), Ok(u32::MAX));
    }

    /// Past the limit the agent asks its user: a yes starts the count again
    /// and lets the message go, anything else refuses it, and with no one
    /// to ask it is refused outright.
    #[test]
    fn past_the_limit_the_user_is_asked_whether_to_allow_more() {
        let (reports, _) = mpsc::channel();
        let serving = CancelToken::new();
        let server = serve_for_test(MAX_HOPS, reports, serving.clone());
        let root = Path::new("/proj");
        let with_asker = || {
            let (asker, questions) = termide_agent_core::question_channel(CancelToken::new());
            let mut ctx = ToolContext::new("/proj");
            ctx.panel = Some(7);
            ctx.asker = Some(asker);
            (ctx, questions)
        };
        let answering = |questions: Receiver<termide_agent_core::QuestionEnvelope>,
                         pick: Option<usize>| {
            std::thread::spawn(move || {
                let envelope = questions.recv().unwrap();
                let question = &envelope.questions[0];
                assert!(question.question.contains(&MAX_HOPS.to_string()));
                let reply = match pick {
                    Some(index) => {
                        QuestionReply::Answered(vec![termide_agent_core::QuestionAnswer {
                            chosen: vec![question.options[index].label.clone()],
                            custom: None,
                        }])
                    }
                    None => QuestionReply::Declined,
                };
                envelope.reply.send(reply).unwrap();
            })
        };

        let (ctx, questions) = with_asker();
        let user = answering(questions, Some(0));
        assert_eq!(clear_to_pass(&ctx, root, "send no more"), Ok(()));
        user.join().unwrap();

        let (ctx, questions) = with_asker();
        let user = answering(questions, Some(1));
        let refused = clear_to_pass(&ctx, root, "send no more").unwrap_err();
        assert!(refused.contains("chose to stop"), "{refused}");
        user.join().unwrap();

        let (ctx, questions) = with_asker();
        let user = answering(questions, None);
        let refused = clear_to_pass(&ctx, root, "send no more").unwrap_err();
        assert!(refused.contains("dismissed"), "{refused}");
        user.join().unwrap();

        let (mut ctx, _questions) = with_asker();
        ctx.asker = None;
        let refused = clear_to_pass(&ctx, root, "fork no more").unwrap_err();
        assert!(refused.contains("fork no more"), "{refused}");

        serving.cancel();
        server.join().unwrap();
    }

    fn from_peer(text: &str) -> UserMessage {
        UserMessage::text(text).with_origin(MessageOrigin {
            session: "s1".into(),
            agent: "default".into(),
            kind: OriginKind::Reply,
            panel: Some(1),
            hops: 1,
        })
    }

    #[test]
    fn a_message_to_a_closed_session_waits_in_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let nested = dir.path().join("sub");
        let session = Session::create(&nested, dir.path()).unwrap();
        let (id, path) = (session.id().to_string(), session.path().to_path_buf());
        drop(session);
        let dirs = || [other.path().to_path_buf(), dir.path().to_path_buf()];
        leave_in_log(dirs(), &id, from_peer("first")).unwrap();
        leave_in_log(dirs(), &id, from_peer("second")).unwrap();
        // They wait for the next request, one after another, as they came.
        let held = Session::open(&path).unwrap().held_reports();
        let texts: Vec<String> = held.iter().map(UserMessage::plain_text).collect();
        assert_eq!(texts, ["first", "second"]);
        assert_eq!(held[0].origin, from_peer("first").origin);
        assert!(leave_in_log(dirs(), "00000000", from_peer("x"))
            .unwrap_err()
            .contains("no session 00000000"));
    }

    /// A finished task is told from another closed session by who handed it
    /// over, and only once it runs no more.
    #[test]
    fn a_finished_task_is_known_to_the_session_that_handed_it_over() {
        let dir = tempfile::tempdir().unwrap();
        let task_of = |session: Option<&str>| {
            let mut plain = Session::create(dir.path(), dir.path()).unwrap();
            plain
                .append_message(&termide_agent_core::Message::User(UserMessage::text(
                    "work",
                )))
                .unwrap();
            let path = plain
                .fork_delegate(
                    dir.path(),
                    None,
                    termide_agent_core::SessionParent {
                        session: session.map(str::to_string),
                        agent: "lead".into(),
                        call: "call-7".into(),
                        silent: false,
                    },
                )
                .unwrap();
            let id = Session::open(&path).unwrap().id().to_string();
            (id, path)
        };
        let call = |id: &str, sender| task_handed_over([dir.path().to_path_buf()], id, sender);

        let (id, path) = task_of(Some("s1"));
        assert_eq!(call(&id, (Some("s1"), "lead")).as_deref(), Some("call-7"));
        assert_eq!(call(&id, (Some("s2"), "lead")), None);
        assert_eq!(call(&id, (None, "lead")), None);
        let running = Session::open_exclusive(&path).unwrap();
        assert_eq!(call(&id, (Some("s1"), "lead")), None);
        drop(running);

        let (external, _) = task_of(None);
        assert_eq!(call(&external, (None, "lead")).as_deref(), Some("call-7"));
        assert_eq!(call(&external, (None, "other")), None);

        let plain = Session::create(dir.path(), dir.path()).unwrap();
        let id = plain.id().to_string();
        drop(plain);
        assert_eq!(call(&id, (Some("s1"), "lead")), None);
    }

    #[test]
    fn a_session_open_in_a_panel_is_not_written_to_from_outside() {
        let dir = tempfile::tempdir().unwrap();
        let open = Session::create_exclusive(dir.path(), dir.path()).unwrap();
        let id = open.id().to_string();
        let refused = leave_in_log([dir.path().to_path_buf()], &id, from_peer("x"));
        assert!(refused.unwrap_err().contains("cannot take the message"));
        assert!(open.held_reports().is_empty());
    }

    #[test]
    fn without_an_app_there_is_no_one_to_message() {
        let (reply, answer) = mpsc::channel();
        let listed = ask_if_served(
            false,
            Request::List {
                from: None,
                project_root: PathBuf::from("/proj"),
                reply,
            },
            &answer,
        );
        assert!(listed.unwrap_err().contains("no agent panels"));
        let (reply, answer) = mpsc::channel();
        let sent = ask_if_served(
            false,
            Request::Send {
                from: None,
                session: None,
                agent: "default".into(),
                project_root: PathBuf::from("/proj"),
                to: "1a2b3c4d".into(),
                kind: OriginKind::Info,
                text: "hi".into(),
                reply,
            },
            &answer,
        );
        assert!(sent.unwrap_err().contains("no agent panels"));
    }
}
