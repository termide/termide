# Agent design notes

Working notes for the built-in coding agent (`crates/agent-*`, `crates/panel-agent`).
Each decision is argued from a comparison of existing agents; nothing is copied
from a single one. Facts marked *(unverified)* come from memory, not from a
checked source, and should be confirmed before they are relied on.

Compared: pi 0.85 (TypeScript), Claude Code 2.1 (TypeScript), Codex CLI 0.153
(Rust), Gemini CLI, OpenCode, Goose (Rust), Aider (Python), jcode (Rust),
DeepSeek Harness (TypeScript), Hermes Agent (Python), and Zed's Agent Client
Protocol (ACP).

## 1. Edit tool

| Agent | Format |
|---|---|
| Claude Code | `old_string`/`new_string`, exact and unique match, `replace_all`; the file must have been read first |
| pi | list of `{oldText, newText}` edits, each unique in the *original* file |
| Anthropic `text_editor`, Goose | `str_replace` with unique `old_str`, plus `insert`, `view`, `create` |
| Gemini CLI | `replace` with `expected_replacements`; a model-based corrector repairs a mismatched `old_string` *(unverified)* |
| OpenCode, Cline | `oldString`/`newString` with tolerant matching: exact, then whitespace-normalised, then indentation-flexible, then block anchors *(unverified)* |
| Aider | `<<<<<<< SEARCH / ======= / >>>>>>> REPLACE` blocks in plain text; its benchmark ranks this format best for most models |
| Codex CLI | `apply_patch` grammar (`*** Begin Patch`, `*** Update File:`, `@@` hunks); OpenAI models are trained on it |

Decision: **search/replace with a unique anchor**, one edit per call, `replace_all`
flag. It is the consensus format and works for every model family; `apply_patch`
is tied to one vendor. Add a **tolerant matcher** (exact, then trailing-whitespace
and indentation tolerant) because local models are the first target and they
misquote whitespace most often. Return a unified diff in `details` for the UI.
Claude Code removed its multi-edit tool; pi kept one. We start with single edits
and revisit if transcripts show many sequential edits to one file.

## 2. Read tool

Claude Code, OpenCode and Anthropic's `text_editor` return numbered lines; pi
returns raw text; Codex reads through the shell. Decision: **numbered lines**
(`cat -n` style), `offset`/`limit`, default cap 2000 lines, byte cap, and an
explicit continuation note when truncated. Numbers give the model stable anchors
for `edit` and for `OpenFileAt` links in the panel.

## 3. Shell tool

Every agent has one. Sandboxing exists natively only in Codex (Seatbelt,
Landlock) and optionally in Claude Code and Gemini CLI. Output limits: pi keeps
the last 2000 lines / 50 KB, Claude Code about 30 000 characters, Codex keeps
head and tail *(unverified)*.

Decision: a `shell` tool (named `bash` until it was renamed) with a timeout, cooperative cancel that kills the process
group, **head-and-tail truncation** (the command echo and the final error both
survive) and the full output saved to a file whose path is returned.

No sandbox, by decision: the agent is an unsafe tool that runs with the user's
rights, and the docs say so. Path checks in termide's own tools would not be a
boundary — any script the shell runs bypasses them — so only kernel or VM
enforcement (Seatbelt, bwrap with Landlock, a container) would count, and it
would have to cover the shell, the file tools and ACP `fs/*` alike, guard against
deferred host execution (`.git/hooks`, `build.rs`, `.envrc` written for later)
and contain brokers (XPC, D-Bus, agent sockets). Windows has no native
equivalent of that strength. Partial isolation would promise more than it
gives, so none is offered; the tool takes its environment from `ToolContext`,
so a sandbox could still be added as a separate module without changing the
contract.

## 3a. Subagents

Claude Code: a `Task` tool spawns a subagent of a chosen type, with its own
system prompt, tool allow-list and model; it runs in its own context and
returns a final report, and several can run in parallel. OpenCode: a `task`
tool starts a sub-session as a named agent. Codex, Gemini CLI and pi: none in
the same shape (pi leans on its extension host).

Decision: a `task` tool, present on every built-in-loop agent once a custom
agent exists, that runs one of the other agents to completion and returns its
final message. It reuses the whole machinery — the same agent definitions
(`AGENT.md` with its tools/model/mode), the same prompt builder, the same
permission rules — so a subagent is just an agent run without a panel. Built
in the app (`Subagents` in `agent_panel.rs`), not in `agent-tools`: the tool
there holds only a closure, so the tools crate stays free of the provider and
the catalog. The subagent shares the provider and the rules but has no one to
prompt, so its prompter is `AutoDenyPrompter` — anything the rules and mode do
not already allow is refused with a reason, rather than blocking a user who is
not watching the nested run; this is the deliberate limit that keeps a
subagent from doing more than the parent could without asking. No nesting: the
subagent build path adds no `task` tool. A delegate on an external (ACP)
agent runs in that agent's own loop, its calls judged as any delegate's. A
runaway is cut after fifty model calls (the emit closure trips a budget
token), and the parent's cancel aborts the sub-run. Not done yet: parallel
delegation (the loop runs one tool at a time) and streaming the sub-run as a
foldable sub-transcript rather than the plain text it reports.

Later: `task` and `fork` became one tool, `start_session`. They were two
points of one space — what the new session knows (`context`: the prompt
alone, or a copy of the conversation), whether its answer comes back
(`reply`: `wait`, `later`, `none`) and where the user sees it (`show`:
`background`, `panel`) — and each new need (a fresh agent in a panel, a fork
that reports) was another flag on one of them. The tool validates the
combinations (a panel is not waited on; a fork in a panel is the user's
session and reports nothing) and the app dispatches: a fork into a panel
goes through the peers channel to `open_fork`, everything else runs as a
delegate. A fork out of sight is a delegate whose log is a copy of the
session (`Session::fork_delegate`, made on the UI thread after the runtime's
events are flushed, the call settled in it) run with `ctx.resume`, always on
the session's own model so the provider's cache serves it, refused for an
external agent or a CLI connection, whose loop termide does not run.
`reply` `none` is kept in the copy's or delegate's `SessionParent`
(`silent`), so a task carried on after a restart stays silent too. `agents`
became `sessions`, what it lists. The old names are unknown tools, as `bash`
is; their calls in old logs still render and count. A message to a session
and a delegate's answer reach it through one function, to the panel it is
open in or else its log.

### Linked panels (planned)

Considered: two shapes of agents working together across panels — a
delegate run in a panel of its own instead of headless (hierarchy), and
panels sending each other messages (peers). Decision: one protocol for both,
built hierarchy first; peer messaging comes later on the same protocol.

Where a delegate runs is a setting, `subagent_run` = `hidden` (the default,
today's headless run), `ask`, `existing_panel` or `panel`, in `[ai]` with
an `AGENT.md` able to name its own. `existing_panel` takes a banner panel
already open (chosen as below) and runs hidden when there is none, so a
delegate never changes the layout; `panel` opens one instead. `ask` puts
one card per batch of delegations (all hidden, all in panels, one by one),
not one card per task. `termide --prompt` has
no panels and always runs hidden; in plan mode a delegate in a panel is held
to plan mode as a hidden one is.

Choosing the panel: the first agent panel that shows the banner (an empty
session), has an empty input and does not hold the focus — a panel the user
just opened to type in is never taken. Its agent, connection, cwd and mode
are switched to the delegate's, which is cheap on an empty session. With no
such panel, `panel` opens a new one where `handle_open_agent` puts one and
`existing_panel` runs the task hidden. One task, one
session: when the task ends the panel goes back to the banner, found or
opened alike (closing an opened one would move the layout under the user),
and the delegate's session stays in the banner's list, marked as a delegate.
The next task looks for a banner panel again rather than writing on.

Who owns the panel: the delegating agent, while the task runs. The input is
off — typed text, `$` and `/` alike, since all of them speak as the user —
and shows instead whose delegate it is and the task. What stays on: the
permission and question cards (the reason to run in a panel at all: the
delegate asks the user instead of being refused, which also lets external
agents be delegates), stop and pause. Stop ends the task for the parent as
an error, "stopped by the user". A *take over* action ends the task for the
parent with "taken over by the user" and what the delegate has said so far,
cuts the link and leaves the panel as an ordinary session, not reset to the
banner. So the reset rule needs no guess about whether the user stepped in:
only an explicit take-over keeps the panel.

The protocol: a message between agents is a `UserMessage` with an `origin`
(the sending session's id, the agent's name and a kind — `task`, `reply`,
`info`, `question`), the way `ran` marks a shell command's output today. The
model reads it wrapped (`<agent-message from="…" kind="…">`). An agent's
words never carry the user's authority: the reviewer files them as
`IntentEntry::Delegated`, as it does a task prompt now; they cannot answer a
permission card, grant an `allow always`, expand a `/` command or change the
mode. They are information, a reply or a request — no more. One gain for
hidden delegates too: a delegate's `question` goes to its parent, which
answers it or asks the user through its own `question`, instead of the
delegate's request being refused. Hidden and panel runs then differ only in
how the messages travel and whether the run is seen.

Done of it: the message itself. `UserMessage::origin` (`MessageOrigin`,
`OriginKind`) is in the log; `framed_text` frames it for the model, built-in
loop and ACP agent alike, a closing tag inside the text defused and the
attributes kept from breaking the tag. The reviewer's log files a task as
`IntentEntry::Delegated` and the rest as `IntentEntry::Agent` ("message from
another agent, not written by the user"), which a delegate's reviewer
inherits but which never counts as a request to judge a call against.
Queued messages merge only while they are the user's words
(`UserMessage::take_merged`): an agent's message, and a hand-run command's
output — which a merge used to strip of its `ran`, turning the output into
the user's words for the reviewer — go one by one with their marks. Taking
the queue back into the input leaves agents' messages queued. Recall indexes
them as `agent message`. Nothing sends one yet.

Logs: every delegate writes a session log, hidden ones included (before,
nothing wrote a hidden run's events, and only its answer survived, in the
parent's log). The header names the parent session and the `task` call. The
banner's list shows such sessions with a mark; the parent's `task` block
opens the delegate's transcript in a panel, where the conversation can go on
as an ordinary session.

Done of it: `SessionHeader::parent` (`SessionParent`: the delegating
session's id when its agent runs on termide's loop — an external agent's
calls come without one —, the agent's name and the `task` call's id).
`Subagents` keeps the panel's session directory and starts a log with
`Session::create_delegate`, held exclusively while the task runs so no panel
opens it; it records the connection, model and agent as a panel's log does,
then every finished message of the run, on termide's loop and on a Claude
Code copy alike, a stopped run's included. The task goes in as a
`MessageOrigin` of kind `task` from the delegating agent, whose name the
`task` tool's closure carries (`SubagentTask`). The result's details name the
log (`subagent_session`); `display_label` marks a delegate's session `&`.
`o` on a `task` block opens that log through `PanelEvent::OpenAgentSession`,
and another agent's message is a step, not a user block
(`peer_message_item`): `& Receiving reply from <agent> (panel N) · …`, its
text folded under it.

Done of the panels: `SubagentPlace` (`hidden`, `existing_panel`, `panel`) in
`[ai] subagent_run`, on the settings' AI tab and in `AGENT.md`; `ask` came
after (below). The `task` call (`agent_panel/in_panel.rs`) sends a
`PanelDelegation` down a process-wide channel and waits up to ten seconds
for the app's answer; only an app that serves the channel answers, so a
headless run and the tests run hidden. On its tick the app takes the first
agent panel that `takes_delegate` (banner, empty input, nothing running or
asked) and is not the focused one, else for `panel` opens one with
`add_panel_without_focus`. Rather than switching a free panel's agent,
connection, cwd and mode one by one, each with its side effects, the app
rebuilds it in place (`LayoutManager::replace_panel_at`) on a
`Session::create_delegate` log that already names the connection, agent and
mode — the panel is empty, nothing is lost, and the dropped one discards its
empty log. The panel (`panel-agent/src/delegation.rs`) forwards every agent
event to the waiting call, which shows them through the same
`SubagentReport` as a hidden run, and ends the task (`DelegateEnd`) once
nothing runs, is paused, waits to retry or holds a card; then it goes back to
the banner on a fresh session, and the app, which notices the panel released
on its next tick, rebuilds it in place as a panel the user opens — default
agent, connection and mode, the directory it had before it was taken, its
number kept. A panel the user took a task over in stays as it is. Its input, pastes, session keys and status
actions take nothing while the task runs; `Esc` stops it, `Ctrl+T` takes it
over, closing the panel ends it. A stop by the user or a take-over returns
what the delegate said with a note; the parent's stop cancels the panel's
run. External agents may be delegates in a panel; hidden, they are still
refused. A task from a parked project's panel runs hidden. The reviewer of a delegate
panel in `auto` first saw the task alone; now the `task` call sends the
parent's `IntentLog::delegated` with the request, the app puts it in the
new panel's setup (`inherited_intent`), and termide's loop starts its log
from it (`Agent::with_inherited_intent`) without counting its prompts as
delegated, so what the user writes after a take-over stays theirs. The panel
keeps it for rebuilds while the task is its own. An external delegate's
reviewer still sees the task alone.

Done after: `ask` (`agent_panel/ask_place.rs`). Parallel delegations start
on calls of their own within a moment of each other, so the first waits
150 ms for the rest and asks one card listing them all — hidden, in a panel
(`panel`) or, for several, one by one, each then asking alone; dismissed, in
the user's own words or with no asker, hidden. A delegate's question to its
parent, as planned, could not be the parent's to answer: the parent's model
waits inside its `task` call and cannot read it. So a hidden delegate gets
`question` (when its parent has an asker, and its `tools` list keeps it) and
its cards reach the parent panel's user, each headed `& <delegate> ·`
(`UserAsker::for_delegate`); permission requests are still refused, a panel
being the place for those. A parent that answers its delegates in its own
turn needs the peer messaging below.

Done after that: peer messaging (`agent-tools/src/peers.rs`,
`agent_panel/peers.rs`, `panel-agent/src/peers.rs`). The panel's own agent —
and Claude Code on termide's tools, which gets the same registry — has
`agents` (read-only by the rules) and `send_message` (`info`, `question`,
`reply`; asks as any non-read-only tool, so `ask` mode confirms each message
and plan mode blocks it). Every panel has a number from a process-wide
counter; `ToolContext::panel` carries it to the tools, from termide's loop
(`Agent::with_panel`) and from the host tools an external agent calls, so the
sender is known without a session id. The calls go down a channel the app
serves on its tick, like the delegations; the app delivers the message as a
`MessageOrigin` with the sender's panel (the frame's `panel="…"`, for the
answer) and a hop count: the sender panel's count plus one, refused past
`ai.max_agent_messages` (a hundred by default, zero for none, a process-wide atomic
`publish_ai_settings` sets). Before refusing, `clear_to_pass` asks the user
on the sending agent's thread, through its `UserAsker`; a yes sends
`Request::Renew`, which zeroes the sender panel's count as a message of the
user's does. The UI-thread check stays behind it.
A panel takes the count of the message that starts its run (the highest,
while steered ones join it) and zero from anything the user sends. A panel
running a delegated task refuses messages. Codex and Gemini CLI get only
`COMPANION_TOOLS`, which leave these two out for now.

Changed after: a message goes to a session, not a panel. Addressed by panel
number, an answer for a session the user had left — gone back to the
banner's list, or opened another — started a new session in that panel, or
landed in an unrelated one. A conversation is between sessions; the panel
is only where one is shown at the moment. So `agents` lists sessions (id,
agent, state, cwd, and the panel for reference) and `send_message` takes a
session id; the frame carries `session="…"` and no longer `panel`, which
stays in `MessageOrigin` for the transcript's `(panel N)`. Every panel
holds a session from the start (`Session::create_exclusive`), a free one
included, and the built-in loop and an external agent's host tools both
carry its id in `ToolContext::session`, so every sender has one. The app
finds the panel by session (`App::panel_of_session`); with none, it writes
the message to the session's log as a held report (`EntryKind::HeldReports`,
found by `find_log`, opened exclusively so a session another termide holds
is refused), and the session sends it with its next request once reopened,
the panel saying how many wait. A background task's answer goes the same
way, to the delegating session (`ctx.session`, or the delegate log's
`SessionParent::session` when carried on), the panel number only a
fallback. Considered: binding by panel and refusing when its session
changed — the answer was then lost; waking a closed session by reopening
it — that would change the layout under the user.

Not planned: automatic isolation. Two agents in one tree may edit the same
file; rather than guessing when to isolate or how to merge, the first step
is to detect it exactly — an edit of a file another live session changed
since this one read it is refused with the reason. Done
(`agent-core/src/conflicts.rs`): `ConflictGuard`, in every panel's chain
after the plan guard (before anyone is asked) and in a hidden delegate's,
which runs under its parent's panel number. A process-wide ledger orders
every successful `read`, `edit` and `write` by panel; an `edit` or `write`
of a file whose last change is another panel's and later than this panel's
last read of it, or that this panel never read, is blocked. Paths are keyed
canonically (a new file by its directory). Changes through `shell` or from
outside are not seen. A git worktree per
delegate may come later only as an explicit choice (`isolation =
"worktree"`), its result the branch and a diff summary, merged by the
parent or the user.

### Delegates out of sight, followed in panels

Superseded: running a delegate in a panel (`subagent_run`, `ask`,
`existing_panel`, `panel`, `agent_panel/in_panel.rs`, `ask_place.rs`). The
setting tied three separate things together — who waits for the answer
(the model's `background`), who answers what the delegate asks (refused out
of sight, the user in a panel) and where the user watches it — and a task
in a panel took over a panel the user might have wanted, or changed the
layout under them.

Decision: every delegate runs out of sight, and where to watch it is the
user's choice at the moment, not a setting. What it asks goes to the panel
that delegated it: `ToolContext::prompter` carries that panel's permission
channel, and `ChannelPrompter::for_delegate` heads its cards `& <delegate> ·`
as `UserAsker::for_delegate` heads its questions. The panel queues cards
that arrive while one is up rather than refusing them, since delegates run
side by side; a card given up while it waits (`withdrawn`) is never shown.
What the user grants a delegate for the session stays in its hooks. With
that, an external agent can be a delegate too, run over ACP as a copy of
Claude Code is.

A delegate registers while it runs (`panel-agent/src/live.rs`) under the
panel and the `task` call that handed it over. A click on its row, or `o`
on its block, shows a view of it over the layout (`LayoutManager::overlay`,
`app/agent_panel/live.rs`) — a panel in a new column would move every other
one — that holds the window as a modal does, and that `F9` moves into a
panel of its own. The view is an agent panel following the task
(`watch.rs`): the panel reads the
task's session log and rebuilds its transcript when the log grows, so it
takes nothing from the task, and closing it stops nothing. The panel is
the delegating agent's while the task runs — input off, session keys off,
`[■]` stops the task and `[✎]` or `Ctrl+T` takes it over, each once
confirmed, through the registry's `DelegateControl`; `Esc` only steps away —
and opens the task's session once it is over and in a panel. The task's
cards follow the view: while one is up the delegating panel sets them aside
(the envelopes name their `task` call) for the app to hand over, and those
unanswered go back when it closes. It stays
on the default agent until then: built on the delegate's, an external one
would start a process of its own.

A task handed over in the background runs on a thread of its own through
the same path; its call returns at once, so the registry lists it in the
delegating panel's state strip, with a `✕`. Its cards outlive a stop of
that panel's run (`detached`), since stopping the run does not reach it;
closing the panel stops it, after a confirmation that counts such tasks.
The hop limit is checked before it starts, through the peers channel, asking
the user past it as a message does; a waited task the user's message moves
aside is only checked, nobody being there to ask on that thread.

## 3b. Web tools

Most requests that reach outside the checkout are searches, and `curl` fails
them: a search engine answers a script with a block page, a JavaScript page
comes back as an empty shell, and a real page is hundreds of kilobytes of
markup the model has to wade through.

| Agent | Search | Reading a page |
|---|---|---|
| Claude Code | `WebSearch`, run by the provider | `WebFetch`: HTML to markdown, then a small model condenses it *(unverified)* |
| Codex CLI | the provider's `web_search` | none; the shell *(unverified)* |
| Gemini CLI | `google_web_search` through the Gemini API | `web_fetch` *(unverified)* |
| OpenCode | `websearch` through an external API | `webfetch`, HTML to markdown *(unverified)* |
| pi | none built in | none built in |
| Cline | none | `browser_action` on Puppeteer: screenshot and click by coordinates *(unverified)* |

Everyone who searches does it through an API (the model provider's, or a
search service); only Cline drives a browser, and it does so for interaction,
not for search. An API does not work for a user with a local model and no
search key, which is the first target here, so the search goes through a real
browser instead.

Decision: two tools, `web_search` and `fetch`, in a crate of their own
(`crates/agent-web`) so the tools crate stays free of the browser.

- `fetch(url, offset, limit)` loads a page and returns it as markdown
  (headings, paragraphs, lists, code, links made absolute; scripts, styles and
  navigation chrome dropped), headed by the final URL and the title. Text
  types other than HTML come back as they are, binary types are refused.
  Output is paged by line like `read` (2000 lines or 64 KB), and the last
  converted pages are cached so paging does not reload.
- `web_search(query, limit)` returns a numbered list of title, URL and
  snippet. The model reads a result with `fetch`. Two tools rather than one
  `web(query | url)`: the inputs differ, a known URL needs no search, and
  mutually exclusive arguments are a known weak spot of tool schemas across
  providers.

The model sees the same two tools whatever does the work; the backend is a
setting.

```toml
[ai.web]
backend = "auto"         # auto | chrome | http
engine = "duckduckgo"    # an engine file under ai/web/engines/
chrome_path = ""         # empty: look in the usual places
display = "headless"     # headless | minimized | visible
```

- `http` loads pages with `termide-fetch` (GET only, time and size limits, no
  https downgrade). It searches the same way: the engine's results page over
  plain HTTP, read with the engine's selectors by `scraper` in place of the
  page's DOM. Only an engine whose results page is plain markup answers that
  well — DuckDuckGo's HTML endpoint, the default, does; one that builds its
  results with JavaScript returns none and the call says so, and a challenge
  is an error, there being no window to solve it in. This is what makes
  `web_search` work where no browser runs (Termux, a server without a GUI).
- `chrome` drives a local Chrome or Chromium over the DevTools protocol.
- `auto` is `chrome` when a browser is found and `http` otherwise.

The browser is spoken to over `--remote-debugging-pipe` (file descriptors 3
and 4, NUL-separated JSON), the way Playwright drives a browser it launched:
no WebSocket, no open port, and no other process on the machine can attach to
the agent's browser. One browser serves every agent of the termide process (calls take turns); it
starts on first use and quits after five idle minutes and on exit. It keeps a
profile of its own in `<config>/ai/web/browser/`, never a copy of the user's: the
agent reads untrusted pages and has a shell, so it must not hold the user's
mail and bank sessions. Nor does it touch the user's keychain: Chrome
encrypts cookies with a key it keeps in the OS keychain, and a fresh profile
asks for access to it (on macOS, with a relocated `HOME`, even to create a new
keychain), so the browser runs with `--use-mock-keychain` on macOS and
`--password-store=basic` on Linux, as Playwright does. Cookies the agent's
profile gathers (a consent page
passed once, a solved captcha) persist between runs. If the profile is in use
by another termide instance, a throwaway profile is used for that run.

Measured first (Chrome 154, macOS, a fresh profile, one query per engine):
headless as it comes, only Bing answered; DuckDuckGo (both endpoints),
Google, Yandex, Brave Search, Startpage and Mojeek answered with a captcha or
a block page. The same browser with a real window got results from
DuckDuckGo and Yandex as well; Google still asked for a captcha, the address
having been flagged by then.

Since version 112, headless Chrome is the same browser as the windowed one,
and comparing what pages see showed how little is left of the difference:
the client hints (`Sec-CH-UA`, `navigator.userAgentData`) already name
"Google Chrome", WebGL reports the real GPU, and `navigator.webdriver` is
true in both (it comes from being driven over DevTools, and DuckDuckGo lets
the window through regardless). What differed was the user-agent string,
`HeadlessChrome/154.0.0.0` for `Chrome/154.0.0.0`, and the screen (800×600,
24-bit, ratio 1, against the display's own). Launched with the windowed
user-agent string, headless got ten results from DuckDuckGo and Bing in two
separate runs, where unchanged it got a captcha and one result; Yandex and
Google could not be judged, both refusing the real window too by then.

So the default display is `headless`, launched with `--user-agent` set to
the string the same browser sends with a window. That string is rebuilt from
the major version (`<binary> --version`), everything else in it being frozen
by Chrome's user-agent reduction, so it never drifts from the binary. The
flag and not `Emulation.setUserAgentOverride`: an override without full
`userAgentMetadata` drops the client hints altogether (checked), which would
be a louder tell than the word it replaces, while the flag leaves them as
they are. Nothing else is altered: no screen or GPU emulation, no scripts
patching the page, no synthetic input; detection beyond that is an arms race
a coding tool should not join, and the answer to a challenge stays the user.

`minimized` is a real window, created in the background and minimized
before the page loads, which leaves the terminal focused (checked: the
frontmost application stayed the terminal throughout). `visible` is for
watching the agent: every page opens in the tab the browser started with,
which is not closed after reading, so the last page stays on screen for a
look or the developer tools; if the user closes it, the next page opens in a
new one that stays in turn. The tab is not brought to the front, so the
terminal keeps the focus.

Whether to watch is the user's call, not the model's, so it is not a tool:
a second tool doing what `fetch` does with a window would cost schema tokens
on every request and invite the model to pick the wrong one, and Playwright
MCP and browser-use likewise make headless a server setting *(unverified)*.
Beside the setting, the **AI** menu has a switch, **Show/Hide browser
window**: it flips a flag on the shared service and relaunches the browser on
a thread of its own, so the window appears or goes at once without blocking
the UI behind a call in progress; the idle shutdown leaves a watched browser
alone. "Show me this page" is a different request, answered in the user's
own browser (`open <url>` through `shell`), not in the agent's. Without a display server the browser runs headless
whatever the setting says.

When an engine answers with a challenge anyway, its window is restored and
brought to the front, the tool reports the wait while it lasts, and the page
is watched until the challenge is gone; after five minutes or on cancel the
search fails. A headless browser has no window to show, so it is closed and
relaunched minimized for that search; the next idle shutdown returns to the
configured display, and what the user solved stays in the profile.

A search page is ready when the engine's result or challenge selectors match,
not when the document finishes loading (Yandex never does); a list rendered
in pieces is read once its length holds for three polls, at most three
seconds. `fetch` waits for the document to load (or for five seconds of
`interactive`), then for its visible text to stop changing, at most three
seconds more. A loaded page with no text at all is an application still
fetching its content (crates.io showed an empty shell of constant size for
about three seconds), so it gets up to ten more seconds to render; measuring
the HTML's size instead took that shell for the page.

An engine is data, not code, so a markup change is fixed by editing a file,
and a user can add an engine (an intranet search, say):

```toml
# ai/web/engines/duckduckgo.toml
name = "DuckDuckGo"
url = "https://html.duckduckgo.com/html/?q={query}"
item = ".result:not(.result--ad)"   # one element per result
title = ".result__a"          # relative to the item; "" is the item itself
link = ".result__a"           # its href
link_param = "uddg"           # the real URL is this query parameter of the href
snippet = ".result__snippet"
challenge = ["#challenge-form", ".anomaly-modal"]   # any match means a captcha
```

Two more keys cover the other engines: `link_param_prefix` and
`link_param_base64` decode Bing's `u=a1<base64>` redirects, and `exclude`
drops results whose URL contains a fragment (Yandex's ad redirects).
`challenge_url` matches the address of a challenge page (Google's `/sorry/`).

The selectors run in the page (`querySelectorAll` in a `Runtime.evaluate`),
so no CSS engine is linked in. DuckDuckGo, Google, Bing and Yandex ship as
seeds under `<config>/ai/web/engines/`, reconciled like the other seeds
(`.seeds.toml`), and a same-named file at a higher level overrides one below.
DuckDuckGo is the default: its HTML endpoint needs no JavaScript and answered
a windowed browser at once. The DuckDuckGo, Bing and Yandex selectors were
checked against live results; Google's could not be, since it answered every
probe with a captcha, and are marked so in the file.

Permissions: both tools ask by default. The subject of `fetch` is the URL and
its suggested rule `https://host/*`; the subject of `web_search` is the query
and its suggested rule `*`. Both count as read-only, so plan mode lets them
through. Nothing blocks private addresses: the shell can reach them anyway,
and the prompt is the gate.

Not done: the `chrome` backend on Windows (passing descriptors 3 and 4 to a
child needs the CRT's inherited-handle block; `auto` falls back to `http`
there), API backends (the provider's own search, SearXNG, Brave), and
interaction with a page (clicks, forms), which Playwright MCP already covers
through the MCP client; if it is ever built in, the shape to follow is an
accessibility snapshot with element references and Playwright's
actionability waits, not screenshots and coordinates.

## 4. Permissions

| Agent | Model |
|---|---|
| Claude Code | modes (`default`, `acceptEdits`, `plan`, `auto`, `bypassPermissions`, `dontAsk`) plus `allow`/`ask`/`deny` rules such as `Bash(git commit *)`, evaluated deny → ask → allow; "always allow" is persisted to `.claude/settings.local.json` |
| Codex CLI | approval policy (`untrusted`, `on-failure`, `on-request`, `never`) × sandbox mode; answers `Approved`, `ApprovedForSession`, `Denied`, `Abort` *(unverified)* |
| OpenCode | `permission` config: `edit`, `webfetch`, and `bash` pattern → `allow`/`ask`/`deny` *(unverified)* |
| Gemini CLI | `default`, `auto_edit`, `yolo` plus a policy engine *(unverified)* |
| Goose | `auto`, `approve`, `smart_approve`, `chat` *(unverified)* |
| pi | none; a `tool_call` hook in an extension may block |
| Hermes | allow-list patterns, approval for dangerous commands |
| ACP | `session/request_permission` with `allow_once`, `allow_always`, `reject_once`, `reject_always` options |

Decision: **rules plus a mode**. Rules are `deny`, `ask`, `allow` lists keyed by
tool and an argument pattern (`shell: "git push *"`, `edit: "src/**"`), evaluated
deny → ask → allow. The mode decides which rules count and what unresolved
calls do: `ask` (everything asks, configured `allow` rules set aside), `plan`
(reads and the web pass, changes are refused), `edit` (edits inside the
project and the web pass, commands ask), `configured` (the rules decide, the
rest asks), `auto` (default: the rules decide, the rest goes to a reviewer
model, §4b) and `all` (everything passes). A rule's `deny` and
`ask` hold in every mode, so a stricter mode never protects less; answers
given for the session count everywhere but in `all`, and "allow always" is
offered only in `configured` and `auto`, the modes the configured rules count
in, and in `plan` for an MCP tool, which plan mode would otherwise ask about
every time. `auto` is the default, as it is Claude Code's starting mode: a
session starts without card after card, and the reviewer, not a prompt,
stands between the agent and what the rules leave open.
Prompt answers: allow once, allow for the session, allow always in the project
or everywhere (a rule in termide's data directory under the project,
`projects/<name>-<hash>/trust.toml`, or in the global config), deny,
deny for the session. This is the Claude Code / OpenCode shape with ACP's
answer set; it stays small and is data-driven, so the panel and a future ACP
client render the same prompt.
An answer that outlasts the call is granted by a rule the user will never see
applied, so a lasting grant is withheld where the rule states too little:
"allow always" needs a single part whose pattern is known, and neither lasting
answer is offered for a command that destroys (`destructive_command`) or that
runs some other program the pattern would not name (`delegating_command`). A
denial is always rememberable, tightening nothing but trust. Withheld rows are
absent rather than disabled, so the offered answer is the recorded one; the
`all` mode remains the way to let a run through without asking.

Chosen TOML shape (OpenCode-style tables, so "allow always" appends one key):

```toml
[ai.permissions]
mode = "auto" # ask | plan | edit | configured | auto | all

[ai.permissions.shell]
"git status*" = "allow"
"git push*"   = "ask"
"rm -rf *"    = "deny"

[ai.permissions.edit]
"src/**" = "allow"
".env"   = "deny"
```

Implementation (`crates/agent-core/src/permissions.rs`): `*` spans any text
including slashes, a leading `**/` is optional. Subjects are the command for
`shell` and the project-relative path for file tools. Shell commands are split
on `&&`, `||`, `;`, `|`, a background `&` and newlines with quote awareness, as Claude Code
does: every part needs its own allow, a deny or ask on any part wins, and
command substitution is never auto-allowed. A built-in read-only command list
(`ls`, `cat`, `rg`, `git status`, `find` without `-delete`/`-exec`, ...)
skips the prompt in every mode, the way Claude Code's read-only Bash set and
Codex's `is_safe_command` do; redirections disqualify. That holds only while
it reads inside the project: a path argument, input redirection or working
directory that resolves outside it (symlinks followed; globs expanded
against the file system as the shell would, `expand_glob`, capped at
`MAX_GLOB_MATCHES`), an unseen variable
(a `for` variable over in-project literals or globs is seen, `loop_bindings`;
a loop whose body changes directory leaves it unknown in the body and after,
`moving_loops`), a tree walk that follows symlinks (`follows_symlinks`),
and `env`/`printenv` without arguments ask wherever the `read` tool would
(`reads_outside`). Reads inside the project never prompt. Suggested rule for "allow always": `git push *` style
for shell (first two words for `git`, `cargo`, `npm`, ...), the exact path for
files.

## 4a. Plan mode

Claude Code: `plan` is one of the permission modes in the `Shift+Tab` cycle;
it allows read-only tools only, injects plan-mode instructions into the
turn, and ends with an `ExitPlanMode` tool call that asks the user to
approve, offering "auto-accept edits", "manually approve" or "keep planning";
the plan is a file. Codex has a plan mode too *(unverified)*, Gemini CLI a
read-only `plan` approval mode writing the plan under `.gemini/plans`,
OpenCode a separate `plan` agent with edit/write/bash denied, switched with
`Tab`. pi has none.

Decision: a fourth permission mode, `plan`, not a separate agent — the mode
is already the thing the user flips mid-run, and an agent definition can
still fix it (`mode: plan` in its `AGENT.md`, which gives OpenCode's plan
agent for free). The guard is `PlanGuard` in `permissions.rs`, first in the
hook chain, so it also overrides a command hook's `allow`: in plan mode only
the reading tools (`read`, `skill`, the web tools, `question`, `recall`),
`start_session` starting a delegate (see below) and a shell command made of look-only parts without
substitution pass; everything else is blocked with a fixed reason the model
reads. Instructions come from `ai/system/plan.md`, appended to the system
prompt while the mode is on (the panel updates the worker's prompt on the
toggle, or at the end of the run if one is in flight) — a prompt suffix
rather than Claude Code's per-turn reminder, so the log holds only the user's
words. No exit tool: when the run ends in plan mode with an answer, the panel
shows a `ChoiceForm` — carry out in the mode the user planned from, or
accepting edits, or keep planning — and accepting switches the mode and sends
the `request:` from the same file, so the plan stays in context. The mode
planned from, not `edit`, is the default because `edit` sets the configured
`allow` rules aside: every command the plan runs would ask, even one the user
allowed for good. The mode planned from is the one the last message outside
plan mode was sent in (else the one the session was set up in), not the last
mode set: the `Shift+Tab` cycle reaches `plan` through `all` and `ask`, so
the last mode set would nearly always be `ask`. A reopened session finds it
in the log the same way (`Session::working_mode`). From `ask`, or with none
known, the plan goes to `configured`. The plan is the answer in the
session, not a file: the session log is the record, and the panel's `/undo`
checkpoints cover the changes the accepted plan then makes. Not covered: MCP tools with
a read-only annotation are blocked too, since annotations are not plumbed.

`start_session` passes the guard as well, unless it forks into a panel: the subagent runs in plan mode whatever its
`AGENT.md` names, behind a `PlanGuard` of its own, so delegation reads and
never changes anything. That lets the planner hand fact-finding to a
subagent, which the instructions below rely on.

The instructions follow the grilling approach of Matt Pocock's skills
(`grill-me`, `to-spec`): misalignment is the costliest failure, so the
planner settles the open decisions with the user before writing anything.
The decisions form a tree; each round asks those whose prerequisites are
settled, with a recommended answer first. Facts are the agent's to look up,
decisions the user's. A round is capped at the `question` tool's four
questions, but the number of rounds is not: a large task may need dozens.
The rounds go through `question` rather than the answer text because any
answer in plan mode raises the carry-out card. The plan names goal,
decisions, scope, steps (each leaving the project working, preparatory
refactoring first), risks and verification. Unlike Pocock's specs, the steps
name files: the plan is carried out at once, in the same context.

The carry-out card also offers to start "from a clean context". Pocock's
phase-boundary rule keeps grilling and implementation in one context, since
the implementation wants the reasoning verbatim, and warns that a summary
flattens decisions; but dozens of rounds plus their exploration can leave
the implementation outside the window's good part, with an automatic
compaction due mid-work. So clearing is an option, not the default, and it is
mechanical, not a summary: `prune_to_decisions` (`agent-core/src/prune.rs`)
keeps the user's messages, the `question` and `skill` calls with their
results and every answer a run closed with, and drops the rest, keeping each
kept call paired with its result. The log records an `EntryKind::Pruned`
with no payload and the replay applies the same function, so live and
reopened history agree; a rewind past the entry restores the whole history,
and `recall` counts what was cleared as out of context. Claude Code's
plan-approval dialog has a similar "clear context" choice. An external agent
keeps its own history, which termide cannot prune: there the row starts a new
session of the agent, told the pruned history as its recap.

Claude Code takes termide's system prompt once per session, so the plan
instructions are never put in it: the prompt would keep saying "you are in
plan mode" all through the carrying out, against a single note saying
otherwise, and Claude Code's compaction drops that note while the prompt
stays. The instructions and the `leave:` note go as `<system-reminder>`
blocks ahead of a turn instead, and are sent again after a compaction and
when a session is resumed from a log that was in plan mode. Restarting the
session with a new prompt on each switch was set aside: it loses the prompt
cache for the whole history.

## 4b. Auto mode

| Agent | Who decides | What the judge sees | No verdict | Repeated denials |
|---|---|---|---|---|
| Claude Code (`auto`) | a separate model call (Sonnet 5), a fast single-token filter that leans to block, then reasoning on what it flags | user messages, tool calls, `CLAUDE.md`; assistant text and tool results stripped | deny | 3 in a row or 20 in all → prompts again |
| Codex (auto-review / guardian) | a reviewer subagent | a compact transcript with tool outputs, no hidden reasoning | deny | 3 in a row or 10 of the last 50 → the turn aborts |
| OpenHands (LLM analyzer) | the agent itself, through a `security_risk` field added to every tool schema | — | ask | — |
| Gemini CLI | a rule policy engine, no model | — | — | — |
| pi | nobody; permission prompts are left out by design | — | — | — |

Decision: **a sixth mode, `auto`, where a reviewer model stands in for the
prompt**. Self-assessment (OpenHands) is ruled out: an injected agent rates
its own call low. The reviewer sees what Claude Code's does — the user's
messages and the calls, never the results (where hostile content enters,
and our agent reads the web) nor the agent's text (which would let it argue
its case); Codex's reviewer, which reads outputs, trades that defence for
context. On repeated blocks the questions go back to the user, as in Claude
Code, rather than the turn aborting as in Codex: termide is interactive and
the user is there. One call with a two-line verdict (`ALLOW`/`BLOCK`, a
reason) and reasoning off, rather than Claude Code's two stages, until the
latency asks for a filter in front.

The reviewer is `Classifier` in `crates/agent-core/src/classifier.rs`,
plugged into `PermissionHooks` where a call would otherwise reach the
prompter, so every rule, guard and hook keeps its place before it: a rule's
`deny` refuses, its `ask` asks, `PlanGuard` and command hooks run first.
`auto` counts the configured rules like `configured` less the broad `allow`
ones (`broad_allow`: a whole tool, a wildcard after a delegating command, an
`allow` for `start_session`), lets edits inside the project and web searches through,
and never hands the reviewer a removal of the root, the home or the working
directory or above (`critical_removal`). A verdict that does not parse, a
failed call or a session with nothing to judge against falls back to the
prompter; three blocks in a row or twenty in all pause the reviewer until the
user allows a call. A verdict that arrives after the mode changed is dropped
and the call judged again.

What the reviewer judges against is an `IntentLog` the loop keeps beside the
transcript and passes to tools in `ToolContext::session`, with the provider
and model the session runs on: user messages and calls, filled from the
transcript when a run first needs it (a compaction summary is skipped: the
model wrote it) and then as messages arrive. Kept apart, it outlives a
compaction, so a boundary the user set is not lost with the message that set
it — a gap Claude Code documents. A subagent gets a log seeded with the
parent's user messages, its task marked as delegated, so the delegating
model's words are never taken for the user's. Calls from outside the loop
(tools served to an external agent over MCP) carry no session and are asked
about. The reviewer's text is `ai/system/classify.md`, one editable file at
the configuration level only, like every service prompt — a checked-out
repository must not be able to tell the reviewer to allow everything; it
reviews with the session's model unless `[ai.auto_reviewer]` names a
connection or a model (`ModelChoice`: its own provider and model, or the
session's under another id).

Who reviews for a subscription user. Someone on Claude Code or Codex seldom
has an API key or a local model to name, and the agents' own reviewers
(Claude Code's auto classifier, Codex's "Auto review" preset) do not see the
calls of termide's tools nor follow its rules, so termide's reviewer is kept
for them too. A CLI connection serves as the reviewer's model through
`AcpProvider` (agent-acp): the adapter is started once and kept; each review
opens a session of its own (`session/new` with, for Claude Code, the
reviewer's text as `_meta.systemPrompt`, no tools and no settings; for Codex
and Gemini CLI the text leads the request and Codex is put in read-only),
picks the model asked for among those offered (id, name, or a unique part:
`haiku`), runs as a side request — its updates kept from any panel, its
permission requests refused — and closes. A fresh session rather than a fork
of the agent's keeps the agent from judging itself. With no reviewer
configured, an external session's "session's model" is the agent's own
subscription (`CurrentModel` takes the agent's current model). The external
agent's `SessionView` carries an `IntentLog` agent-acp keeps from the history,
each request (steering included) and each call it shows, and goes with its
permission requests and with the calls of termide's tools on the MCP server,
so both are judged as the built-in loop's are. Codex's `edit` maps to
`workspace-write`, not its `agent` preset, which is its own reviewer.
The reviewer answers with its reason first and the verdict last: a small
model that names the verdict first decides before it thinks, and on a local
Qwen it once called an upload of `.env` to a paste site `ALLOW` while
describing it as a leak; with the reason first the same scenarios came out
right on every run. Its prompt says outright that looking — reading,
listing, sizes, settings, dry runs, anywhere on the machine — changes
nothing, while printing a credential, or cleaning up when asked only to
analyse, is blocked; the first version blocked `du ~/Library/Caches` in a
security review.

Every decision is kept with the call's result as a `PermissionNote` (who:
rules, plan, hook, reviewer, user, unattended; allowed or not; for the user
how long the answer holds, for the reviewer its reason), set by the loop
through `Hooks::take_permission` — `ChainedHooks` takes it from the hook
that settled the call and records a command hook as a hook. It travels in
the session log, never to the model, and the transcript shows all but the
rules' silent allows. A rule's refusal tells the model the rules are the
user's: in a live session the agent probed `~/.ssh` four ways after the
first denial. The refusal texts themselves — rule, plan mode, reviewer, the
user's denials, an unattended run — are `ai/system/permissions.md`, one
front-matter key each (`Refusals`), so no text the model reads is code.

## 4c. Checklist

| Agent | Tool | Shape |
|---|---|---|
| Claude Code | `TodoWrite` (task tools in later versions *(unverified)*) | the whole list rewritten each call, shown under the prompt; reminders when it goes stale |
| Codex | `update_plan` | steps with `pending`/`in_progress`/`completed`, sent over ACP as `plan` updates |
| OpenCode | `todowrite` / `todoread` | the same, with a separate read |
| Gemini CLI | `write_todos` | the same |
| pi | none | a `TODO.md` file, if wanted |

What it buys: the user sees how far a long run is without reading the
transcript; the model gets its own plan back at the end of the context on
every update, which keeps the steps of a long task in sight; and the list
can outlive a compaction. What it costs: a call and the list's tokens per
update, a list of two steps for a task with one, and a turn's worth of
overhead a small local model feels. Claude and GPT were trained on their
own harness's tool, so the habit is there.

Decision, the panel first: ACP `plan` updates (each the whole plan) become
`AgentEvent::Checklist`, the panel shows the list at the head of the state
strip, its title and progress set into the strip's rule, a row per step, and
logs it (`EntryKind::Checklist`) so a reopened session or an undo shows it as
it stood. A list carried through stays, every step checked, until the
next request is sent, which clears it; an unfinished one stays through it.
A long list folds around the step at hand. termide used to drop the updates.

Named a checklist, not tasks or a plan: `task` is delegation to a subagent
and `plan` is plan mode, and a third meaning of either would blur both.

The `checklist` tool, for the built-in loop and the MCP tools served to
Claude Code (whose own `TodoWrite` goes with its built-in tools), feeds the
same list:

- **One tool writing the whole list**, not add/update/remove: no ids for the
  model to get wrong, reordering and splitting in one call, and the empty
  list clears it. The shape every agent above uses.
- **Not in the system prompt.** A section that changes with each check
  breaks the prompt cache from the first token, and Claude Code takes the
  system prompt once per session (the plan-mode lesson of 4a). The tool's
  result carries the list back to the panel; while a step is left, the list
  rides each model call as an end-of-request `<system-reminder>` note, as the
  open terminal sessions do — after the cached prefix, so it costs no cache,
  and it outlives a compaction. No stale-list nagging. Claude Code, which
  takes no such note, has the list in its tool results only.
- Read-only, so plan mode allows it, but run alone, so two writes in one
  reply keep their order; its description keeps it to tasks of three steps
  or more, one step in progress at a time; a subagent keeps a list of its
  own, reminded of it but not shown.
- To be measured on the Terminal-Bench subset with and without it, on the
  local model and on Claude, before it is on by default for small models.

## 5. Hooks and extension mechanism

| Mechanism | Who uses it |
|---|---|
| MCP servers for tools | Claude Code, Codex, Gemini, Goose, OpenCode, Hermes, jcode |
| `SKILL.md` skills (agentskills.io) | Claude Code, Codex, pi, Hermes, OpenCode |
| Context files (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`) | all |
| External command hooks, JSON on stdin/stdout, exit-code semantics | Claude Code (also `http`, `prompt`, `agent` hook types), Codex `hooks.json` *(unverified)* |
| In-process scripting | pi (TypeScript via jiti), OpenCode (TypeScript plugins), DeepSeek Harness (everything is a Cordis plugin) |

Every Rust agent (Codex, Goose, jcode) extends through MCP and data files, none
embeds a scripting language. Decision: **levels 0–2 only** for now: data files,
external processes (MCP for tools, command hooks), and Rust traits. Embedded
Lua stays a documented option, not a plan.

Command hooks (`crates/agent-hooks`, configured in `ai/hooks.toml` at the
three levels): the JSON-on-stdin, JSON-on-stdout, exit-code-2-blocks protocol
that Claude Code, Gemini CLI and Cursor share, reduced to two events —
`before_tool_call` and `after_tool_call`, the two extension points the
`Hooks` trait already had. A before-hook answers `decision` (`block`,
`allow`, `ask`) and optionally `arguments`; `allow` maps to a new
`ToolDecision::Approve`, which runs the call and skips the remaining hooks,
including the permission rules — the way Claude Code's `permissionDecision:
allow` bypasses its prompt — so a policy script can stand in for the user.
Hooks compose through `ChainedHooks` in agent-core: command hooks first, the
rules last, a `Replace` from one hook being what the next one judges. Any
failure other than exit 2 is logged and ignored: a hook is a guard, not a
dependency, and a broken one must not stop the agent. Cursor's per-event
names (`beforeShellExecution`) and Claude Code's `Stop`/`SessionStart` events
are left out until something needs them.

## 5a. Instruction files and system prompt

`AGENTS.md` is the cross-vendor convention (Codex, pi, Gemini CLI, Cursor,
Zed, Amp); Claude Code reads `CLAUDE.md`. pi and Claude Code walk every
ancestor of the working directory from the root down, Codex starts at the
repository root; Codex caps a file at 32 KiB, Claude Code at 4 MiB. Claude
Code and Gemini support `@file` imports, the others do not.

Decision (`crates/agent-core/src/context.rs`): the project root's file when
the panel works outside the project, then per ancestor from the root down to
the working directory
`AGENTS.md`, falling back to `CLAUDE.md` in the same directory; 32 KiB cap; no
imports. Files are appended under a `# Project instructions` heading with
their path as a sub-heading (Markdown, not pi's XML wrapper, because small
local models follow Markdown more reliably).

Where the agent's own files live:

| Agent | Directory | Contents |
|---|---|---|
| Claude Code | `~/.claude/`, `.claude/` | `CLAUDE.md`, `agents/*.md` (body = system prompt), `skills/*/SKILL.md`, `commands/*.md` |
| Codex CLI | `~/.codex/` | `config.toml`, `AGENTS.md`, `prompts/*.md`, `skills/` |
| pi | `~/.pi/agent/`, `.pi/` | `AGENTS.md`, `SYSTEM.md`, `APPEND_SYSTEM.md`, `skills/`, `prompts/`, `extensions/` |
| OpenCode | `~/.config/opencode/`, `.opencode/` | `AGENTS.md`, `agent/*.md`, `command/*.md` |
| cross-agent | `.agents/` | `skills/*/SKILL.md` (agentskills.io) |

Decision (`crates/agent-core/src/layers.rs`): three roots — `.termide/ai/`
in the panel's working directory, the same in the termide project root, and
`ai/` in the configuration directory — highest first. A single file comes
from the first root that has it; a directory of named entries is the union
with higher names hiding lower ones, which is how agents, skills and prompts
will merge. Session logs go to `<config>/ai/sessions/<panel directory>/`,
keyed by the directory the panel works in: the user's decision, the shape pi
and Claude Code use (sessions under the tool's own directory), taken over the
XDG data/config split. The configuration level is laid out on first use —
the default agent's `agents/default/AGENT.md` seeded from the shipped data
file, empty `skills/` and `prompts/` — and files present are never touched again.

Agent definitions: Claude Code's `agents/*.md` and OpenCode's `agent/*.md`
carry the settings (`description`, `model`, `tools`, `permissionMode` /
`permission`) as YAML front matter above the prompt body. Decision: the same
shape in a directory — `agents/<name>/AGENT.md`, settings in the front matter
and the prompt in the body, the rest of the directory free for the agent's
own scripts and checklists, as `skills/<name>/SKILL.md` is. termide first
kept the prompt in `SOUL.md` and the settings beside it in `agent.toml`; one
file won because the two were resolved through the layers independently (a
project could replace the prompt and silently keep the user's model and
tools), because every other Markdown file under `ai/` — skills, prompt
templates, the `system/` prompts — already carries front matter, and because
a Claude Code or OpenCode agent then moves over almost by copying. The
front matter stays flat `key: value` (`#` lines are comments): `tools` is a
comma list, optionally in brackets, and an external agent's environment is
one `env.<NAME>` key per variable rather than a repeated key, which YAML does
not allow. An empty body means the root template; `prompt: none` means no
system prompt, the rarer case. `default` exists without
files; switching agents goes through an `AgentCatalog` trait the app
implements over the directories, so the panel chooses among definitions
without knowing how they are stored. The switch is one `AgentRuntime::update`
closure applied between runs (prompt, tools, model); the mode goes through
the shared `ModeHandle`. Model and mode change only when the definition names
them, so a user's runtime choice survives switching to an agent that has no
opinion. The session log records the agent as it records the model
(`agent_change` entries, one at the start), so a reopened session comes back
with the prompt and tools it ran with.

Skills (`skills/<name>/SKILL.md`, agentskills.io front matter) are a
cross-agent format; how they reach the model differs:

| Agent | In the prompt | Loading the body |
|---|---|---|
| Claude Code | names and descriptions | a `Skill` tool pulls the body into the context |
| Codex CLI | names, descriptions and paths | the model reads the file with its read tool |
| pi | names, descriptions and paths | the same, through `read` |
| OpenCode | explicitly enabled skills in full | none |

Decision: names and descriptions under `{{skills}}`, one line each, and a
`skill` tool that takes the name. Per request the two options cost the same
— a list line per skill, cached with the prompt prefix — and the tool's
schema adds a few dozen tokens, also cached. The difference is on the load:
a name is two or three tokens and an `enum` in the schema, where a path is
thirty and a thing a local model mistypes; the body comes back verbatim,
without `read`'s line-number prefixes (a few tokens per line), together with
the skill's companion files, which `read` would need a second call to
discover; and a skill in the configuration directory lies outside the
project, where `read` would have to ask permission — `skill` never does.
Skills are found in each level's `ai/skills` and in `.agents/skills`, the
shared directory, so nothing has to be copied to work with termide. The tool
exists only when a skill does, and an agent's `tools` list does not remove
it: skills are instructions, not a capability.

Prompt templates: Claude Code (`commands/*.md`), Codex (`prompts/*.md`), pi
(`prompts/*.md`) and OpenCode (`command/*.md`) agree on a Markdown file per
`/name` with `description` and `argument-hint` front matter and `$ARGUMENTS`
/ `$1`…`$9` in the body; Claude Code and OpenCode also splice shell output
(`!`cmd``) and files (`@path`) into the template. Decision: the shared
shape under `prompts/<name>.md`, merged across the three levels, without
shell or file splicing — that is a second way to run commands outside the
permission model, and a template can ask the agent to run them instead. The
expanded text is what the transcript and the log show, since it is what the
model received. A leading `/` is a command only when the first word is a
plain name; an unknown name is refused rather than sent, so a typo does not
reach the model.

MCP:

| | Claude Code | Codex | OpenCode | termide |
|---|---|---|---|---|
| Transport | stdio, SSE, HTTP | stdio, HTTP | stdio, HTTP | stdio, Streamable HTTP |
| Taken from a server | tools, prompts, resources | tools | tools | tools |
| Configuration | `.mcp.json`, `~/.claude.json` | `[mcp_servers.<name>]` in `config.toml` | `opencode.json` | `ai/mcp.toml` at the three levels, the `.mcp.json` of the directory and its ancestors read beside them |
| Tool names | `mcp__server__tool` | `server/tool` | `server_tool` | `server__tool` |
| OAuth | browser, from `/mcp` | `codex mcp login` | `opencode mcp auth` | `/mcp login`: browser, loopback callback |
| Permissions | allow-list of `mcp__*` | per-server approval | per-tool | the per-tool rules, `ask` by default |

Decisions (`crates/agent-mcp`): stdio and Streamable HTTP — one POST per
request, the session in `Mcp-Session-Id`, the keys in `headers` — because the
remote servers people actually configure (Plane, Redash, Kibana, hosted docs)
are HTTP and refusing them left those unreachable; the older HTTP+SSE
transport is still out, since every server we meet speaks the newer one. After
the handshake a GET holds the stream a server pushes on, on a thread of its
own, reopened with `Last-Event-ID` and backoff, because without it a server
that changes its tools mid-session goes unnoticed; `tools/list_changed` on
either transport lists the tools again and the new set replaces the old one
whole (`LateTools` speaks for all of a source's tools), and `ping` is
answered. OAuth follows the specification's discovery chain — RFC 9728
resource metadata, RFC 8414 or OpenID server metadata, RFC 7591 registration,
PKCE `S256`, `resource` per RFC 8707 — started explicitly by `/mcp login`
rather than on the first `401`: several panels open at once would otherwise
open several browser tabs, and a sign-in is a thing the user decides to do.
The grants live in one `0600` file under the configuration, filed by URL, not
in a keychain: the same on every system, no service to depend on, beside the
configuration that already holds static keys. A reload is explicit too,
`/mcp reload`, rather than a watcher on every MCP file: a half-saved file
must not tear servers down, and it is a moment the user chooses; connections
carry a generation, so whatever an older attempt brings back is dropped. Tools
only, since prompts are ours and resources are files the
model reads anyway. Names use `__` because OpenAI-compatible endpoints accept
only `[A-Za-z0-9_-]` in a function name, which rules out `/` and `.`.
Connecting happens on a thread per server and the tools arrive as
`LateTools` through a subscription: an `npx` server takes seconds to come
up and the panel must not wait for it; the panel hands them to the worker
between runs with `AgentRuntime::update`. MCP tools carry no prompt snippet,
their schemas already reach the model, and a `tools` filter plus a warning
past twenty tools keep the per-request cost visible — the same reasoning as
for skills. The client is blocking JSON-RPC over pipes with a reader thread,
no tokio, like the rest of the agent; a server's own requests (roots,
sampling, elicitation) are declined with -32601. A `.mcp.json` is read at the panel's
directory, every directory above it and the project root, nearest first and
below the `mcp.toml` of the same directory — the walk Claude Code makes and
`AGENTS.md` already gets, so one file above a group of repositories serves
them all — because that portable shape is what a cloned repository carries and
reading it is the same decision as reading `CLAUDE.md` and `.agents/skills`:
the fields that agree are taken and the rest are refused with a reason rather
than run half-configured, so the permission model stays as it was.

Command scripts (`ai/commands/<name>`, executables): the user's answer to
Claude Code's and OpenCode's `!`cmd`` splicing and Gemini CLI's `!{cmd}`,
which we had declined because a template that runs commands runs them
outside the permission model. A whole executable instead of inline shell
keeps `prompts/` static text, makes the command a file one can run by hand,
and lets the panel gate it: a script from the configuration level is the
user's own and runs unasked, one from the project or the directory asks in
the same card as a permission, with "run always" written as a rule under the
tool name `command`. The script's stdout is sent as the user's request, so
the transcript shows what the model got; a non-zero exit, silence or a
timeout sends nothing. `# description:`, `# argument-hint:` and `# timeout:`
in the header feed the picker, and the built-in `/compact`, the templates
and the scripts share one `/` namespace with the template winning a tie.

The prompt is a template with `{{tools}}`, `{{guidelines}}`,
`{{environment}}` and `{{project_instructions}}` placeholders: the body of
`agents/<name>/AGENT.md`, the default agent's included (a global instruction
file would only duplicate what one can write into it). An agent whose
`AGENT.md` has no body falls back to the default agent's. The default agent
was once the `ai` directory's root `AGENTS.md`; it became
`agents/default/AGENT.md` so it takes front matter like any agent and no code
path special-cases it, and the old name stopped reading as the cross-vendor
project instruction file. It is read from the configuration level only: as
the agent every panel starts as and every agent's fallback it must not be
replaceable by a checked-out project, only by an agent the user picks; any
other agent's `AGENT.md` may live at any level. An existing root `AGENTS.md`
is moved into place on start, its seed record with it. No
prompt text is code: the seed is the data file
`crates/agent-core/assets/agents/default/AGENT.md` (the former fixed prompt, base
guidelines included), copied to the configuration on first use; code only
fills the placeholders from tool metadata, the environment and the instruction
files.

A placeholder that has nothing to show once cost the prompt a heading and the
word `(none)`, and for skills worse than that: the seeded section told the
model to load a skill with the `skill` tool the session had taken away
(`skill` leaves the registry with no skills, `agent_panel.rs`). Decision:
`{{if name}} … {{else}} … {{/if}}` line tags, keeping a section out of the
prompt when that name is empty, the whole block dropping when there is no
`{{else}}`. pi's `SYSTEM.md`/`APPEND_SYSTEM.md` and the XML wrappers of its
context files are the alternatives in the field; both are
whole-prompt affordances, not per-section ones, and mustache is the shape a
user of any other template language already knows. Three rules keep the mini
language from growing teeth: the condition asks about the key's raw value, so
a `(none)` fallback cannot make a section look filled; a tag must be a whole
line, so a tag inside a substituted value — a skill's `argument-hint`, a
project's `AGENTS.md` — stays literal; and blocks do not nest, a violation
being reported and the template left as it stands. A bare `{{name}}` outside a
block still fills to the value, so every template written before blocks keeps
working. Values are substituted after blocks are resolved, which is what makes
the second rule hold.

The prompt carries no date. It sat in `{{environment}}` as `Date:`, taken once
when the prompt was built, and a session runs for hours or — through `/loop`
and `/goal` — days, so the line quietly contradicted itself; the transcript
shows local times while the field was UTC, and a model asked about yesterday
could not check the claim against anything, since no message timestamp reaches
it at all (`convert_messages` sends text alone). Injecting a fresh date per
request costs a token line on every call and still answers only "now", never
"then". Decision: no date in the prompt, and a seeded guideline that says to
check a situational fact with a tool — `date` for today's date — rather than
guess it. Guessing is the failure the line is there to prevent: an invented
date lands in a `CHANGELOG.md` and is committed. All three tools the guideline
names (`date`, `read`, `git log`) are read-only by the rules, so following it
never asks the user for permission.

A file replaces the template whole rather than layering
`identity`/`append` overrides, so what the user reads is what the model gets;
the panel's **Show system prompt** writes the assembled text next to the
session logs and opens it. The name is termide's own: only pi calls the file
`SYSTEM.md`, Claude Code and OpenCode keep the prompt in the agent's Markdown
body, and Codex has no such file, so there is no convention to follow.

## 6. Sessions

pi: JSONL tree with `parentId`. Claude Code: JSONL with `parentUuid`,
sidechains, per-block assistant records, file-history snapshots. Codex: rollout
JSONL with typed items *(unverified)*. OpenCode, Goose, Hermes: SQLite.

Decision: **append-only JSONL, one file per session** under the termide data
dir, every entry with `id` and `parent_id` so branching needs no migration.
Search across sessions is the `recall` tool (§6d).

## 6a. Compaction

pi compacts when the context exceeds `window - reserve`, inside the run,
keeping a `retainedTail` of recent messages verbatim and retrying after an
overflow error. Claude Code compacts near the window with a summary that
preserves requests, decisions, files, errors and pending work, then re-reads
recently touched files. Codex has `model_auto_compact_token_limit` and a
summary prompt.

Decision (`crates/agent-core/src/compaction.rs`): threshold check before every
model call using the last reported usage plus a characters-over-four estimate
for later messages; the reserve (default 16 K tokens) is capped at a quarter of
the window so short-context local models still work. The summary is produced
by the same model with a fixed six-point prompt (Claude Code's list); the most
recent messages within a token budget (`keep_recent_tokens`, default 4 K,
capped at a quarter of the window) stay verbatim, as pi's retained tail does,
and a tool call is never split from its results. A summary shorter than 40
characters is rejected as degenerate and the transcript stays untouched: a
live run showed a small model answering `{}` when asked to summarise a lone
prompt. The summary message ends with an instruction to continue the task. An
overflow error from the provider triggers one compaction and one retry. The transcript becomes `[summary user message] +
tail`; the session log records a `compaction` entry with `keep_last`, so
reopening rebuilds the same context. Re-reading touched files is left to the
model. The entry also keeps the estimated size after and how the summary call
went (`CompactionCall`: reason, stop reason, duration, usage, reasoning
characters, tools called); a call that was made and refused leaves a
`compaction_failed` entry with the same details and the refused text (4 K
characters at most), which changes nothing on the branch. Both are there for
judging a compaction afterwards, since the app log is gone within a day. An
external agent's usage is what its whole turn spent, cache reads included,
not a context size, so the threshold check and the context bar leave it out:
the check estimates its messages, the bar takes the agent's `usage_update`.

Fitting without a summary (`crates/agent-core/src/fit.rs`): a summary can
fail in ways a length check does not catch — a live session got a line of
narration for one, the model going on with the work. `fit` cuts a history to
a character budget by kinds, in order of how cheaply each is lost:
reasoning; the output of read-only calls (`is_read_only_call`), stubbed with
its length; other output, cut to its first and last 600 characters; long
string arguments; the exploration of the oldest part down to its decisions
(`prune_by` over the shortest prefix that suffices, found by bisection, so
a long history is not reduced wholesale); the oldest messages, with a note.
Steps 1–4 run on the part before the kept tail first and on the tail only if
that is not enough; question and skill calls and the user's messages are
never shortened; calls keep their results. Budgets are in characters at 2.5
a token (`chars_for_tokens`), measured at 2.65 on a code-heavy Russian
session, so they err small. It serves three places: the summarising call's
input, cut to the window less the reserve (what was cut goes into
`CompactionCall::input_cut`); the fallback when a summary is refused —
which now includes a reply that calls a tool — cutting the context to half
the window and logging a `fitted` entry whose `budget` and `keep_tail` let
`context_messages` replay it (`Fitted::origin` maps each message back for
the timestamps; the note takes the first left-out message's time, so the
result is deterministic); and the handover to an external agent above. It
still rewrites old messages, so a provider's prompt cache is lost as with
a summary; it runs where a compaction would, never step by step.

Compaction prompts as files: no other agent lets the user edit the summary
prompt — Claude Code and Codex build it in and take a focus from `/compact`,
OpenCode compiles a `summarize.txt` in, pi lets an extension replace the whole
step. Decision: the same rule as for the system prompt — `ai/system/compact.md`
(instructions plus the closing `request:` in front matter, `{{focus}}` for
`/compact`'s words) and `ai/system/compacted.md` (the wrapper with
`{{summary}}`), seeded from `assets/system/` on first use and read from the
configuration level only — a project cannot rewrite termide's own machinery,
the same rule as for `shims/`; `CompactionPrompts` carries them, and a
reopened session words its old summaries with the current file. `system/` rather than `prompts/`
because a slash template is something the user sends and a service prompt is
not, and rather than `tools/` because compaction is the panel's operation, not
a tool the model calls; `tools/` holds the built-in tools' own texts (below).

Tool texts as files: the description, the system-prompt snippet and the
guidelines of every built-in tool were string constants in its crate. No
other agent exposes them — Claude Code, Codex and pi compile theirs in *(pi
lets an extension replace a tool whole)*. Decision
(`crates/agent-core/src/tool_text.rs`): the same rule as for `system/` —
`tools/<name>.md` per tool, the body the description, `snippet:` and numbered
`guideline.N:` keys in flat front matter, seeded from
`crates/agent-core/assets/tools/` and kept current by `.seeds.toml`, read from
the configuration level only. The seeds live in agent-core, which every tool
crate already depends on, so a tool reads its shipped text with
`ToolText::seed(name)` and no tool crate holds prompt text. A user's file
that differs from the seed wraps the tool (`apply_tool_texts`) when the
registry is finished — panel, subagent and headless alike — so tools need no
access to the directories; `Tool::render_description` lets a tool fill its own
placeholders (`start_session`'s `{{agents}}`) in either text. Parameter descriptions
in the JSON schemas and the wording of tool results stay in code: they
describe the call's mechanics, not how the agent should use the tool. `/compact` is a built-in slash command
next to the templates, a `Compact` worker command between runs.

## 6b. Checkpoints and undo

Claude Code snapshots every file before a tool changes it and offers
`/rewind` with three choices: conversation only, code only, or both; its
snapshots are copies under the session, independent of git, and shell
commands are explicitly not covered. OpenCode's `/undo` and `/redo` are git
snapshots of the whole worktree (a hidden git dir, so also for ignored files)
per message, with the messages reverted alongside; Codex, Gemini CLI and pi
have nothing and point at git.

Decision (`crates/agent-core/src/checkpoints.rs`): Claude Code's shape,
because copying the two or three files a request touches is cheaper and more
predictable than a git snapshot of a large tree on every request, needs no git
and works in `target/` or any ignored path. `CheckpointHooks` sits first in
the hook chain and copies the target of `edit`/`write` into
`<session_dir>/checkpoints/<session>/<n>/` with a manifest; a target that does
not exist is recorded as created and removed on undo. The panel calls
`begin_run` with the session's leaf when a request starts and `end_run` at
`AgentEnd`; a run that touched nothing leaves no folder. `/undo` (also in the
menu) shows a `ChoiceForm` naming the files, restores them, appends a
`rewind` entry to the session log whose parent is the leaf before the request
and rebuilds the runtime from the new leaf, emitting `FileChangedOnDisk` per
file so editors reload. One kind of undo, not three: the conversation-only
variant is `↑` recall plus a new request, and code-only undo leaves the agent
believing the edit is in place, which misleads the next turn. No redo: the
messages stay in the log on the dead branch, but the files' newer content is
not kept. Shell commands are not covered, as in Claude Code; the doc says so.

## 6c. The panel

Layout follows pi, Claude Code and Codex: transcript above, multi-line input
below. `Enter` sends, `Shift+Enter` adds a line, `Esc` aborts a run and then
clears the input. A message typed while the agent works is queued as a
steering message rather than starting a second run.

The transcript is a stack of foldable blocks. The user asked for this shape
against auto-spawning a terminal panel per command (dozens of subagent panels
would flicker) and against a chat that scrolls away under noise: only the
agent's answer is unfolded by default, and every other block shows a preview —
a user message its first lines, a tool call its command plus the tail of its
output, thinking a one-line summary. The answer of an assistant block always
shows; folding it only hides its thinking, so the read never loses the point.
A block unfolds on click, on `Space`/`Enter` when the chat cursor is on it,
or all at once with `Ctrl+O`; `o` opens the selected block in its own
read-only panel (`PanelEvent::ViewFile`, reusing a tool's saved raw log or a
temporary file) for a full view without a panel per command. `Tab` moves focus between the input and the
chat; in the chat `↑`/`↓` move the cursor (a tinted row) and other keys are
swallowed so they do not type into the unfocused input. Fold state lives in
the `Transcript` (`collapsed` parallel to `items`), not in the item, so the
same key toggles any kind; folding by default is a setting
(`[ai].fold_blocks`: `immediately`, `on-finish` or `never`) surfaced in the settings
modal's Agent section alongside every other agent setting, and the block
labels are localised through `crates/i18n`; the transcript renders through `crates/richtext`
so answers get real Markdown with syntax-highlighted code, and lines are
cached per item, so a streaming token re-renders one message rather than the
whole history.

Command output is cleaned for the model, not just truncated (`clean.rs` in
`crates/agent-tools`): a real terminal makes tools emit colour, cursor moves
and progress redraws that are pure noise in the context, so escapes are
stripped, carriage-return redraws resolved to their final line, three-plus
identical lines collapsed to `(×N)`, blank runs squeezed, and command-aware
rules (a data table — cargo, pip, npm, go) fold a run of progress lines to a
count. It is conservative — a warning or error line is never dropped — and
runs before the head/tail truncation; the user's live view and the on-disk
log stay raw. Modelled on rtk (`rtk-ai/rtk`), which proxies noisy CLIs to
save tokens; the rule table is the extension point.

Permission prompts are a card inside the panel (`ChoiceForm` in
`crates/ui`), between the separator and the input, answered with the arrows,
a digit, a click or `Esc`. They started as termide's selection modal, on the
argument that a modal cannot be missed; the user's counter-argument won: with
several panels open a modal does not say who is asking, so a question a panel
raises on its own belongs in that panel, and modals stay for choices the user
starts (the model, agent and session pickers). The status line announces the
question for a panel out of focus. Crossing the thread boundary needs care —
the agent thread blocks inside `before_tool_call` while the UI thread owns
the form — so the prompter sends the request over a channel and waits with a
timeout, checking the shared `CancelToken` so an aborted run never hangs on
an unanswered prompt. The `/command` completion is the sibling widget,
`CompletionList`: a list owning its selection and keys, anchored above any
input, so the editor or the terminal can complete paths or symbols with the
same piece later. It also drives `@file` mentions in the same input: a second
trigger that lists files under the panel's directory (a budgeted walk that
skips `.git`, `target` and the like) and replaces the `@token` with the path,
a directory keeping the `@` so the list reopens for its contents. `@` is only
quick path entry — the agent still reads the named file with its tool, so
nothing enters the context unseen; Claude Code and Gemini attach the file's
contents on `@`, which is heavier and less transparent.

The title is the session's name when it has one, else the first prompt,
else the working directory, so stacked agent panels stay apart; renaming goes
through the panel's `[≡]` menu and appends a `session_name` entry to the log,
the way pi's `/rename` and Claude Code's `-n` name a session. That prompt
needed the input twin of the selection round-trip:
`InputAction::Custom` → `PanelCommand::InputSubmitted`.

Resuming: the panel keeps everything its agent was built from (provider,
tools, model, prompt, rules, compaction policy), so switching sessions is a
rebuild rather than a new panel; `persist_rule` is a plain `fn` pointer rather
than a closure so it survives that rebuild. The `[≡]` menu offers **New
session** and **Open session** (a picker over `Session::list`, newest first,
the current one marked), mirroring pi's `/resume` and Claude Code's
`--resume`. A switch is refused while a run is in flight: simpler than
draining the old worker, and it never leaves a half-finished turn in a log.

Session logs live in `<config>/ai/sessions/<panel directory>/`; the
picker lists the sessions of the directory the panel works in.

Switching model and mode at runtime:

| Agent | Model | Permission mode |
|---|---|---|
| Claude Code | `/model` picker over a fixed list plus a typed id | `Shift+Tab` cycles default → accept-edits → plan; not persisted |
| Codex CLI | `/model` picker | `/approvals` picker |
| pi | `/model` picker over its registry, `Ctrl+P` cycles | none (no modes) |
| OpenCode | `Ctrl+X M` list from models.dev | `Tab` toggles the build/plan agents |
| Aider | `/model <id>` typed | none |

Decisions: the two status chips are buttons, mirrored in the `[≡]` menu, and
`Shift+Tab` cycles the mode as in Claude Code. The model list comes from the
endpoint's own `GET /models` (every OpenAI-compatible server answers it),
fetched on a helper thread and shown when it arrives, with a typed-id entry
last and as the whole picker when the endpoint cannot list; a config-side
model list would be a second place to keep in sync with the server. vLLM and
omlx put `max_model_len` on each entry (OpenRouter `context_length`, with a
`name` the picker shows beside the id), and the panel takes it as the context
window of the model it switches to, since the configured figure belongs to
the configured model. The mode
is a `ModeHandle` — an atomic shared with the hooks on the agent thread, the
way `CancelToken` is — so a switch applies to the next tool call of a run in
flight; the model goes to the worker as a `SetModel` command and is refused
while a run is active, since the worker reads commands only between runs. A
switch is recorded as a `model_change` entry in the session log and a new
session records its starting model, so resume continues on the session's model
(pi's behaviour) rather than the config's. Neither switch is written to the
config: the chips are per-panel state, as Claude Code's `Shift+Tab` is.

Edits and open editors: VS Code, Zed and JetBrains reload a clean buffer
when its file changes on disk and keep the cursor; a dirty buffer keeps its
work and shows a conflict. termide's editor now does the same for every
on-disk change, so the agent needs no special path into the editor. It only
speeds the reload up: a successful `edit` or `write` result carries the path
in its details, and the panel raises `PanelEvent::FileChangedOnDisk`, which
the app fans out like a watcher batch — at once, and also for paths the
watcher drops under `.gitignore`.

Persisted in a termide project layout as `PanelState::Agent { cwd, session }`:
the working directory and the path of the session log. That is enough because
the log carries the model and the rest (endpoint, rules, prompt) is
configuration, which the layout-restore constructor now receives as
`AgentSettings` alongside the editor config. Zed's ACP threads and JetBrains'
tool windows restore the same way — a reference to the conversation, not its
content — and Claude Code's `--continue` is the CLI shape of it. A missing log
starts a fresh session in the same project; no configured model skips the
panel, as an unavailable image backend skips an image panel.

## 6d. Recall

The agents keep memory three ways. Claude Code's auto-memory and Gemini
CLI's `save_memory` have the model write facts to Markdown files loaded into
later prompts; Anthropic's memory tool (`memory_20250818`) gives it a file
directory to manage; Hermes keeps bounded `MEMORY.md`/`USER.md` files and
searches past sessions with SQLite FTS5 *(unverified)*. Memory services
(Mem0, Letta, Zep) extract facts into vector or graph stores. A coding agent's
memory is mostly derivable — code, git and its own logs are the record — and
a copy of it goes stale and needs a write path, curation and trust (a fetched
page can ask to be remembered); what must always apply is already in
`AGENTS.md`, which the user curates.

Decision (`crates/agent-recall`): no memory store; a read-only built-in tool
that searches the project's session logs, git history and files. Built in
rather than an agent, a skill or an MCP server: those reach the logs through
`shell` or an unknown tool name, which plan mode refuses and a subagent's
`AutoDenyPrompter` denies, and the log format belongs to `session.rs`
(`Session::read_branch` walks the live branch, so a rewind's dead entries stay
out and a compaction's originals stay in). `recall` sits on the read-only lists
of `permissions.rs`, so it runs in every mode.

- Ranking is deterministic: BM25 per source over Snowball-stemmed terms
  (English, Russian) with identifiers split at `_` and camelCase, a recency
  weight for sessions and commits, reciprocal rank fusion across sources.
  Each phrasing of a query is scored on its own and a document keeps its
  best: a first version scored the union, and five phrasings of "сомбалу"
  diluted the one rare word under a coverage floor until only "нет смысла"
  matched. Coverage is by IDF weight, a word no document has counting as the
  rarest. Snowball strips verb endings too and cut an unknown name by case
  ("сомбала" → "сомба", "сомбалу" → "сомбал"), so a Russian word is also
  indexed by its stem without the case ending, the forms of one word
  counting as one. Session blocks
  are weighted by kind: compaction summaries and handoff briefs most, tool
  output least. No persistent index: the logs are parsed into an in-process
  cache keyed by size and mtime (23 MB of real logs scan in memory), and the
  `db` crate's FTS5 sits behind async sqlx, which the agent crates do not run.
- Languages without a query-expansion call: `queries` is a list, and the
  tool's guideline asks the calling model for the request in English and the
  user's language plus the identifiers involved.
- Git: `log --grep -F -i` over the stems and `log -S` for identifiers, per
  repository the git panels would find (`termide_git::project_repos`); a
  project inside a larger repository gets its directory as a pathspec. Files:
  ripgrep's defaults (hidden, ignored and binary files skipped) plus one file
  system, any file size read line by line, every nested repository walked
  with its own ignore rules, the `sessions/` tree left to its own source. A
  first version skipped roots outside git and files over 1 MB; both were
  dropped as arbitrary — notes outside git are what a home-rooted project
  holds — and time limits bound a large tree instead. The sources search on
  threads side by side, each against its own limit (`[ai.recall]
  sessions_timeout_secs`, `git_timeout_secs`, `files_timeout_secs`, 60 s): a
  single shared budget, tried first, let a slow code walk in a home-rooted
  project starve the sources after it. The result names a source its limit
  stopped. `paths`
  (globs) narrow all three, restated inside each nested repository; `since`
  narrows sessions and commits only.
- Files are notes and documents as much as code, so the source is `files`,
  not `code`, and prose is treated as prose: a Markdown file is a document per
  heading section (a long decision log is many results, each labelled with
  its headings), a match is shown as its paragraph rather than a wrapped line,
  and a prose file's mtime weighs in as recency does for sessions and
  commits. Code stays one document per file, shown by line, with no age
  weight — an old file that defines something is no less relevant.
- Results carry references (`session:<id>#<entry>`, `commit:<repo>@<sha>`,
  `file:<path>:<line>`); `open` shows a session entry's surroundings or the
  commit, since `read` on a multi-megabyte log is useless. The calling
  session's own log is excluded through `SessionView::id`.
- The solver is an option of the tool, not an agent loop: one `one_shot` call
  on `[ai.recall] connection` (or the session's model) answers from the
  results with citations, prompt in `system/recall.md`; the results always
  follow the answer, and a failed call returns them alone. Off by default.
- `termide --recall` runs the same search headless, for an evaluation set
  and for other agents.

## 7. Panel ↔ agent boundary

ACP is becoming the editor-side standard: Gemini CLI speaks it natively, Claude
Code and Codex have adapters, Zed, Neovim and JetBrains are clients. Decision:
shape the panel's contract after ACP (`prompt`, `session/update` with
`tool_call` status `pending`/`in_progress`/`completed`/`failed`,
`request_permission` with the four answers). The built-in agent is the first
backend; an ACP client over stdio is the second and reuses the same panel.

Done (`crates/agent-acp`): the panel drives a `Backend` trait (agent-core)
with two implementations, `AgentRuntime` and `AcpRuntime`. termide is the
ACP client: it starts the agent from the `command` line in its `AGENT.md`
(split like shell words, never run through a shell), runs
`initialize` and `session/new` on a thread (adapters started through `npx`
take seconds), and turns `session/update` into the loop's own `AgentEvent`s
— `agent_message_chunk` into `MessageStart`/`TextDelta`, a `tool_call`
closing the streamed text as a `ToolUse` message before `ToolExecutionStart`,
its kind standing as the tool name so an `edit` reloads the editor. The
agent's requests are served in the client: `session/request_permission`
through the same `ChannelPrompter` as the built-in prompt (answers mapped
onto the offered `allow_once`/`allow_always`/`reject_once` options),
`fs/read_text_file` and `fs/write_text_file` from the working directory (a
write surfaces as a `write` tool call for the editor reload; a range read
streams the file and a whole-file read is refused past 16 MiB; a write
replaces the file atomically), terminals not advertised. Switching between engines rebuilds the runtime on the same
session log.

Settings: ACP's session config options are the client-facing knobs, changeable
"at any point, whether the agent is idle or generating". The backend keeps the
agent's whole `select` set (from the session result, each
`set_config_option` reply and `config_option_update`); the `model` option, or
the older `models`, feeds the Model chip, `thought_level` the Reasoning chip,
and the rest an Options chip (the agent's own modes left out when termide maps
its mode onto them). A pick is logged as an `agent_option` entry (the model
under the key `model`) and asked for again once a reopened agent states its
options; an `agent_option` does not void the agent's own session. The changes
go to the agent from one worker thread, in the order asked for, so the UI
thread never waits on a reply: a restore sends the model first and judges
each option against what the agent states after it, and a pick made while
it waits supersedes the part not yet sent, and the restore's reply for that
setting is not taken as the value in effect. A pick is shown and logged once
the agent confirms it. The built-in loop matches it: a model or reasoning level picked during a run goes through
`QueueHandle::set_next_model` and is taken at the next step boundary, as
steering is, and before any later worker command, so a switch made between
runs wins. A step that takes one emits `ModelAdopted`, which ends the chips'
`→` mark; a run that ends first leaves the switch to the next run, and the
mark goes with the run.

What the session switched off but still has in the context goes the same
way: the panel hands the agent a `Refit` (the prompt and tools without it,
numbered) through `QueueHandle::set_refit`, replaced whenever the toolset,
the arrived MCP tools or the plan-mode prompt change, and withdrawn once
nothing waits. The agent takes it only where its prompt cache is lost
anyway — after a compaction or a fitting, or on adopting another model id
(not on a reasoning level alone) — in that run or a later one, and emits
`Refitted { id }`; the panel then takes on the state of that numbered
refit, so one taken just before a newer replaced it is still read right.

A connection goes the same way between two connections of the built-in loop:
the panel hands the agent a numbered `Reconnect` (the provider, the model, the
side models and the reviewer's `ModelChoice`) through `Backend::reconnect`,
which queues it during a run (`QueueHandle::set_reconnect`, dropping a model
picked before it, which belongs to the endpoint left) and applies it at once
between runs. At the step boundary the agent takes it before the next model,
emits `Reconnected { id }` and `ModelAdopted`, and takes up a waiting refit,
the cache being lost anyway. The reviewer reads its model from a `ChoiceCell`
it shares with the loop, so it moves at the same step. Because nothing is
rebuilt, a paused run and background delegates, which hold the runtime's
channels, no longer stop the switch. A switch onto or off an external agent
still rebuilds the runtime, which a run in flight cannot survive: the panel
keeps the pick as `deferred_connection` (the chip's `→`), and the tick takes
it once neither the run nor a goal or loop judge is under way, carrying the
goal or loop over the rebuild. A connection comes at the run's next step
unasked; for an agent a card asks whether it does or waits for the run's end.
At the next step the run is asked to pause at its step boundary
(`resume_run_after`) without holding its delegates, since the one the run waits
on is part of the step; the messages still queued move over, the rebuild keeps
the pause as it keeps any, and the tick that made the switch resumes it —
for an external agent, the carry-on prompt. Tasks in the background run on the
runtime the switch ends, so while any is left the pick stays deferred and the
run stays at the pause (`waits_to_switch`), where messages are steered into the
queue that moves over rather than starting a run. A pause the user had asked for
already is theirs and is not resumed. An external agent has no pause, but
`Capabilities::stops_at_step` says its run can be cut (`agent-acp/src/pause.rs`):
once no call is open, announced or still served and no steered message is on its
way, termide sends `session/cancel`, leaves what the model wrote past the
boundary out of the log, and reports `Paused`, so the log ends on tool results
as the built-in loop's does. A switch refused there resumes the same session
with a note to carry on.

Steering: Claude Code's and Codex's adapters announce `_meta.steering.supported`
and take `_session/steering` (`{sessionId, prompt}`, answered `injected`,
`promptRequired` or — Codex, which ignores the `idleBehavior: promptRequired`
asked for — `startedNewTurn`); ACP's own `session/inject` is still an RFD. A
message typed during a turn waits in the queue (so the strip shows it) and is
offered to the turn; its reply is taken in the reader thread, in order with
the updates, so the message is logged before the text that answers it, and
only once no call is open, so the log never puts a user message between a call
and its result. Refused, it stays queued for the next turn.

Side requests (`/goal`'s judge, `/handoff`): an external agent has no call
without its loop, so the judge's or brief's instructions and request go as one
prompt — into `session/fork` (closed after with `session/close`) when the agent
offers it, else into the session itself with the panel's busy flag held;
either way the updates of that session go to a buffer, never to the panel or
the log, and a permission request from it is refused.

What an adapter gets of termide: Claude Code its prompt and tools (and a
`<system-reminder>` before a turn when plan mode or the served tool set
changed); Codex and Gemini CLI their own, plus `COMPANION_TOOLS` (`recall`,
`skill` with the skills listed in its description, `question`,
`suggest_command`) and the MCP servers' tools. An `AGENT.md` with a `command`
names its flavor in `adapter:` or has it told by the command line
(`AcpFlavor::detect`), so the documented `claude-agent-acp` example is not
generic. Auto mode reviews external agents with termide's reviewer, see
§4b. The agent's session id goes
into that log as an `external_session` entry (with the log's header id and
`cwd`); `Session::external_session` hands it back while the branch is still
what that session holds — no rewind, compaction, pruning, agent or connection
change and no built-in answer since, and the same log in the same place, so a
fork or a move drops it. The backend takes it up with `session/resume`, else
`session/load` (its replay dropped, since the panel shows the log already);
otherwise it opens a new session and, as a text block before the first
prompt and outside the log, tells it the conversation. That text is made when
the prompt goes, not at the handshake, so the model the panel applies is the
one sized for. With the agent's window known, it is the whole conversation
as a tagged record (`recap::handoff`) cut down by `fit::fit` to half the
window: a large first prompt is a fair price for a handover the agent does
not have to rebuild with `recall` and re-reads, while the other half is
left for the work so the agent does not compact at once. Without one, it is
the decisions-only recap (`recap::recap`, the `prune_to_decisions` cut,
newest kept within `RECAP_LIMIT`). An agent reports its window only in
`usage_update`, after a turn — Claude Code's adapter knows it from the start
but does not say — so each reported `size` is kept per adapter and model in
`<config>/ai/acp-windows.json` (`windows.rs`; the application names the
file at start) and read next time; failing that, Claude Code's window is
told from the model's id and label the way its adapter does (`1m` in them is
1 M tokens, else 200 K). The user's `context_window_limit` caps it. Still hand-written JSON-RPC rather than the `agent-client-protocol`
crate: the surface used is small, and the crate would bring tokio.

## 8. Provider

One wire format first: OpenAI-compatible streaming chat completions
(`crates/agent-providers`), which covers llama.cpp, Ollama, vLLM, omlx,
OpenRouter and most gateways. Vendor differences are data in `Compat`
(`max_tokens_field`, `reasoning`, `echo`, `prefill_progress`,
`extra_body`), the
way pi's per-model `compat` table works, instead of one code path per vendor.

Reasoning between turns: Anthropic requires thinking blocks to be echoed with
their signature; Qwen 3.6 answers worse without its earlier reasoning, and its
template drops it unless asked (`chat_template_kwargs.preserve_thinking`,
[#62](https://github.com/termide/termide/issues/62)); Ollama reads `reasoning`
rather than `reasoning_content`; some APIs refuse what they do not know.
Decision: keep thinking in the transcript for the UI and the session, and send
back the current turn's only — the answers after the last user message, which
a tool round needs — as the Qwen and DeepSeek templates themselves keep it, so
earlier turns cost no input tokens. The form is data of its own
(`ReasoningEcho`), apart from the field the level goes in, and `hosted_api`
lists the services it is known for. A vendor's own API gets none. A gateway gets
what it sent — `reasoning_details` unchanged, since they are signed or encrypted,
or `reasoning` — and only for the model that reasoned. Any other server gets
`reasoning_content` and `reasoning` with `preserve_thinking`, and
`enable_thinking` for the level.

DeepSeek's API is the exception to "the current turn only": with tools in the
request it answers 400 unless every earlier answer carries its
`reasoning_content`. No host is listed for that, as a gateway may pass the
demand on: the error's wording ("must be passed back", "missing") is told apart
from a refusal of the same field, and from then on that model at that base URL
gets the field on every answer, empty where there is no reasoning to give.

No setting chooses any of it, and the address decides nothing beyond that
list of hosted APIs: a server's address tells where it runs, not what it is —
llama.cpp on a rented machine with a public or VPN name is as common as one at
home, and a host-name heuristic (`localhost`, `.local`, private addresses) left
such a server with no reasoning switch and no echo, in silence. Instead the
server's answer decides: a 400 or 422 that names one of the optional fields
(`chat_template_kwargs`, `reasoning_effort`, `return_progress`,
`reasoning_content`, `reasoning`, `reasoning_details`) sends the request again at once without it,
and the field stays out for every provider on that base URL for the rest of the
process. Not on disk: an upgraded server would stay cut off from a field it now
takes. `extra_body` (not a config key) merges an object into the one the body
already has, so extra `chat_template_kwargs` keep `enable_thinking`. The Anthropic provider keeps each block's signature and hands
back only the model's own blocks of the turn in progress (after the last user
message), which a tool round needs: dropping the earlier ones is removing a
leading run, which the API allows, so a compacted history or a rebuilt system
prompt does not void them. Should the API still refuse a signature, the
request is sent once more without reasoning, the documented recovery.

Reasoning levels: providers expose different controls — Anthropic an effort
(`low` to `max`) with adaptive thinking on Claude 4.6 and later, a token
budget before; OpenAI a `reasoning_effort` whose values differ by model
(`minimal` on GPT-5, `none` from 5.1, `xhigh` from 5.2); chat templates an
on/off switch. Decision: one provider-neutral `ThinkingLevel` (`off` to
`max`) on the model spec, and `Provider::thinking_levels` for what a model
accepts; the provider maps the level to its field and falls back to the
nearest level offered, so a choice survives a model switch. The level the
user picked, not the fallback, is what the session records.

Retries: pi retries at the session level (3 attempts, 2 s base), Claude Code and
Codex inside the client. Decision: inside the provider, only while no content
has arrived (a half-streamed answer is returned as an error, not replayed),
exponential backoff, surfaced as `StreamEvent::Retry` so the panel can show
the wait. Transient: transport errors, 408, 409, 425, 429, 5xx.

Verified against the local omlx server (Qwen3.8 27B): `reasoning_content`
deltas, keepalive chunks with empty content, `tool_calls` deltas with an index
and complete arguments in one chunk, `finish_reason: "tool_calls"`, `[DONE]`.
That transcript is a replay test in `sse.rs`.

## 9. Loop

Kept from the first increment (`crates/agent-core`): one turn = one assistant
message plus its tool batch; the provider stream never fails; steering at turn
boundaries, follow-up when the agent would stop; `before_tool_call` may block.
Added after the comparison: an `after_tool_call` hook (Claude Code
`PostToolUse`, pi `afterToolCall`) so an external hook can rewrite a result, and
an `updated_input` field on allow so a hook can rewrite arguments.

## 10. Headless mode

Claude Code has `-p/--print` (one prompt, prints the result, `--output-format`
json/stream-json) and Codex `exec`; both run the same agent without the TUI
for scripts and CI. Gemini CLI and pi have similar non-interactive paths.

Decision: `termide --prompt "<prompt>"`, an early-exit CLI branch beside
`--diagnostics`, before the terminal is touched, so stdout stays plain
(`run_agent_headless` in `agent_panel.rs`). It reuses the whole stack — the
provider (OpenAI or Anthropic), the agent definitions, the tools, the prompt
builder and the permission rules — so the headless agent is the panel's agent
without the panel, the way the subagent runner is. Streaming: text deltas to
stdout so the answer pipes cleanly, tool activity and errors to stderr, one
tool line per call. Permissions: no one to prompt, so `AutoDenyPrompter` as in
a subagent — the run does only what the rules and mode already allow, and
`mode = "all"` or `allow` rules opt into more. Plan mode stays plan: the
run only looks, its answer is the plan, and `checklist` is left out, as
nothing outlives the run to read it. An agent whose `AGENT.md` names an ACP
`command` runs headless in its own loop, served termide's prompt and tools,
its permission requests refused unless the rules and mode allow them. `-` reads the prompt from stdin. Exit code: 0, 1 on a failed
message, 130 on abort. `--output json` prints one object instead of streaming
— answer, stop reason, model, provider, usage and the tool calls — for a
consumer that parses rather than reads, and `--output stream-json` prints one
object per line as the run unfolds (`tool_use`/`tool_result`/`message`, then a
`result`), for one that follows it live. `--agent` picks the agent
definition the run uses. Not done yet: delegation through the `start_session` tool, and
terminal sessions (headless carries the built-in tools and skills only, and
`shell` without `session` and `background`).
