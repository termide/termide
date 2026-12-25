//! The language server's errors for the file an agent's `edit` or `write`
//! just changed. The call runs on the agent's thread and the servers live
//! with the app, so the call sends the path down a process-wide channel and
//! waits. The app tells the server on its tick, as an editor would: the
//! editor that has the file follows it from disk and sends the change, and
//! a file no editor has is opened in its server for the check alone (the
//! server started first if need be) and closed once answered. The answer
//! goes out once the server's reports stop coming for a moment with no work
//! of its in progress, or when the time runs out. A server still at work
//! then is followed on, and its errors sent after the answer.
//!
//! The errors a server last reported for a file while it was open are kept,
//! so the answer can say which errors the change brought.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString};
use termide_agent_core::CancelToken;
use termide_agent_tools::{set_lsp_check, FileError, LspAnswer, LspReport};
use termide_lsp::{LspManager, ServerStatus};

use super::port::{await_answer, Port};
use crate::app::App;
use crate::PanelExt;

/// How long a check waits for the server, its start included.
const WAIT: Duration = Duration::from_secs(5);
/// How long a server still at work then is followed on for its errors.
const LATE_WAIT: Duration = Duration::from_secs(10 * 60);
/// How long the reports have to stop coming for the answer to go out: a
/// server may report a file more than once for one change.
const SETTLE: Duration = Duration::from_millis(300);
/// How long the server has to be quiet instead while the check it runs on
/// save has not begun: rust-analyzer reports its own pass at once and starts
/// `cargo check` some time later, on a busy machine much later. It may also
/// never start one, being told not to in its own settings.
const SAVE_CHECK_START: Duration = Duration::from_secs(2);

struct Request {
    path: PathBuf,
    reply: Sender<Option<LspAnswer>>,
}

/// The agents' checks under way, and what the servers said of the files.
#[derive(Default)]
pub(in crate::app) struct LspChecks {
    waiting: Vec<Waiter>,
    /// Documents opened in their server for a check, by their version.
    opened: HashMap<PathBuf, i32>,
    /// The errors last reported for a file while it was open.
    known: HashMap<PathBuf, Vec<FileError>>,
}

struct Waiter {
    path: PathBuf,
    lang: String,
    before: Option<Vec<FileError>>,
    /// The server was not through with the file as it was: `before` may
    /// lack errors it had.
    before_unfinished: bool,
    /// The errors of the latest report since the check began.
    errors: Option<Vec<FileError>>,
    reported: Option<Instant>,
    /// When the server was last seen at work.
    worked: Option<Instant>,
    /// The checks on save the server had begun before it was told of this
    /// one; `None` when it is not known to run any.
    save_checks: Option<u64>,
    deadline: Instant,
    reply: Sender<Option<LspAnswer>>,
    /// Where the errors go once the check was answered without them.
    late: Option<Sender<Vec<FileError>>>,
}

impl Waiter {
    /// Whether the server has said all it will of the change: it reported
    /// the file, is not at work, and has been quiet for a while — a longer
    /// one while the check it runs on save is still to begin. `save_checks`
    /// is how many of those it has begun by now.
    fn settled(&self, working: bool, save_checks: Option<u64>, now: Instant) -> bool {
        let Some(reported) = self.reported.filter(|_| !working) else {
            return false;
        };
        let quiet_since = self.worked.map_or(reported, |at| at.max(reported));
        let check_to_come = self.save_checks.is_some() && self.save_checks == save_checks;
        let quiet = if check_to_come {
            SAVE_CHECK_START
        } else {
            SETTLE
        };
        now.duration_since(quiet_since) >= quiet
    }
}

static PORT: Port<Request> = Port::new();

/// The check `edit` and `write` run, installed once an app serves it.
fn install() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        set_lsp_check(Arc::new(|path: &Path, cancel: &CancelToken| {
            // No app has served lately: none would answer.
            if !PORT.served_within(Duration::from_secs(1)) {
                return None;
            }
            let (reply, answer) = mpsc::channel();
            if !PORT.send(Request {
                path: path.to_path_buf(),
                reply,
            }) {
                return None;
            }
            let give_up = Instant::now() + WAIT + Duration::from_secs(2);
            await_answer(&answer, Duration::from_millis(100), || {
                cancel.is_cancelled() || Instant::now() > give_up
            })
            .flatten()
        }));
    });
}

/// The errors among `diagnostics`; one with no severity counts as one.
fn errors(diagnostics: &[Diagnostic]) -> Vec<FileError> {
    diagnostics
        .iter()
        .filter(|d| d.severity.is_none_or(|s| s == DiagnosticSeverity::ERROR))
        .map(|d| FileError {
            line: d.range.start.line + 1,
            column: d.range.start.character + 1,
            message: d.message.clone(),
            source: d.source.clone(),
            code: d.code.as_ref().map(|code| match code {
                NumberOrString::Number(n) => n.to_string(),
                NumberOrString::String(s) => s.clone(),
            }),
        })
        .collect()
}

/// Whether a server has work in progress, and so more to report.
fn at_work(status: Option<ServerStatus>) -> bool {
    matches!(
        status,
        Some(ServerStatus::Starting | ServerStatus::Indexing)
    )
}

fn canonical(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl App {
    /// Take the agents' checks and answer the ones whose time has come.
    /// Called on every tick.
    pub(in crate::app) fn serve_lsp_check(&mut self) {
        install();
        for request in PORT.take() {
            match self.begin_lsp_check(request.path, &request.reply) {
                Some(waiter) => self.lsp_checks.waiting.push(waiter),
                None => {
                    let _ = request.reply.send(None);
                }
            }
        }
        self.answer_lsp_checks();
    }

    /// Tell the server of `path` it changed; `None` when no server is there
    /// to answer for it.
    fn begin_lsp_check(
        &mut self,
        path: PathBuf,
        reply: &Sender<Option<LspAnswer>>,
    ) -> Option<Waiter> {
        let path = canonical(&path);
        let lang = LspManager::detect_language(&path)?;
        let manager = self.state.lsp_manager.as_mut()?;
        manager.ensure_server(&lang, &path).ok()?;
        // While an earlier change is still being checked, what it brought
        // may be known here and not to the agent: it is no old error yet.
        let unchecked = (self.lsp_checks.waiting.iter()).find(|w| w.path == path);
        let before = match unchecked {
            Some(waiter) => waiter.before.clone(),
            None => self.lsp_checks.known.get(&path).cloned(),
        };
        let manager = self.state.lsp_manager.as_ref()?;
        let save_checks = manager.save_checks(&lang, &path);
        // Asked before the server hears of the change. rust-analyzer takes
        // its errors back while it loads the project, and has rustc's only
        // once the check it starts with is over. With an earlier change not
        // checked yet, what is found may be that one's.
        let before_unfinished = unchecked.is_some()
            || at_work(manager.server_status(&lang, &path))
            || save_checks == Some(0);
        let parked = self
            .open_projects
            .parked_mut()
            .flat_map(|(_, project)| project.panels_mut());
        let mut editors = self
            .layout_manager
            .iter_all_panels_mut()
            .chain(parked)
            .filter_map(|panel| panel.as_editor_mut());
        match editors.find(|editor| editor.file_path().is_some_and(|p| canonical(p) == path)) {
            // The server reads the editor's unsaved text, not the file.
            Some(editor) if editor.buffer().is_modified() => return None,
            Some(editor) => {
                // The editor follows the file now rather than when the
                // watcher gets to it, and sends the server the change.
                editor.check_external_modification();
                editor.flush_lsp_changes(manager);
                let opened = editor.file_path().map(Path::to_path_buf)?;
                manager.did_save(&lang, &opened, None);
            }
            None => {
                let text = std::fs::read_to_string(&path).ok()?;
                match self.lsp_checks.opened.get_mut(&path) {
                    Some(version) => {
                        *version += 1;
                        manager.did_change_full(&lang, &path, *version, &text);
                    }
                    None => {
                        manager.did_open(&lang, &path, 1, &text);
                        self.lsp_checks.opened.insert(path.clone(), 1);
                    }
                }
                manager.did_save(&lang, &path, None);
            }
        }
        // The server starts over: an earlier change still being checked is
        // through once this one is.
        for waiter in &mut self.lsp_checks.waiting {
            if waiter.path == path {
                waiter.save_checks = save_checks;
            }
        }
        Some(Waiter {
            path,
            lang,
            before,
            before_unfinished,
            errors: None,
            reported: None,
            worked: None,
            save_checks,
            deadline: Instant::now() + WAIT,
            reply: reply.clone(),
            late: None,
        })
    }

    /// Note what a server reported for `path`: for the checks waiting on
    /// it, and as what the file has while it is open somewhere.
    pub(in crate::app) fn note_lsp_report(&mut self, path: &Path, diagnostics: &[Diagnostic]) {
        let parked = self
            .open_projects
            .parked_mut()
            .flat_map(|(_, project)| project.panels_mut());
        let open_in_editor = self
            .layout_manager
            .iter_all_panels_mut()
            .chain(parked)
            .filter_map(|panel| panel.as_editor_mut())
            .any(|editor| editor.file_path() == Some(path));
        let checks = &self.lsp_checks;
        if checks.waiting.is_empty() && checks.opened.is_empty() && !open_in_editor {
            // Reported after it was closed, or a file never opened.
            return;
        }
        let path = canonical(path);
        let found = errors(diagnostics);
        let now = Instant::now();
        let mut waited = false;
        for waiter in &mut self.lsp_checks.waiting {
            if waiter.path == path {
                waiter.errors = Some(found.clone());
                waiter.reported = Some(now);
                waited = true;
            }
        }
        if waited || open_in_editor || self.lsp_checks.opened.contains_key(&path) {
            self.lsp_checks.known.insert(path, found);
        }
    }

    /// Drop the checks and what is known of the files of the languages
    /// `retired` names, all when `None`: their servers were shut down by a
    /// change of the settings. A check under way is answered without a
    /// report; the server's clearing of its diagnostics is no answer.
    pub(in crate::app) fn forget_lsp_checks(&mut self, retired: Option<&HashSet<String>>) {
        let of_retired = |path: &Path| {
            retired.is_none_or(|langs| {
                LspManager::detect_language(path).is_some_and(|lang| langs.contains(&lang))
            })
        };
        let checks = &mut self.lsp_checks;
        for waiter in std::mem::take(&mut checks.waiting) {
            if retired.is_none_or(|langs| langs.contains(&waiter.lang)) {
                let _ = waiter.reply.send(None);
            } else {
                checks.waiting.push(waiter);
            }
        }
        checks.opened.retain(|path, _| !of_retired(path));
        checks.known.retain(|path, _| !of_retired(path));
    }

    fn answer_lsp_checks(&mut self) {
        if self.lsp_checks.waiting.is_empty() {
            return;
        }
        let now = Instant::now();
        let waiting = std::mem::take(&mut self.lsp_checks.waiting);
        let mut done = HashSet::new();
        for mut waiter in waiting {
            // Read before the status: a check seen to have begun is then
            // seen at work too, unless it is over.
            let save_checks = self
                .state
                .lsp_manager
                .as_ref()
                .and_then(|manager| manager.save_checks(&waiter.lang, &waiter.path));
            // A server with work in progress has more to say: rust-analyzer
            // reports its own pass at once, often empty, and rustc's errors
            // once the `cargo check` it runs on save is over.
            let working =
                self.state.lsp_manager.as_ref().is_some_and(|manager| {
                    at_work(manager.server_status(&waiter.lang, &waiter.path))
                });
            if working {
                waiter.worked = Some(now);
            }
            let settled = waiter.settled(working, save_checks, now);
            if !settled && now < waiter.deadline {
                self.lsp_checks.waiting.push(waiter);
                continue;
            }
            if let Some(late) = &waiter.late {
                // Without its errors when it never got through.
                if let Some(errors) = waiter.errors.filter(|_| settled) {
                    let _ = late.send(errors);
                }
                done.insert((waiter.path, waiter.lang));
                continue;
            }
            let answered = waiter.errors.is_some() || working;
            let report = LspReport {
                errors: waiter.errors.clone().unwrap_or_default(),
                before: waiter.before.clone(),
                before_unfinished: waiter.before_unfinished,
            };
            if working {
                let (late, errors) = mpsc::channel();
                let answer = LspAnswer {
                    report,
                    late: Some(errors),
                };
                if waiter.reply.send(Some(answer)).is_ok() {
                    waiter.late = Some(late);
                    waiter.deadline = now + LATE_WAIT;
                    self.lsp_checks.waiting.push(waiter);
                    continue;
                }
            } else {
                let answer = LspAnswer { report, late: None };
                let _ = waiter.reply.send(answered.then_some(answer));
            }
            done.insert((waiter.path, waiter.lang));
        }
        // A document opened for the checks alone is closed with the last.
        for (path, lang) in done {
            let still = self.lsp_checks.waiting.iter().any(|w| w.path == path);
            if !still && self.lsp_checks.opened.remove(&path).is_some() {
                if let Some(manager) = self.state.lsp_manager.as_ref() {
                    manager.did_close(&lang, &path);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{Position, Range};

    fn waiter(start: Instant, save_checks: Option<u64>) -> Waiter {
        Waiter {
            path: PathBuf::from("/p/main.rs"),
            lang: "rust".into(),
            before: None,
            before_unfinished: false,
            errors: Some(Vec::new()),
            reported: Some(start),
            worked: None,
            save_checks,
            deadline: start + WAIT,
            reply: mpsc::channel().0,
            late: None,
        }
    }

    /// rust-analyzer reports the file clean at once and starts the check that
    /// finds rustc's errors later: the clean report alone is no answer.
    #[test]
    fn a_check_on_save_still_to_begin_is_waited_for() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut waiter = waiter(start, Some(3));
        assert!(!waiter.settled(false, Some(3), at(500)), "not begun yet");
        assert!(!waiter.settled(true, Some(4), at(900)), "under way");
        waiter.worked = Some(at(900));
        assert!(!waiter.settled(false, Some(4), at(950)), "just over");
        assert!(waiter.settled(false, Some(4), at(1250)));

        // Told not to check on save, it is not waited for to the end.
        waiter.worked = None;
        assert!(waiter.settled(false, Some(3), at(2000)));
    }

    /// Any other server answers once its reports stop, and not before one.
    #[test]
    fn a_server_without_a_check_on_save_is_not_kept_waiting() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut waiter = waiter(start, None);
        assert!(!waiter.settled(false, None, at(200)));
        assert!(waiter.settled(false, None, at(300)));
        assert!(!waiter.settled(true, None, at(300)));
        waiter.reported = None;
        assert!(!waiter.settled(false, None, at(4000)));
    }

    /// Errors, and what reports no severity, reach the agent as 1-based
    /// places; warnings and hints do not.
    #[test]
    fn only_errors_are_taken_with_their_place_and_code() {
        let diagnostic = |severity, message: &str| Diagnostic {
            range: Range::new(Position::new(4, 8), Position::new(4, 12)),
            severity,
            code: Some(NumberOrString::String("E0308".into())),
            source: Some("rustc".into()),
            message: message.into(),
            ..Diagnostic::default()
        };
        let found = errors(&[
            diagnostic(Some(DiagnosticSeverity::ERROR), "mismatched types"),
            diagnostic(Some(DiagnosticSeverity::WARNING), "unused variable"),
            diagnostic(Some(DiagnosticSeverity::HINT), "consider this"),
            diagnostic(None, "no severity"),
        ]);
        assert_eq!(
            found,
            [
                FileError {
                    line: 5,
                    column: 9,
                    message: "mismatched types".into(),
                    source: Some("rustc".into()),
                    code: Some("E0308".into()),
                },
                FileError {
                    line: 5,
                    column: 9,
                    message: "no severity".into(),
                    source: Some("rustc".into()),
                    code: Some("E0308".into()),
                },
            ]
        );
    }
}
