use super::shell::shell_words;
#[cfg(unix)]
use super::shell::{globbing_words, MAX_GLOB_MATCHES};
use super::*;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

mod answers;
mod auto;
mod modes;
mod rules;
mod scopes;
mod shell;
mod subjects;

fn ctx() -> ToolContext {
    ToolContext::new(PathBuf::from("/proj"))
}

fn call(name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: "c".into(),
        name: name.into(),
        arguments: args,
        extra_content: None,
    }
}

fn bash(command: &str) -> ToolCall {
    call("shell", json!({ "command": command }))
}

fn rules(toml_text: &str) -> PermissionRules {
    toml::from_str(toml_text).unwrap()
}

/// Checks `check(input) == expected` for each case of a table; a failure
/// names the case by its index and input.
#[track_caller]
fn check_cases<I, E, O>(cases: &[(I, E)], mut check: impl FnMut(&I) -> O)
where
    I: std::fmt::Debug,
    E: std::fmt::Debug,
    O: std::fmt::Debug + PartialEq<E>,
{
    for (index, (input, expected)) in cases.iter().enumerate() {
        assert_eq!(&check(input), expected, "case {index}: {input:?}");
    }
}

/// Records requests and replays scripted answers.
struct Scripted {
    answers: Vec<PermissionAnswer>,
    asked: Arc<Mutex<Vec<PermissionRequest>>>,
}

impl PermissionPrompter for Scripted {
    fn ask(&mut self, request: &PermissionRequest) -> PermissionAnswer {
        self.asked.lock().unwrap().push(request.clone());
        if self.answers.is_empty() {
            PermissionAnswer::Deny
        } else {
            self.answers.remove(0)
        }
    }
}

fn hooks(
    rules: PermissionRules,
    answers: Vec<PermissionAnswer>,
) -> (PermissionHooks, Arc<Mutex<Vec<PermissionRequest>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let hooks = PermissionHooks::new(
        rules,
        Box::new(Scripted {
            answers,
            asked: asked.clone(),
        }),
    );
    (hooks, asked)
}

/// Replays verdicts and records the calls it was asked about.
struct ScriptedReviewer {
    verdicts: Vec<Verdict>,
    judged: Arc<Mutex<Vec<String>>>,
}

impl Classifier for ScriptedReviewer {
    fn classify(&mut self, call: &ToolCall, ctx: &ToolContext) -> Verdict {
        self.judged.lock().unwrap().push(subject_of(call, ctx));
        if self.verdicts.is_empty() {
            Verdict::Unavailable {
                reason: "no script".into(),
            }
        } else {
            self.verdicts.remove(0)
        }
    }
}

/// Hooks in `auto` mode, the subjects the reviewer judged, and the
/// requests the user was asked.
type AutoHooks = (
    PermissionHooks,
    Arc<Mutex<Vec<String>>>,
    Arc<Mutex<Vec<PermissionRequest>>>,
);

fn auto_hooks(
    rules_text: &str,
    verdicts: Vec<Verdict>,
    answers: Vec<PermissionAnswer>,
) -> AutoHooks {
    let mut rules = rules(rules_text);
    rules.mode = Mode::Auto;
    let (hooks, asked) = hooks(rules, answers);
    let judged = Arc::new(Mutex::new(Vec::new()));
    let hooks = hooks.with_classifier(Box::new(ScriptedReviewer {
        verdicts,
        judged: judged.clone(),
    }));
    (hooks, judged, asked)
}

fn allow(reason: &str) -> Verdict {
    Verdict::Allow {
        reason: reason.into(),
    }
}

fn block(reason: &str) -> Verdict {
    Verdict::Block {
        reason: reason.into(),
    }
}
