//! The agent's own requests: files read and written in the working
//! directory, and permission asked of the user.

use super::*;

impl Shared {
    /// Answer the agent's requests: permissions through the user, files
    /// from the working directory, nothing else.
    pub(crate) fn serve_request(self: &Arc<Self>, id: Value, method: &str, params: &Value) {
        match method {
            // A side request is answered from what the agent knows.
            "session/request_permission" if self.is_side_request(params) => {
                let options = params["options"].as_array().cloned().unwrap_or_default();
                let reject = ["reject_once", "reject_always"].iter().find_map(|kind| {
                    options
                        .iter()
                        .find(|o| o["kind"].as_str() == Some(kind))
                        .and_then(|o| o["optionId"].as_str())
                });
                let outcome = match reject {
                    Some(option) => json!({ "outcome": "selected", "optionId": option }),
                    None => json!({ "outcome": "cancelled" }),
                };
                self.reply(
                    &json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": outcome } }),
                );
            }
            "session/request_permission" => {
                let this = Arc::clone(self);
                let params = params.clone();
                std::thread::spawn(move || {
                    let result = this.ask_permission(&params);
                    let _ = this.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
                });
            }
            // The agent reads and writes through these in its own tools'
            // place, so they pass termide's checks as `read` and `write` do:
            // a rule or plan mode that refuses refuses here too, and what
            // would be asked about is asked unless the user just let the
            // agent at that file. A prompt waits on its own thread, as a
            // permission request does.
            "fs/read_text_file" | "fs/write_text_file" => {
                let this = Arc::clone(self);
                let method = method.to_string();
                let params = params.clone();
                std::thread::spawn(move || this.serve_file(id, &method, &params));
            }
            _ => {
                self.reply(&json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32601, "message": format!("{method} is not supported by termide") }
                }));
            }
        }
    }

    /// Whether the permission checks let the agent's `fs/` request for
    /// `path` through: as a `read`, or as a `write` (judged as an `edit`
    /// too, whose rules name the same files).
    pub(crate) fn file_access(&self, write: bool, path: &str) -> Result<(), String> {
        let ctx = ToolContext {
            session: Some(self.session_view()),
            ..ToolContext::new(self.cwd.clone())
        };
        let call = |name: &str| ToolCall {
            id: String::new(),
            name: name.into(),
            arguments: json!({ "path": path }),
            extra_content: None,
        };
        let calls = if write {
            vec![call("write"), call("edit")]
        } else {
            vec![call("read")]
        };
        let refused = || {
            let verb = if write { "write" } else { "read" };
            format!("termide's permission settings do not let the agent {verb} {path}")
        };
        let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
        let decision = calls
            .iter()
            .map(|call| hooks.decide(call, &ctx))
            .max()
            .unwrap_or(Decision::Ask);
        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny => Err(refused()),
            Decision::Ask => {
                let granted = self
                    .granted_files
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&grant_key(&self.cwd, path))
                    .is_some_and(|writable| *writable || !write);
                if granted {
                    return Ok(());
                }
                let decision = hooks.before_tool_call(&calls[0], &ctx);
                let _ = hooks.take_permission();
                match decision {
                    ToolDecision::Block { .. } => Err(refused()),
                    _ => Ok(()),
                }
            }
        }
    }

    pub(crate) fn serve_file(self: &Arc<Self>, id: Value, method: &str, params: &Value) {
        let write = method == "fs/write_text_file";
        let checked = match params["path"].as_str() {
            Some(path) => self.file_access(write, path),
            None => Err("path missing".to_string()),
        };
        if !write {
            let reply = checked.and_then(|()| read_text_file(&self.cwd, params));
            self.reply(&rpc_reply(id, reply));
            return;
        }
        let reply = checked.and_then(|()| write_text_file(&self.cwd, params));
        if let (Ok(_), Some(path)) = (&reply, params["path"].as_str()) {
            // Surfaces as an edit so an open editor reloads the file.
            let call = ToolCall {
                id: match &id {
                    Value::String(id) => format!("fs-{id}"),
                    id => format!("fs-{id}"),
                },
                name: "write".into(),
                arguments: json!({ "path": path }),
                extra_content: None,
            };
            let _ = self
                .events
                .send(AgentEvent::ToolExecutionStart { call: call.clone() });
            let _ = self.events.send(AgentEvent::ToolExecutionEnd {
                result: ToolResultMessage::text(&call, format!("Wrote {path}"))
                    .with_details(json!({ "path": absolute(&self.cwd, path) })),
            });
        }
        self.reply(&rpc_reply(id, reply));
    }

    pub(crate) fn ask_permission(&self, params: &Value) -> Value {
        let options = params["options"].as_array().cloned().unwrap_or_default();
        let pick = |kinds: &[&str]| {
            kinds.iter().find_map(|kind| {
                options
                    .iter()
                    .find(|o| o["kind"].as_str() == Some(kind))
                    .and_then(|o| o["optionId"].as_str())
                    .map(str::to_string)
            })
        };
        let selected = |chosen: Option<String>| match chosen {
            Some(option_id) => {
                json!({ "outcome": { "outcome": "selected", "optionId": option_id } })
            }
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        };
        // A call of termide's own tool (Codex asks before every MCP call) is
        // judged when it runs on termide's server; asking here too would
        // put up a second card for it.
        let id = params["toolCall"]["toolCallId"].as_str().unwrap_or("");
        if self
            .host_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(id)
        {
            return selected(pick(&["allow_once", "allow_always"]));
        }
        // Codex asks about a call it has already announced by its id alone,
        // with no kind: what the request leaves out is the announced call's.
        let mut tool_call = params["toolCall"].clone();
        if let Some(announced) = self
            .announced
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
        {
            for (key, value) in announced.as_object().into_iter().flatten() {
                if tool_call.get(key).is_none_or(Value::is_null) {
                    tool_call[key] = value.clone();
                }
            }
        }
        let call = permission_call(&tool_call);
        let ctx = ToolContext {
            session: Some(self.session_view()),
            runs_in: command_dir(&self.cwd, &call.name, &tool_call["rawInput"]),
            ..ToolContext::new(self.cwd.clone())
        };
        // The hooks decide the request as they would for the built-in agent:
        // a read-only command or a matching rule passes without a prompt, an
        // unknown one reaches the user, and a session or always grant is
        // recorded so it is asked only once. The user is never troubled with
        // anything the built-in agent would have let through silently.
        let (decision, note) = {
            let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
            // A deletion or a move changes the files it names, so a rule or
            // a mode that refuses editing one refuses it too; whatever else
            // it is asked about as itself.
            let refused_as_edit = matches!(call.name.as_str(), "delete" | "move")
                && changed_paths(&tool_call, &call).into_iter().any(|path| {
                    ["write", "edit"].into_iter().any(|name| {
                        let change = ToolCall {
                            name: name.into(),
                            arguments: json!({ "path": path }),
                            ..call.clone()
                        };
                        hooks.decide(&change, &ctx) == Decision::Deny
                    })
                });
            if refused_as_edit {
                (
                    ToolDecision::Block {
                        reason: "termide's permission settings do not let the agent change it"
                            .into(),
                    },
                    Some(PermissionNote::new(DecidedBy::Rules, false)),
                )
            } else {
                let decision = hooks.before_tool_call(&call, &ctx);
                (decision, hooks.take_permission())
            }
        };
        // Kept for the call's result, so the log says who decided it.
        if let Some(note) = note.filter(|_| !id.is_empty()) {
            self.decided
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id.to_string(), note);
        }
        // The file a let-through read or edit was judged for, so its `fs/`
        // requests are not asked about a second time. Only that one: the
        // other locations and diffs the call lists were never weighed.
        if !matches!(decision, ToolDecision::Block { .. })
            && matches!(call.name.as_str(), "read" | "edit")
            && tool_call["kind"] != "search"
        {
            if let Some(path) = call.arguments["path"].as_str() {
                let write = call.name == "edit";
                *self
                    .granted_files
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .entry(grant_key(&self.cwd, path))
                    .or_insert(write) |= write;
            }
        }
        // Always answer "once": termide stays the source of truth for grants,
        // so the agent keeps asking and termide keeps deciding silently,
        // rather than the agent remembering a rule of its own.
        let chosen = match decision {
            ToolDecision::Block { .. } => pick(&["reject_once", "reject_always"]),
            // The permission hooks only ever allow or block; any allowing
            // verdict answers the request "once".
            _ => pick(&["allow_once", "allow_always"]),
        };
        selected(chosen)
    }
}

/// The files a deletion or a move asks about changes: its locations, and
/// the paths its raw input names.
pub(crate) fn changed_paths(tool_call: &Value, call: &ToolCall) -> Vec<String> {
    let locations = tool_call["locations"].as_array().into_iter().flatten();
    let named = ["path", "file_path", "source", "destination", "from", "to"]
        .iter()
        .map(|key| &call.arguments[*key]);
    locations
        .map(|location| &location["path"])
        .chain(named)
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// A `session/request_permission` `toolCall` as a termide [`ToolCall`], its
/// ACP `kind` translated to the tool name the permission rules speak so the
/// same logic judges it: `execute` becomes `shell` (the command placed under
/// `command`, from the raw input or the title), a `search` is the `read` of
/// the directory it searches (the project, when it names none), `read`/`edit`
/// keep their names, and anything else stands as its kind, which no built-in
/// rule covers and so reaches the user.
pub(crate) fn permission_call(tool_call: &Value) -> ToolCall {
    let title = tool_call["title"].as_str().unwrap_or("").to_string();
    let kind = tool_call["kind"].as_str().unwrap_or("other");
    let name = match kind {
        "execute" => SHELL_TOOL,
        "search" => "read",
        other => other,
    };
    let mut arguments = tool_call
        .get("rawInput")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    // `shell` rules match on the command line and `edit` ones on the path;
    // if the agent gave neither in the raw input, they are read off the rest
    // of the call — for a command, its title is the best stand-in.
    fill_own_call(tool_call, kind, &title, &mut arguments);
    if kind == "search" && arguments["path"].as_str().is_none() {
        let root = ["dir_path", "directory", "cwd"]
            .iter()
            .find_map(|key| arguments[*key].as_str())
            .or_else(|| tool_call["locations"][0]["path"].as_str())
            .unwrap_or(".")
            .to_string();
        arguments["path"] = json!(root);
    }
    if !title.is_empty() {
        arguments["title"] = json!(title);
    }
    ToolCall {
        id: tool_call["toolCallId"].as_str().unwrap_or("").to_string(),
        name: name.to_string(),
        arguments,
        extra_content: None,
    }
}

pub(crate) fn absolute(cwd: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// Where the command of an `execute` call starts: the directory its raw
/// input names (`cwd`, `workdir`, `directory` — the agents' spellings),
/// the session's directory when it names none, and somewhere unknown when
/// what it names is not a directory there is: the command's relative paths
/// are then not known to stay inside the project.
pub(crate) fn command_dir(cwd: &Path, tool: &str, raw: &Value) -> CommandDir {
    if tool != SHELL_TOOL {
        return CommandDir::Cwd;
    }
    let named = ["cwd", "workdir", "directory"]
        .iter()
        .map(|key| &raw[*key])
        .find(|value| !value.is_null());
    let Some(named) = named else {
        return CommandDir::Cwd;
    };
    let dir = named
        .as_str()
        .filter(|dir| !dir.is_empty())
        .and_then(|dir| dunce::canonicalize(absolute(cwd, dir)).ok())
        .filter(|dir| dir.is_dir());
    let Some(dir) = dir else {
        return CommandDir::Unknown;
    };
    // Inside the project, spelled from the project's own path, which the
    // rules read paths against (`/var` is `/private/var` on macOS).
    match dunce::canonicalize(cwd).map(|root| dir.strip_prefix(&root).map(Path::to_path_buf)) {
        Ok(Ok(rest)) if rest.as_os_str().is_empty() => CommandDir::Cwd,
        Ok(Ok(rest)) => CommandDir::At(cwd.join(rest)),
        _ => CommandDir::At(dir),
    }
}

/// The file `path` names, as a grant is kept and looked up by: absolute,
/// without `.` and `..`, and through the symlinks of as much of it as
/// exists — so no other spelling of a path reaches a grant for another
/// file, and every spelling of the granted one does.
pub(crate) fn grant_key(cwd: &Path, path: &str) -> PathBuf {
    let mut lexical = PathBuf::new();
    for part in absolute(cwd, path).components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other),
        }
    }
    let mut missing = Vec::new();
    let mut existing = lexical.as_path();
    loop {
        if let Ok(real) = dunce::canonicalize(existing) {
            return missing
                .iter()
                .rev()
                .fold(real, |path, name| path.join(name));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_os_string());
                existing = parent;
            }
            _ => return lexical,
        }
    }
}

/// Most bytes one `fs/read_text_file` returns: a whole file larger than this
/// is refused, and a range stops at the last whole line within it.
pub(crate) const READ_TEXT_MAX_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn read_text_file(cwd: &Path, params: &Value) -> Result<Value, String> {
    use std::io::Read as _;
    let path = absolute(cwd, params["path"].as_str().ok_or("path missing")?);
    let cannot_read = |error: std::io::Error| format!("cannot read {}: {error}", path.display());
    let file = std::fs::File::open(&path).map_err(cannot_read)?;
    let line = params["line"].as_u64().map(|l| l.max(1) as usize - 1);
    let limit = params["limit"].as_u64().map(|l| l as usize);
    let content = match (line, limit) {
        (None, None) => {
            let mut bytes = Vec::new();
            file.take(READ_TEXT_MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(cannot_read)?;
            if bytes.len() > READ_TEXT_MAX_BYTES {
                return Err(format!(
                    "{} is larger than {} MiB; read it in parts with `line` and `limit`",
                    path.display(),
                    READ_TEXT_MAX_BYTES / (1024 * 1024)
                ));
            }
            String::from_utf8(bytes).map_err(|_| {
                format!(
                    "cannot read {}: stream did not contain valid UTF-8",
                    path.display()
                )
            })?
        }
        (line, limit) => termide_agent_core::read_line_window(
            file,
            termide_agent_core::WindowSpec {
                first: line.unwrap_or(0),
                max_lines: limit.unwrap_or(usize::MAX),
                max_bytes: READ_TEXT_MAX_BYTES,
                max_line_bytes: READ_TEXT_MAX_BYTES,
                count_total: false,
            },
            &|| false,
        )
        .map_err(cannot_read)?
        .lines
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n"),
    };
    Ok(json!({ "content": content }))
}

pub(crate) fn write_text_file(cwd: &Path, params: &Value) -> Result<Value, String> {
    let path = absolute(cwd, params["path"].as_str().ok_or("path missing")?);
    let content = params["content"].as_str().ok_or("content missing")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    termide_fsutil::write_atomic(&path, content.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(json!({}))
}
