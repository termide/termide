# Coding Agent

Termide has a built-in coding agent: a panel where you describe a task in
plain language and a language model carries it out by reading files, editing
them and running shell commands in your project. In the default `auto` mode it
edits the files of the project without asking, and a reviewer model judges the
rest of what could do harm; in `ask` mode you approve each change yourself — see
[Permissions](#permissions).

Open it with `Alt+A`, from **Windows → Agent**, or from the command palette
(**Open coding agent**).

## Configuring a model

The agent reaches a model through a **connection**: an OpenAI-compatible
endpoint, Anthropic's Messages API, or a CLI agent. The OpenAI protocol covers
local servers (llama.cpp, Ollama, vLLM, omlx) and most hosted gateways, OpenAI
and OpenRouter among them. There are no connections by default; until one exists,
the panel refuses to open and says so.

```toml
[ai]
connection = "local"               # the one new sessions start on; else the first by name
max_tokens_per_turn = 0            # default: no limit, the model decides
reasoning = "high"                 # default; off | minimal | low | medium | high | xhigh | max
fold_blocks = "immediately"        # immediately (default) | on-finish | never
bell_on_attention = true           # default; ring the bell when a panel out of sight waits for you
on_limit = "ask"                   # default; ask | ask_else_wait | wait | stop — see "When a run fails"
max_terminal_sessions = 10         # default; terminals one agent session keeps open at most — see "Terminal sessions"
max_agent_messages = 100           # default; messages agents pass one another without you, 0 for no limit — see "Talking to other panels"

[ai.connections.local]
provider = "openai_compatible"     # openai_compatible (default), anthropic_compatible, claude_code, codex, gemini_cli
base_url = "http://127.0.0.1:10000/v1"
model = "Qwen3.8-Flash-Next-oQ4e-mtp"  # left out: the provider's first model
# api_key_env = "OPENAI_API_KEY"   # name of the variable, never the key itself
# context_window_fallback = 32000  # used only when the server does not report a window
# max_concurrent_requests = 1      # requests served at once across termide; default 0: no limit
# reasoning_budget = 12000         # tokens one call may reason before it is cut; default 0: no limit
# reviewer = "small"               # the connection whose model reviews in `auto`, or { connection, model }; default: [ai.auto_reviewer]
# app_attribution = false          # not to identify termide to the endpoint; default on, and only where it is tracked

[ai.connections.cloud]
provider = "anthropic_compatible"
model = "claude-sonnet-5"
api_key_env = "ANTHROPIC_API_KEY"

[ai.connections.codex]
provider = "codex"                 # a CLI agent needs nothing else
# subagents = "local"              # the connection delegated tasks run on, or { connection, model }; default: [ai.subagents]
```

A connection carries `provider`, `base_url`, `model`, `api_key_env`,
`context_window_fallback`, `context_window_limit`, `reasoning`, `subagents` (see [Subagents](#subagents)),
`reviewer` (see [Auto mode](#auto-mode)), `max_concurrent_requests`,
`reasoning_budget` and `app_attribution`; what it leaves out takes that field's default.

Side work runs on the session's model unless a key names another, each in
the same shape — a connection and a model of it, either left empty for the
session's connection or the connection's own model:

| Key | What runs on it | Set per connection by |
|---|---|---|
| `[ai.auto_reviewer]` | the `auto` mode reviewer — see [Auto mode](#auto-mode) | `reviewer` |
| `[ai.subagents]` | delegated tasks — see [Subagents](#subagents) | `subagents` |
| `[ai.goal_judge]` | the `/goal` judge — see [Service prompts](#service-prompts) | — |
| `[ai.handoff]` | the `/handoff` brief — see [Service prompts](#service-prompts) | — |
| `[ai.recall]` `connection`, `model` | `recall`'s solver — see [Recall](#recall) | — |

```toml
[ai.goal_judge]
connection = "cloud"   # a connection's name; empty: the session's own
model = "claude-opus-5"  # a model of it; empty: the connection's model
```

A connection's `reviewer` and `subagents` take the same table
(`subagents = { connection = "local", model = "qwen3-coder" }`) or just a
connection's name, and come before the `[ai]` key of the same work. Compaction
always runs on the session's model, whose window the summary has to fit. The
goal judge and the handoff brief read the whole transcript, so the model chosen
for them needs a window as large as the session's; and they apply to termide's
own loop only — Claude Code, Codex and Gemini CLI hold their conversation
themselves and answer both.
`max_concurrent_requests` caps how many requests the connection serves at
once across the whole termide process — the agents of every panel, their
subagents, the `auto` reviewer and the other side calls on it; the rest wait
their turn, first come first served, and `Esc` stops a waiting one before it is
sent. A local server usually runs one request at a time (llama.cpp as many as
its `--parallel` slots), and a request beyond that either waits on the server
or takes over a slot whose prompt cache another conversation needed; set it to
what the server runs. The default, 0, sets no limit. It counts per connection
name, so two connections to one server keep separate counts, and two termide
processes do not share it. A CLI agent sends its requests itself, so it has
none.
`reasoning_budget` bounds how many tokens one model call may spend reasoning,
counted from the streamed reasoning at four characters a token. A Claude model
that takes a thinking budget is also asked for no more. A model that
reasons past it is cut there and asked again at once without reasoning, to act
on what it knows, as after a [loop](#service-prompts); a model that cannot stop
reasoning is asked at its least, still under the budget. A second cut in the
same step stops the run. Some local models now and then reason until the output
limit stops them, which at a local server's speed is minutes with nothing to
show; a budget of about a third of the output limit caps that waste and leaves
ordinary reasoning alone. The default, 0, sets no limit. It applies to
termide's own loop only — a CLI agent reasons in its own — and an open
session takes a change from its next call.
Every server but the hosted APIs is asked for its prompt-processing progress
(`return_progress`), which llama.cpp and omlx (0.7.1 and later) report and
others ignore; one that
refuses the field is asked again without it.
`app_attribution` identifies termide to an endpoint that keeps a breakdown of
usage by the app that sent it, as most gateways listed under `reasoning` below
do. Termide
names itself there: its name and address as the app and, where the endpoint
takes them, the categories it belongs to. It is **on
by default**, because termide already sends its name in `User-Agent` to every
endpoint it talks to — the headers only let an endpoint that tracks this file
what it already sees under a name. The switch appears on
the connection's page only for an endpoint that tracks this — it shows up as
soon as you leave the base URL field on a host that does, without waiting for
the settings to be saved, and goes away when the URL points elsewhere. A local
llama.cpp, vLLM or Ollama has no per-app notion and ignores the headers, so
there is nothing to switch there. Everyone's requests are filed under the one
app, and such an endpoint may show its usage in public, with request and token
counts. Turn the
switch off to stay unattributed. The headers come from the
endpoint's own entry, so an endpoint changed under a switch left on sends
nothing — the switch alone never names termide anywhere.
TLS is verified against both the certificates bundled with termide and the
system's trust store, so an endpoint behind a corporate proxy or with its own
certificate authority works once that authority is trusted on the machine.
`SSL_CERT_FILE` (a PEM file) or `SSL_CERT_DIR` set in termide's environment
replaces the system store with that file or directory; the bundled set still
applies. Verification cannot be switched off. The same holds for MCP servers
over HTTP and for `fetch`.
Everything else in `[ai]` — the output limit, reasoning,
permissions, compaction and the rest — applies whichever connection a session
runs on.

`reasoning` is the level new sessions ask for: `off`, `minimal`, `low`,
`medium`, `high` (the default), `xhigh` or `max`. Each model offers the levels
its API accepts, and a level it lacks falls to the nearest one it has: Claude
Opus 5.5 and Fable cannot stop thinking, so `off` gets their lowest effort,
and `max` on a model that tops out at `high` gets `high`. On the Messages API
the model decides the form: adaptive thinking with its effort on Claude 4.6
and later (asking for the reasoning's summary, which the newer models
otherwise leave out), a thinking budget on Claude 4.5 and older and on a
gateway's own models. Termide knows these hosted OpenAI-compatible
APIs: `api.openai.com`, `generativelanguage.googleapis.com`, and the gateways
`api.aiapi.network`, `api.martllm.com`, `api.trustedrouter.com` and
`openrouter.ai`. They get the level as `reasoning_effort` (OpenAI's models offer
their own set of values, other models `low`, `medium` and `high`), and at the
gateways other than `api.aiapi.network` termide also names itself
(`app_attribution`). Any other
server — whatever its address: llama.cpp on a rented machine is as likely as one
at home — gets `chat_template_kwargs.enable_thinking`, the on/off switch of the
Qwen3, GLM and DeepSeek chat templates on vLLM or llama.cpp, and so a
**Reasoning** chip with `off` and `high`. The older
`prefer_reasoning = true | false` still reads, as `high` or `off`.

These other servers get the model's reasoning back for the current turn — the
answers since your last message, between the turn's tool calls — as
`reasoning_content` and as `reasoning` (the field Ollama reads), with
`chat_template_kwargs.preserve_thinking`, without which the Qwen 3.6 chat
template drops it. A reasoning model that loses its thoughts between the steps
of one task forgets its own plan and answers worse. The reasoning of earlier
turns stays behind, as the Qwen and DeepSeek templates leave it out
themselves: it would cost input tokens on every request for little the model
uses.

The gateways get the current turn's reasoning back too, in the form they sent
it: `reasoning_details`, with its signatures and encrypted parts, or the text as
`reasoning`. It goes only to the model that reasoned. OpenAI's and Google's own
APIs get none. A server that demands the reasoning of the whole conversation, as
DeepSeek's API does once a request has tools, answers 400 and says that
`reasoning_content` is missing or must be passed back: it gets the request again
at once with the reasoning of every answer, and so does every later request to
that model there until termide restarts.

None of this is a setting. A server that refuses one of these fields — a 400 or
422 that names `chat_template_kwargs`, `reasoning_effort`, `return_progress`,
`reasoning_content`, `reasoning` or `reasoning_details` — gets the request again
at once without it, and every session on that server leaves it out until termide restarts,
when an upgraded server is asked again.

The settings modal (the gear, or the command palette) has all of it under
**AI**. **Connections** comes first: each row names a connection with its
provider and model, the one new sessions start on marked `●`. `Enter` or a
click opens a connection on a page of its own — name, provider, base URL, API
key, API key variable, **Identify as Termide** (only for an endpoint that keeps
a breakdown of usage by app, see `app_attribution` above), model, context window (for a CLI agent, **Context window
limit**, see below), **Requests at once** and **Reasoning budget, tokens** (not for a CLI agent), **Subagents** and **Subagent model**, **Auto mode reviewer** and **Reviewer model** (left empty, they read the AI tab's default they fall to: `(default cloud · haiku)`) and **Use by default** (new sessions start
on it) — and **[ Back to list ]**, `Esc` or `Backspace` returns to the list;
**+ Add connection** adds an OpenAI-compatible one, and
**[ Delete connection ]** on the page, or `Del` on its row, removes one.
Exactly one connection is the default: the first one added is, a later one
takes over only when you tick its switch, and turning the switch off (or
deleting the default) hands it to the first other connection by name. A new
connection is named after its provider until you name it. The model is a
dropdown: **Auto — the provider's choice** first, then the connection's
models, fetched in the background when its page opens (a spinner turns in the
field meanwhile; a CLI agent is started for it and lists the models of its
sign-in, shown by the names it gives them while the id is what is stored),
and last "Enter a model id…" to type one by hand when the endpoint cannot list them. Auto, a
connection's model left empty, runs on the first model the provider lists (a
CLI agent on its own default); a request sent before that list arrives waits
in the input with a notice. Text fields edit like every input in termide: the
cursor moves by character and word, `Shift` or a mouse drag selects, and
`Ctrl+C`/`Ctrl+X`/`Ctrl+V`, `Ctrl+A` and undo work.

A saved change to a connection reaches the agent panels already open on it:
each keeps its conversation and goes on with the new endpoint, model and
window from its next request. A run going on finishes on the endpoint it
started on and moves when the turn ends; a panel whose connection was deleted
stays where it is.

How a panel folds its blocks (`fold_blocks`), its web tools (`[ai.web]`),
compaction (`[ai.compaction]`) and `max_tokens_per_turn` are taken when the
panel opens: a change to them reaches agent panels opened after it, while one
already open keeps what it opened with.

The configuration file never holds an API key. A connection finds its key in
two places, in this order:

1. the environment variable named by `api_key_env`, when it is set;
2. the [password vault](passwords.md), where the **API key** field on a
   connection's page in the settings stores it.

The **API key** field never shows the key, only whether the vault holds one.
**Enter a key…** asks for it with the input masked and stores it at once; the
first key stored creates the vault, asking for a new master password. **Remove
from the vault** deletes it. Renaming the connection moves the key to the new
name, which needs the master password when the vault is locked; cancelled, the
key stays under the old name and a message says so. Deleting the connection
removes its key without asking.

A request on a connection whose key is in a locked vault asks for the master
password first. Cancelled, the request fails with an error saying so, and the
next one asks again. A key once unlocked stays in memory until termide exits,
even after the vault locks itself. The model list in the settings never asks:
it uses the key only when the vault is unlocked or the key was used already. A
run [from the command line](#from-the-command-line) cannot ask for the master
password, so there a connection needs `api_key_env`.

A value of `api_key_env` that looks like a key rather than a variable name
(`sk-…`) is never shown back: the field reads `********`, with a warning, and
the **API key** field offers **Move the key from the variable field to the
vault**, which stores it in the vault and clears `api_key_env`.

Local servers usually need no key at all; leave both unset. `fold_blocks` decides when reasoning and tool
calls fold to their one-line headline: `immediately` folds them while they
still run (a running reasoning block shows its latest line), `on-finish` shows
them in full until they finish, `never` leaves every block expanded; a
selected block unfolds with `Enter` or a second click either way. The settings modal offers it as
**Fold blocks**. An older `autofold = false` reads as `never`, `true` as
`on-finish`. With `max_tokens_per_turn` at zero or below no
output limit is sent and the model decides how long to reply; the Anthropic API
requires one, so there it becomes a generous 32000.

A configuration written before connections, with `provider`, `base_url`,
`model`, `api_key_env` or `context_window_fallback` directly under `[ai]`, is
read as one connection named `default` that new sessions start on; the next
save from the settings modal writes it in the new shape.

The banner's connection line and the status bar's **Connection** chip switch
the session to another connection: its endpoint and its model replace the ones
in use, the agent restarts on the same log and carries the conversation over,
and delegated tasks follow. A switch to a CLI agent (`claude_code`, `codex`,
`gemini_cli`) mid-conversation tells it a recap of the conversation before its
first request, as a switch of [agent](#external-agents) does. The session log records the connection, so a reopened session
reconnects to it while it is still in the config, and to the one new sessions
start on otherwise.

A switch between two connections of termide's own loop does not wait for the
task: the model call in progress finishes on the connection it started on, and
the next step goes to the new one, on its model, with the conversation as it
stands — the way past a subscription limit coming up, or a connection picked by
mistake. Until that step starts the Connection and Model chips show the new
ones after an arrow (`→ cloud`, `→ claude-x`) and the notice says `— from the
next step`. The new endpoint holds no cache of the conversation, so that step
reads the whole of it anew. The `auto` reviewer and the side models move with
it. A paused run, or one whose delegated tasks still run in the background, moves where it stands and
goes on there. A switch onto or off a CLI agent restarts the session, which
cannot happen in the middle of a step. Picked during a task, it lets the step
under way finish, stops the run at its end, restarts the session there and
carries the task on with the new agent, a `/goal` or `/loop` and the messages
still queued with it. Until then the chip shows `→ codex` and the notice says
`— from the next step`. A CLI agent runs its own loop, so termide takes its
step as over once every call it made has its result, and cancels its turn
there; a command it moved to the background is waited for, and an answer it is
already writing with no more calls to make ends the task first. Picking the
connection in use drops a switch that waits, and the pause asked for it. A paused run outlives the restart: the pause
stands and goes on counting, a `/goal` or `/loop` with it, and `/continue`
carries the run on with the new agent — a CLI agent is told to go on, and
termide's own loop resumes it where it stopped. Background tasks hold such a switch back
until they finish: the run waits for them at its pause, a notice says how many
are left, messages sent meanwhile queue for the new agent, and the switch is
then made by itself. `/continue` lets the run go on without waiting, and the
switch comes at its end; stopping the tasks makes it at once. `/pause` typed
while a switch waits holds the run for you: the switch is still made, and the
work then waits for `/continue` instead of going on by itself. Background tasks
are held with it, and a switch that waits for them waits too, unless they end
all the same.

For a hosted OpenAI-compatible endpoint, keep `provider = "openai_compatible"` and point
the connection's `base_url` and `api_key_env` at it, for example OpenAI itself
(`https://api.openai.com/v1`, `OPENAI_API_KEY`) or the Gemini API
(`https://generativelanguage.googleapis.com/v1beta/openai`, `GEMINI_API_KEY`).
A tool call a model signs — Gemini's thought signature, in the call's
`extra_content` — is kept in the session log and sent back with the call, as
the endpoint requires. For an Anthropic
subscription set `provider = "anthropic_compatible"`, drop `base_url` (the API root is
built in; set it only for a gateway) and point `api_key_env` at your
`ANTHROPIC_API_KEY`; the reasoning level then asks the model to think. The
**Model** chip lists the endpoint's models for each.

Claude caches a prompt only when asked, so an Anthropic connection asks for
automatic prompt caching (a top-level `cache_control`), and so does an
OpenRouter connection for Anthropic's models (`anthropic/…`): each step of a
run reads the conversation before it from the cache, at a fraction of the input
price, and the status bar counts those tokens under `↻`. The other hosted
models cache by themselves. A gateway that refuses the field is asked again
without it, and not again until termide restarts; so is one that refuses the
reasoning fields (`thinking`, `output_config`); without `thinking` its models
answer without reasoning.

`provider = "claude_code"`, `provider = "codex"` and `provider = "gemini_cli"`
are different in kind: instead of the built-in loop talking to a model
endpoint, the panel drives that tool's own CLI as an
[external agent](#external-agents) over ACP
(`@agentclientprotocol/claude-agent-acp` / `@agentclientprotocol/codex-acp`
/ `@google/gemini-cli --acp`, the latest release, run through
`npx`; the copy in npm's cache starts without asking the registry, and
Termide looks for a newer release once per run in the background, so a new
one starts from the next panel on). The CLI owns the endpoint and the sign-in — its own subscription or
API key — so the connection's `base_url`, `api_key_env` and fallback context
window do not apply; the settings modal hides them for these providers and
clears them from the file. The agent's window can be made **smaller** than the
model's: `context_window_limit` (**Context window limit** in the modal; empty
keeps the agent's own) reaches Claude Code as `CLAUDE_CODE_AUTO_COMPACT_WINDOW`
(at least 100000 — the modal refuses less) and Codex as `model_context_window`
through `CODEX_CONFIG`, compacting at 90% of it, with your own `CODEX_CONFIG`
kept. Gemini CLI has no such setting, so the field is not shown for it. The
agent compacts its conversation at that window, and the panel shows
`Context:` no larger than it. `model` is
kept: it is the model **pre-selected** on the agent — applied over ACP once the
session starts — and at runtime the **Model** chip lists and switches the
agent's own models. `reasoning` (**Reasoning level** in the modal, under **Model**)
likewise pre-selects the agent's reasoning level in each new session, as the
agent names it (Claude Code's `low` … `max`); the modal lists the levels the
chosen model offers, and empty — **Default — the agent's choice** — leaves the
agent's own. A level the model does not offer is skipped, a model changed to
one without it resets the field, and a resumed session keeps the level picked
in it with the **Reasoning** chip. The
tool must be installed and signed in first (`npx` on `PATH`); termide does
not run a sign-in itself, so start Gemini CLI once on its own
(`npx @google/gemini-cli`) and choose how it signs in.

termide takes these agents as far as they let it, so a session runs the same
whichever connection it is on:

- **Claude Code** gets termide's system prompt in place of its own and calls
  termide's tools, served to it over a local MCP server, in place of its own —
  the tools of termide's MCP servers among them, as they connect or go.
  Its built-in tools and its own settings — their rules, hooks, `CLAUDE.md`
  and MCP servers — are left out. Every call runs in termide, through the same
  checks as the built-in loop's: the permission mode, the rules, the session
  answers, plan mode and the `/undo` checkpoints. Calls Claude Code makes
  together run side by side; only their permission decisions take turns. A
  call may run as long as it needs — a subagent, a long build, a card you have
  not got to — without Claude Code giving up on it; if Claude Code does give
  a call up, the call stops and its permission card comes down, so the calls
  after it go on.
- **Codex** keeps its own system prompt and tools; termide puts it in the
  modes that match the panel's (`ask`, `configured` and `auto`: read-only, which
  asks for approval, `plan`: that plus its plan collaboration mode, `edit`:
  workspace access, `all`: full access) and decides what it asks — its own
  "Auto review" is not used, termide's reviewer judges in `auto`.
- **Gemini CLI** keeps its own system prompt and tools too; termide sets its
  approval mode to match the panel's (`ask`, `configured` and `auto`: `default`, which
  asks before edits and commands, `plan`: `plan`, or `default` where Gemini's
  plan mode is off, `edit`: `autoEdit`, `all`: `yolo`) and decides what it
  asks.

When Codex or Gemini CLI reads or writes a file through termide rather than
on its own, the request passes the checks of termide's `read` and `write`:
a `deny` rule or plan mode refuses it, and a read outside the project or a
write the mode would ask about is asked about — unless you have just let the
agent at that file on its own card.
Of the steps they ask about, a search is judged as a `read` of the folder it
searches, so plan mode lets it through; a deletion or a move is refused by a
`deny` rule or a mode that would refuse editing one of the files it names,
and is otherwise asked about as itself.

Codex and Gemini CLI also get the tools of termide's MCP servers, served over
the same local MCP server beside their own and checked as Claude Code's calls
are; their own MCP configuration still applies. Of termide's own tools they get
those they have no counterpart of: `recall`, `skill` (whose description lists
the skills, since their own prompt does not), `question`,
`suggest_command`, `suggest_goal` and `suggest_loop`, each present when the
agent definition has it. They read the list of an MCP
server's tools only once, when their session starts, so the session waits up
to ten seconds for termide's MCP servers to answer. A server that connects
later, or is reloaded, reaches them in the next session.

All three keep their own conversation loop: they compact their context themselves
(when the agent reports it, as Claude Code does, its compaction shows and is
logged as the built-in one, its summary in place of the history before it, so
`recall` finds what it took out; an older adapter that reports it as a
"Compact conversation" step shows it as a compaction too, with no summary, so
the log keeps the history whole), a run cannot pause between steps, and there is no prefill or generation
timing (token totals show when the agent reports them, as Claude Code does).
The **Permissions** chip works for all three, `auto` with termide's
[reviewer](#auto-mode), by default on the agent's own subscription. The settings modal says the same under a
connection's page. On Claude Code each side call — the reviewer, the recall
solver — writes the five-minute prompt cache rather than the hour a
subscription gives a conversation, since its request is never read again; no
session asks Claude Code for its predicted next prompt, which termide does not
show.

The rest of the panel works with them as with the built-in loop:

- A message typed while the agent works joins the turn it is running, as a
  steering message joins the built-in loop's, when the agent takes one
  (Claude Code's and Codex's adapters do); otherwise it waits in the state
  strip and goes as the next request. While the agent compacts its context
  the message waits for the compaction to end, since joining the turn then
  would abort it.
- The **Model** chip shows the model by the name the agent gives it, with a
  spinner while the agent is still starting. It lists and switches the
  agent's models, the
  **Reasoning** chip its reasoning effort, and an **Options** chip the rest of
  the settings it offers (fast mode, for one) — at any time, during a run too,
  where the agent applies the change as soon as it can. The choices are
  written to the session log, so a reopened session asks the agent for them
  again.
- Its own commands join the `/` list (termide's templates, scripts and skills
  of the same name come first) and go to it as typed; its `/compact` stands in
  for termide's.
- `/goal` and `/handoff` work: the judge's and the brief's request goes to the
  agent in a fork of its session, closed afterwards, when the agent forks one
  (Claude Code and Codex do), so the conversation is left as it was;
  otherwise as a turn of the session that the panel and the log leave out,
  though the agent's own session keeps it.
- Its reasoning is kept in the session log with its answers, so a reopened
  conversation shows it.
- Claude Code, which takes its system prompt once, is told before your next
  message when termide's tools it has change — an MCP server's that came or
  went.

## Using the panel

The session fills the panel, the input box sits at the bottom, under a titled
border that carries the agent's name (`─ default ─`) so parallel agent panels
are easy to tell apart. A long line wraps to the panel width and the box grows
to fit — up to half the panel's height — before it starts scrolling. Like a new
terminal, the agent works in the directory of the panel that had focus when
you opened it (a file manager's directory, an editor's file), or in the project
root. The panel title is your first request, so several agent panels stay
apart at a glance; before you ask anything it shows the working directory
instead. A title too long for the panel loses its end, so a wider panel shows
more of it. Give a session a name of your own through the panel's `[≡]` menu →
**Rename session**, and the title shows that name from then on.

A fresh session greets you with a banner: a small logo on the left and, on the
right, what the agent is set up with. Its title is the agent's name, with the
agent's description under it when the definition has one (the default agent,
unless a definition says otherwise, is described as "Agent", the label of the
panel's title); below them come the
directory it works in, its connection, model and the tools it may use, each
under a label in the language you set. The agent's name, the connection, the
model and the tools are shown bold in the accent colour: a click on any opens
the same picker its status-bar chip does, so you can set the session up before
you start. The directory is shown that way too while the panel is idle: a
click opens the directory picker (`.` there shows hidden directories), and the
panel moves to the picked one in place — the session log moves with it, so the
connection, model and agent picked stay, while the project agents, skills,
hooks and the list of sessions below are now that directory's. What the panel
reports before your first message — an MCP server connected, a `/name`
defined twice — follows the fields, past a dashed rule. Further down, under
the sessions heading with their count in brackets (during a `Ctrl+F` search,
matched/all), the list of this directory's other sessions, newest
first, each with the local date and time of its last change, starting from
the logo's column so the titles get the panel's width. The list is read in
the background, so the banner shows at once; when reading takes a moment, a
`Loading sessions…` line stands in for it. The banner scrolls as
one page with the wheel or its scrollbar, so on a short panel the fields make
way for the list. A session open in another panel is left out, and comes back
once that panel lets it go. A click selects a session, and a click on the
selected one or a double click opens it in place of the empty session;
from the keyboard, `Tab` moves into the list, the arrows, `PgUp`/`PgDn` and
`Home`/`End` walk it, scrolling the banner to keep the cursor in view (back
on the first session the banner shows from its top), `Enter` opens the
session under the cursor, `F2` renames it, `F8` or `Delete` deletes it after a
confirmation, and `Tab` or `Esc` goes back to the prompt. `Ctrl+F` searches
the list: the prompt box takes the query, its border titled **Search
sessions** and counting the matches, and what you had typed waits. The list
keeps only the sessions whose titles match — fuzzy, best first, in the same
syntax as the [command palette](ui.md#command-palette) — with the matched
letters underlined, and the fields make way for it. The arrows and
`PgUp`/`PgDn` move the cursor straight from the query, `Enter` opens the
session under it, `Tab` moves between the query and the list, `F2` and `F8`
act on the session under the cursor, and `Esc` ends the search at once,
bringing back the whole list and what you had typed. Each MCP server
keeps one line past the rule, rewritten as it changes: its tools and how many of them
are on, connecting, needs sign-in. The banner gives way to the conversation as
soon as you send your first message, and those lines stay at the top of it;
from then on every change is a line of its own — a server reconnected or
changing its tools, a toolset applied (`mcp github: 3 of 12 tools on`,
`Tools switched off: shell; on: —`) — since from there the model has a
different set.

The **Tools** chip (and the banner's tools line) opens a checklist of what
the session may use: the built-in tools, the skills, and each MCP server's
tools once it has connected. Every group opens collapsed to its heading, which
shows how many of its items are on (`▶ [-] MCP github  3/12`): `→` or a click
on the arrow opens it, `←` closes it (or goes from an item up to its heading).
The checkbox on a group's heading switches the whole group on or off at once,
open or not, and shows `[-]` while it is partly on. The list applies however
it is closed — `Enter`, `Esc` or a click beside it. Every configured MCP server
has a heading, one that has not connected too — with its state beside the
name (`needs sign-in`, `failed: …`) — and buttons at its right end, standing
in one column: `[↻]` connects it again (`r` on the heading), and on a server
that signs in with OAuth `[⇥]` signs in or `[⇤]` signs out (`l`) to its left.
A button does what it says and leaves the list open, brought up to date. A
server the project brings that waits for approval (see below) has a checkbox
of its own on its heading, unticked, what it would run beside it, and no
buttons (`[ ] MCP: ext  npx ext-server`): ticked,
it is approved at once, the list staying open: the server connects and its
tools come under the heading, on, even if the session had switched them off.
A server that connects while the list is open appears in it there and then — its heading loses its remark and its tools come under it — so you do
not have to close the list and open it again to see where a server stands;
what you had ticked stays ticked.
Unchecking an item before the first request keeps
it out of the model's context altogether — its description and schema are
never sent, which saves tokens and takes the capability away. Later in the
session an unchecked item stays in the context, so as not to throw away the
provider's prompt cache, but every call to it is refused; it leaves the
context at the next moment the cache is lost anyway — a compaction, an agent
or model switch, in the middle of a run too. Checked again after that, it is
marked *back at the next compaction or switch* and returns at the next such
moment, so turning it back on costs no cache either; on an external agent it
stays out until a new session. The set is
kept in the session log, so a reopened session comes back with it, and a new
session started in the panel begins with it, out of the context. Claude Code
has the checklist too, and it works the same: the agent takes termide's tools
and prompt when its session opens, so a change before the first request starts
it again on the new set, which takes a few seconds. Codex and Gemini CLI have it once an MCP server of termide's
has connected, with those servers' tools alone. Other ACP agents bring their
own tools, so they have no checklist.

The panel's `[≡]` menu is kept to the actions with no home elsewhere —
**Session info** (also `F3` and `/usage`), **Rename session**, **Save chat as
Markdown…** (also `Ctrl+S`), **Fork session** (also `F5` and `/fork`) and
**Delete session**. The assembled system prompt
opens with `/prompt`. Saving the chat writes the conversation through a Save As
dialog, named after the session: each day under its own heading, and under it
each of your messages and each of the agent's answers under a heading of 🧑 or
🤖, the speaker's name (a custom agent gives its own) and the time.
Reasoning, tool calls and their output, and the panel's notices are left out;
a message sent as `/name args` is saved as you typed it. The whole branch is
saved, a compacted part included. Managing sessions
is on the F-keys and in the AI menu instead: `F7` starts a new session, `F6` opens
the picker of this directory's sessions (newest first, the current one marked
`●`), `F5` forks the current one, `F8` deletes it after a confirmation, and
`F2` renames it, starting from the title shown: the name, or the first prompt
when it has none. Switching waits for the current task: stop it with `Esc`
first if the agent is still working. A fork asks nothing of the run, so it
works while the agent is busy.

Forking copies the session log and opens the copy in a new agent panel, which
takes up the conversation where it stood — the same messages, the same agent and
model — while the panel you forked from keeps working at its own log. The two
part at that moment: each goes on writing its own file, so one conversation now
runs in two places, and you can have the agent try two approaches side by side.
The copy takes a name of its own — the source's with a counter on it,
`Refactor` becoming `Refactor (2)`, then `Refactor (3)` — so the two are told
apart in the picker and in the panel's title, where the counter sits next to
the label (`Agent (2): Refactor`) so a narrow panel keeps it; rename either
whenever you like.
The copy is a session like any other: it shows in the session picker and in a
fresh panel's banner once its panel lets it go, and you can switch back to it.

`/fork <focus>` forks with a focus: once the copy opens, it is compacted on
that focus, as `/compact <focus>` would — the older part of the conversation
summarised with the focus in mind, the latest kept as it is — so the copy
starts with what bears on the work you split off rather than the whole
history. The panel you forked from is not compacted. A copy too short to
compact stays whole, with a notice saying so.

A copy run by an [external agent](#external-agents) that can branch its
sessions (ACP's `session/fork`; Claude Code can) branches off the agent's
session of the source rather than opening a new one told the conversation:
it holds the same conversation, tool calls included, and what the agent has
cached of it serves the copy too. Its focus then goes to the agent's own
`/compact <focus>`, once the agent has started. A copy that cannot branch —
the agent cannot, has lost the session, or the copy works in another
directory — opens a new session told the conversation, as a reopened one
does, and keeps it whole whatever the focus. The agent can fork too, handing
part of its work over to a copy (see
[Forking part of the work](#forking-part-of-the-work)).

From the input, `/new` starts a fresh session (keeping the current one),
`/fork [focus]` copies this one into a new panel, and `/clear` starts one too but
deletes the current one first; `/rename` (or `/name`) renames it. The model,
agent and permission-mode pickers are the status-bar chips.

A session you never send anything to is discarded when you switch away from it
or close the panel, so opening a panel and closing it — or trying a couple of
new sessions — leaves no empty logs cluttering the list or the disk. A session
you have named or sent even one message to is always kept.

| Key | Action |
|---|---|
| `Enter` | Send. While the agent works, the text is queued for the next turn instead and waits in the state strip above the input |
| `Shift+Enter`, `Alt+Enter`, `Ctrl+J` | New line in the input |
| `Esc` | Clear the input when something is typed (even while a task runs); with the input empty, stop the running task; with nothing running either, pick a message to rewind to (see [Rewinding to a message](#rewinding-to-a-message)). `Esc` never closes the agent panel |
| `Ctrl+O` | Expand or collapse every block, and new blocks after them |
| `Tab` | Move focus between the input and the chat; in the chat, `↑`/`↓` pick a block, `Space`/`Enter` fold or unfold it, `→`/`←` unfold or fold it as in the file manager's tree, `Shift+→`/`Shift+←` pan its diagram too wide for the panel, `o` opens it in its own panel (a picture in the image panel), `O` opens its picture or written page outside, and any other character goes back to the input and is typed there; on a fresh session's banner, `↑`/`↓` pick a recent session and `Enter` opens it |
| Click an unfocused panel | Only focus the panel: the click selects no block, opens no session and places no cursor; click again where you meant to |
| Click a block | Focus the chat and select that block (the selected block is shown inverted, success and error colours keeping their hue); click it again to fold or unfold it |
| Ctrl+Click on a link | Follow it inside termide, as a link opens from the terminal (see [HTML preview](html.md)): a link in an answer, the file or page a tool call's headline names, or a web address, server address (`smb://`) or existing path written out in the text. Holding `Ctrl` over one lights it whole |
| Ctrl+Alt+Click on a link | Open it outside — a web address in the browser, a file in its system application |
| `Ctrl+C` | Copy: the selected prompt text, or — with a block selected in the chat — the block's text |
| `Ctrl+X` / `Ctrl+V` | Cut / paste the prompt selection |
| `Ctrl+A` | Select all the prompt text |
| `Shift+arrows`, `Shift+Home`/`End`, `Ctrl+Shift+arrows` | Extend the prompt selection by character, to the line edges, by word |
| `Ctrl+Left` / `Ctrl+Right` | Word-by-word navigation in the prompt |
| `Ctrl+Z` / `Ctrl+Y`, `Ctrl+Shift+Z` | Undo / redo a prompt edit |
| `Shift+Tab` | Cycle the permission mode: ask → plan → edit → configured → auto → all |
| `F2` | Rename this session (the same prompt as the `[≡]` menu); in the banner's list of sessions, rename the one under the cursor |
| `Ctrl+S` | Save the chat as a Markdown file (your messages and the agent's answers under who and when, each day under its own heading); also the `[≡]` menu |
| `Ctrl+T` | In a view of another agent's task, take the task over, after a confirmation (see [Subagents](#subagents)) |
| `F9` | In a view of another agent's task shown over the layout, move it into a panel of its own (see [Subagents](#subagents)) |
| `F3` | Open the usage window on the session info (model, agent, mode, directory, created/last-active times, messages, compactions, cache hits, how much `shell` output was cleaned, tokens, context and what fills it, who spent the tokens on which model), with the project's and every project's spending a `Tab` away (see [Usage across sessions](#usage-across-sessions)); also `/usage` and the `[≡]` menu |
| `F4` | Pick a message to rewind the session to, as `Esc` does in the idle empty prompt |
| `F5` | Fork this session (after a confirmation): its log is copied and the copy opens in a new agent panel, while this one goes on working at its own |
| `F6` | Switch session — open the picker of this directory's sessions |
| `Ctrl+F` | Search the conversation (see below); on a fresh session's banner, search its list of sessions by title in the prompt box; `Esc` ends the search |
| `F7` | Start a new session (the used one is kept in the list) |
| `F8` | Delete this session (after a confirmation) and start a fresh one; in the banner's list of sessions, delete the one under the cursor |
| `/name args` + `Enter` | Send the prompt template `name` with `args` filled in, run the command script `name` or send the skill `name` (`/skill:name` when the name is taken); `/compact [focus]` summarises the session, `/undo` takes the last request back, `/changes` reviews the agent's changes in the diff panel, `/new` starts a fresh session, `/fork [focus]` copies this one into a new panel (compacted on the focus when given), `/clear` starts one after discarding the current session, and `/rename [name]` (or `/name`) renames it; `/pause` stops the run after the current step and `/continue` resumes it (or, before the step ends, cancels the pause, and after a failed run tries its request again); `/loop [interval] <prompt> [until: <condition>]` re-runs a prompt on an interval (or back-to-back) — with `until:`, until a judge finds the condition met —, `/loop` alone shows the active loop, `/loop stop` (or `Esc`) ends it; `/goal <what to achieve>` works autonomously toward a goal until a judge says it is reached, `/goal` alone shows the active goal, `/goal stop` (or `Esc`) ends it; `/handoff` briefs the unfinished work, then offers to save it to `HANDOFF.md` or start a new session from it; `/usage` opens the usage window on the session info and `/prompt` opens the assembled system prompt; `/mcp` lists the MCP servers, `/mcp reload [server]` reads their configuration again (for one server, or all), and `/mcp login <server>` and `/mcp logout <server>` sign in to one and out of it, and `/trust` lists the servers a project brings that wait for your approval, `/trust <name>` approving one (see [MCP servers](#mcp-servers)) |
| `↑` / `↓` | Move between the rows of the input as drawn, a wrapped line included; on the first or last row: take back the messages still queued (`↑`, while any wait), else recall an earlier request of this session, or come back to what you were typing. A recalled request opens with the cursor on the edge the arrow came in through, so repeated presses keep walking history |
| `Tab` | Complete the highlighted `/command` or `@file` while the list is open |
| `Ctrl+↑` / `Ctrl+↓`, `PageUp` / `PageDown` | Scroll the session |
| `Ctrl+Home` / `Ctrl+End` | Jump to the start, or back to following the newest output |

The conversation is a stack of blocks, each opened by a mark:
`› ` for your message and for the agent's answer, `@ ` for its reasoning, `$ `
for a shell call or a command offered for you to run, `< ` for a file read, `> ` for a write, `± ` for an edit,
`/ ` for a skill, `& ` for a subagent and every message to or from another
agent, `* ` for an MCP tool, `¿ ` for a question to you, `● ` for a
breakpoint and `→ ` for any other debugger step, as the editor gutter marks
them, `# ` for the system prompt. The marks are in the accent,
except the system prompt's `#`, dim like the prompt itself. The answer is shown in full;
a user message or the system prompt longer than five lines is
folded to a preview that keeps the first line and the last few, with a
`… N more lines` note between them. A block of five lines or fewer has nothing
worth hiding, so it is shown in full with no fold marker; so is any finished
block that takes a single row unfolded. A finished tool call
folds to its headline alone: a shell call's first command line, clipped to
one row like folded reasoning, or any other call's subject — a path, a URL, a
query, a subagent's task — wrapped under the action rather than clipped; how
long it took (`🕒`) shows once it is unfolded. A tool call's mark
and action are in the accent while it runs, then turn the success colour once
it succeeds or the error colour once it fails; its subject keeps its own
colour. A single row carries no `✓`, the colour of its mark telling how it
ended; the unfolded form of a failed call ends with the `✗`. An edit's
headline ends with the lines it added and removed (`+3 −1`), folded or not,
and its unfolded form shows the diff's hunks alone, the file being in the
headline — the whole diff, even one too large to have been sent to the model
inline; a note under it says when the text matched only once whitespace
differences were ignored. `Ctrl+C` and `o` on the block give the result as
the model got it. Durations grow from seconds to minutes, hours and
days (`2s`, `1m13s`, `2h5m`, `3d4h`). Finished reasoning folds the same
way, to its first line alone; unfolded, it shows the `⏫`/`✍️` lines. Its
`@ Thinking` is in the accent while it streams, and dim like the reasoning
once it finishes. A block still in progress — a
streaming reasoning, a running tool call with its live output — is always shown
unfolded and folds only once it finishes. Your
message reads as plain text on a faint background; the reasoning, the system
prompt and a tool's output are dim text, except an edit's diff, which is
coloured the way the Git diff panel colours one. A long line of output wraps
to the panel width under its indent. Every step opens with its type
glyph and a localized action in the same accent, then its subject: the
reasoning as `@ Thinking` and its text, a shell call as `$ Running` and its
command (dim, wrapped to the width), a file tool with its path
(`< Reading src/main.rs`, `> Writing`, `± Editing`), a web tool with the URL or
the query (`↓ Fetching https://docs.rs`, `? Searching ratatui scrollbar`), a
skill with its name and arguments (`/ Using skill review src/x.rs`), a
subagent with its name and the first line of the task (`& Delegating to
reviewer · check the diff`), an MCP tool with its server, name and arguments as
`key=value` (`* Using MCP github: create_issue title=Crash`), the debugger
with its action and what it acts on (`→ Debugging debug-server`,
`● Setting breakpoint src/main.rs:42`, `→ Stepping over`); any other tool
as its name and a summary. The reasoning is its own block above the
answer, and its text wraps to the width. Only the system prompt
opens with a dim dashed rule that sets it apart from the block before; an
annotation has none, its glyph marks it. A blank line follows your message and another precedes the answer, and one
follows an answer that more steps come after; the reasoning and tool calls in
between stack with no gap. A folded block is marked
with `▸`, an unfolded one with `▾`, right after the step's action
(`@ Thinking ▸`, `$ Running ▸`, `< Reading ▸ src/main.rs`) or the system
prompt's `#` (`# ▸`).

A ```` ```mermaid ```` block in an answer is drawn as the diagram itself, at
most half the panel's height: a taller one shows as one row from the start,
`┊ ▸ mermaid … N more lines`. Unfold it as any block — `Enter`, `→` or a
second click on the answer — and every diagram of the answer shows whole;
fold the answer by hand and each is that row. Scrolling folds nothing: what is
out of sight is not drawn anyway, and is as you left it when you come back.
With `fold_blocks = "never"` diagrams have no limit and never fold.

A diagram wider than the panel is not cut at its right edge: its rows stay
whole and a scrollbar under it shows how much of it is in view. The horizontal
wheel or `Shift`+wheel over the diagram or its scrollbar pans it, and so does a
click or a drag on the scrollbar; with its answer picked in the chat,
`Shift+→`/`Shift+←` pan it too. The `┊` bar stays put while the diagram moves,
each diagram keeps its own position, and copying the answer still copies the
whole diagram. A diagram that fits looks as before, with no scrollbar.

Pictures show the same way: one `read` returned, under its headline even
while the call is folded, and one you pasted, inside your message. A picture
is drawn with the terminal's graphics (Kitty, Sixel, iTerm2, or half blocks
where there are none), no larger than itself, as wide as the panel and at
most as tall as half its height or half its width, whichever is more, centred
across the panel. A picture cut by the panel's edge shows the part of it in
sight. With Sixel or iTerm2, which send a picture again wherever it moves, a
picture that is moving — scrolled, or pushed up by what the agent writes —
is an empty frame of its size until it has stood still for 150 ms, and then
the part in sight is sent as a picture of its own; with Kitty it moves as
text does. Folding its block by hand
folds it to `▸ PNG 1280×800`; unfold the block to see it again.

A click on a picture picks its block, as a click anywhere on the block does;
a second click on it opens the picture in the image panel, and `Alt`+click
opens it at once outside, in the system's default image viewer. With the block
picked in the chat, `o` opens its first picture in the image panel and `O`
opens it outside. A picture `read` returned from a file that is still there
opens as that file; any other — one you pasted, one an MCP tool or an external
agent sent — is written to a temporary file first.

A page or document the agent writes is not shown in the transcript: a `write`
of an HTML, Markdown or Mermaid file (`.html`, `.htm`, `.md`, `.markdown`,
`.mmd`) adds one row under the path in its headline, `Open in HTML ↗` (at the
block's body indent in a panel too narrow for it there). A click on it,
or `o` on the block, opens the file in the viewer it opens in from Open… — the
HTML, Markdown or Mermaid panel; `Alt`+click, or `O` on the block, opens it
outside, in the system's default application.

While a run works, a run clock sits right-aligned under its last block: an
animated `✽` and the time since the request was sent. It has its own glyph
rather than `🕒` because the figures under each block describe that block
alone, while this one is the run's total. When the run ends the clock freezes
where it stood and dims, so a resting `✻` never reads as a working one. A run that ends on an answer keeps it in the answer's meta
(`✻ 3m41s`), under the answer's own time and `✓`/`✗` — a failed call's error
included. A run whose end the answer cannot tell (one ended on a tool call, or
aborted after an answer that went fine) keeps it as a closing line after its
last block, with the time it ended and how: `✻ 3m41s · 21:03:41 ✗`.

`/pause` takes effect as soon as the tool call or model reply in progress
finishes — not at the end of the whole step, so a step that fetches several
pages stops after the current one. The tasks the panel handed to delegates
wait with it: each holds before its next request or call, and `/continue`
lets every one of them go on where it stood. The answer of one that ends during
the pause waits for `/continue` as well. The hold includes the task the run
waits on: the call in progress, it holds the run's pause with it, so the
pause stays asked for, its `[▶]` withdrawing it and letting the delegate go
on. A delegate run by an external agent runs its own loop, which no pause
reaches: its turn is cut short, and once the pause is lifted the same
session is told to carry the task on. The pause's row in the state strip
counts the held ones (`‖ Paused · 2 waiting`). A held delegate's view says so on the
rule above its buttons (`‖ paused`), since its log stops growing with nothing
else to tell why. Stopping the run, paused or not, stops every task it handed
over, in the background too; what those answer reaches the agent with your
next request instead of starting a turn, kept in the session's log until
then, so a reopened session sends it too. The calls it leaves unrun wait for
`/continue`, which runs them first; a new request instead closes them as not
run. A run stopped with `/pause` gets a pause line instead, `‖ 1m12s`: it counts
how long the pause has lasted, its `‖` marked while the pause is on, and
keeps that length, dimmed, once the run continues. A continued run's clock goes on from the
original request, so its total includes the pause. The run controls sit at the
right end of the prompt box's top border, in view whatever the transcript's
scroll: `[‖]` pauses the run, like `/pause`, and `[■]` stops it, like `Esc`,
while the agent works; once a pause is asked for, `[▶]` takes the place of
`[‖]` and withdraws it (so does clicking its notice in the state strip, or
`/continue`); while paused, `[▶]` continues the run, as does clicking the pause line or
`/continue`, and `[■]` gives the paused run up (the calls it left unrun are
closed by the next request). Claude Code, Codex and Gemini CLI run their own
loop, which cannot stop between steps: they show `[■]` alone, and `/pause` says so. The
controls take the panel border's accent color at rest; `[▶]` is green. Once `[■]` (or `Esc`) is pressed,
a stop cannot be taken back: until the run has actually stopped, only a red
`[■]` stays, and pressing it again does nothing. Meanwhile the run clock gives
way to `stopping… ✻ 2s`, ticking how long the stop takes; once it is done, the
stopped answer ends on `✗ cancelled` with its time and status, and nothing else
is left behind. An external agent stopped before it answered anything is
started anew on the same session, with a notice saying so: its adapter may
otherwise go on with the cancelled request out of sight and keep the next one
waiting behind it.

Every ticking timer in termide — the run clock, a subagent's, a pause, a
stop, a file operation's, a remote connection's — shows the same `✻` spinner
and the same duration: whole seconds, as the two largest parts (`45s`,
`1m13s`, `2h5m`, `3d4h`), a zero smaller part left out (`5m`, `1h`).

Closing the panel or termide does not end the work under way for good. While
a run, a `/goal` or a `/loop` is going, closing the panel or quitting asks
first. The session log records where each run starts and ends, and the goal or
loop going with its count of turns and, for a loop waiting out its interval,
when its next run is due. A session reopened after a run was cut off or
paused, or with a goal or loop left going, shows the run's closing line (`✻ 3m41s
· 21:03:41 · cut off` for a run cut off) and asks on a card whether to carry
the work on, naming the run and how long ago it stopped, the goal or loop and
how far each has gone. Nothing runs on its own. **Continue** (or `/continue`,
`[▶]`) carries it on: a paused run first runs the calls it left unrun; a run
cut off goes on from the transcript, but the calls it left without a result
are not run again — each gets a result saying termide closed while it ran or
before it started and that it may have run in part, so the model checks
before repeating it. A goal is judged and a loop runs again once what is left
of its wait has passed. Claude Code, Codex and Gemini CLI, which cannot be
resumed between steps, are told to carry on where they stopped; the calls they
had running when termide closed stay in the transcript with that same result.
**Drop it**
(or `[■]`) gives the work up; **Decide later** leaves the panel waiting at the
pause, and a new request takes over, as it does over any pause. A goal or loop
keeps its count of turns across the reopen, so its cap still holds. Sessions
left so are marked `⏸` in the session lists, and a panel that reopens one is
highlighted until seen and rings the bell, as a panel waiting for you does.
A delegated task's own log records its run the same way, so a task termide
quit upon is left unfinished there too: its session shows `⏸ &` in the lists,
and opening it asks to carry the task on as any other session does. The
carry-on card names each unfinished delegate of the session it reopens
(`& search · find the loader — unfinished`). The panel that delegated it is
the one to carry them on, so it keeps the unfinished ones in view instead:
each holds a row above the input
(`& Delegating to · search · left unfinished  find the loader`), and clicking
that row shows the task over the layout, as it stopped: `F5` or **Continue**
under it carries it on, and the view then follows it as any running
delegate's; `F9` moves it into a panel of its own, where its own card asks.
Carried on in such a panel, it answers the panel that delegated it once its
run is over, and with no panel holding that session it says the answer has
nowhere to go. No panel of a delegate opens by itself.

**Continue** on the carry-on card carries the panel's own work on and, with
it, the delegate it left behind. With several left, the card offers
**Continue all** or **Choose which to continue…**, which lists them with a
checkbox each: those checked go on, and the rest keep their rows. The
delegates are started before the panel's agent goes on, so it finds them at
work rather than handing the same tasks over again. A session that stopped on
a failed request asks about the request first and, once it is to go again,
about the delegates before it does; a request left to wait, or given up, is
followed by the same question. Each delegate runs again out of sight under the
`start_session` call that handed it over, taking its steps back from its own log —
what it did before stands there, so it goes on rather than starts over — and
answering the panel that delegated it when it is over. A delegate run by an
external agent goes on in the agent's own session, which its log names, or,
when the agent no longer holds it, is told a recap of the log. Its permission requests
come to that panel as cards, since a task run out of sight has none of its
own. A panel with nothing of its own left unfinished asks about its delegates
alone, and the card starts only those. **Decide later** leaves the
rows above the input and the tasks waiting in the session lists (`F6`), marked
`⏸ &`; a delegate whose runner is gone — one that cannot be carried on here —
says so in the panel that asked and stays in those lists.

A session is held by one termide at a time. Another termide opening the same
project — while the first still runs, maybe in a terminal window out of sight
— does not take its run for one cut off: its panel shows the session
read-only, starts no agent, sends nothing and offers nothing to carry on, and
says which process holds it. It looks again every two seconds; once that
termide lets the session go — its panel closed, the session switched, termide
quit or killed — the panel takes it up as it then stands and asks about its
unfinished work as any reopen does.

### When a run fails

A failure is sorted by what can be done about it: a network error or an
overloaded server, a rate limit, a used-up subscription or quota, a sign-in
that is needed, a request the model refuses, a full context, an external agent
whose process stopped. A built-in connection reads the HTTP status, the error
body and `Retry-After`; Claude Code's adapter reports the kind of error and,
for a subscription limit, when it resets; for Codex and Gemini CLI the kind
and the reset time are read from the error's text ("resets 9:50pm", "try again
in 2 hours"). A time of day is taken on the local clock.

Failures that pass within moments are retried before the run gives up: a
network error, an overloaded server, a rate limit whose reset is less than a
minute away — three tries at most, and only while the model has not started
answering, so nothing is written twice. A limit that resets later ends the run
at once rather than hang it silently.

Then a card asks what to do. It does not repeat the error — the failed reply
above it carries that, and its title says what stopped the run — so it holds
only what the moment adds: when the limit resets, and when the request goes
again unanswered:

- **Wait until 21:50 and try again** — for a limit with a known reset.
- **Try again now.**
- **Keep trying until it goes through** — a network outage or a limit without
  a stated reset: the waits grow from 15 seconds (a minute for a limit) up to
  5 minutes (30 for a limit).
- **Another connection…** — a limit, an outage or a rejected key, when there
  is another connection: picks one and tries the request again there at once,
  which is how a subscription limit is got past. `Esc` on the list leaves the
  card up.
- **Compact the context and try again** — a full context, built-in agent only.
- **Restart the agent and try again** — an external agent that stopped.
- **Stop** (`Esc`) — gives the request up, and a `/loop` or `/goal` with it.

The status strip's agent and connection chips stay clickable while the card is
up too: a session moved from there to another agent or endpoint keeps the
card, still open, to be answered with **Try again now**. The request is tried
there with the backoff its earlier tries have grown.

A sign-in card says what to sign in to: on the built-in agent, the
connection's API key, in the settings or its variable; on a connection's CLI
agent, the command that signs it in (`claude /login`, `npx @openai/codex
login`, `npx @google/gemini-cli`); on another external agent, its account.

Under `ask_else_wait` the detail names one more moment: when the request is
tried again unanswered. Any answer, `Esc` included, takes it back.

The card keeps up with the clock while it stands open: its reset time counts
down, and once the reset has gone by its **Wait until…** row goes with it —
the detail then says the reset was at that time and has passed, and what is
left to pick is **Try again now**. A row never names a moment already behind.

Trying again sends no new message: the built-in agent asks the model again on
the conversation as it stands, and an external agent gets the same request
again, or, when its failed turn had already called tools, a note to carry on
from where it stopped, so nothing it did is done twice. An external agent
whose process died is restarted once per request without asking; a second
death brings the card.

While a request waits to be tried again, the state strip above the input shows
`↻` with the reason and when the next try goes, counting down; `[▶]` or
`/continue` tries at once and `[■]` or the row's `✕` gives the wait up, as
does sending a new request. `/continue` also tries a failed request again after the card was
dismissed.

Closing termide while the card is up, or while a request waits, does not lose
the choice. The session log records the held failure, so reopening that
session raises the same card again — with its countdown as it stands then, so
a reset that has gone by is not offered — and runs nothing until you answer.
**Try again now** resends the request as it would have been resent then; an
external agent, which keeps no copy of it across a close, is told to carry on
instead. **Stop** answers for good: the card does not come back. A session left
so is marked `⏸` in the session lists. A `/goal` or `/loop` the request
belonged to comes back with the card and waits on it.

`on_limit` under `[ai]` (in the settings, **On a limit or outage**) decides
whether the card comes up for failures that pass on their own — a limit, a
network outage: `ask` (default) shows it, `wait` waits for the reset (or keeps
trying) without asking — the choice for an unattended `/goal` or `/loop`,
which carries on afterwards — and `stop` ends the run as before.
`ask_else_wait` shows the card and, if nobody answers it by the moment `wait`
would try again — the reset, or the backoff when none is stated — tries the
request again by itself; the card names that moment. A card brought back on
reopen whose reset has already passed gives about half a minute first. A
sign-in, a refused request and a full context always ask.
A delegated task stopped by the same kind of limit is not asked about here: it
is parked, keeps a row of its own, and goes again at its reset or the moment
the panel moves to another connection — see [Subagents](#subagents).

Waits go by the wall clock as well, so a reset that passes while the machine
sleeps is tried as soon as it wakes. Projects of the last run whose agent left
a request waiting are loaded in the background on reopen, so their tries go at
their time without entering them first.

The closing line is one kind of annotation — a line that marks a moment in the
conversation rather than holding content. The others are the panel's notices:
`·` for information (a model switch, a finished compaction), `!` for a warning
(a stopped goal, a busy agent), `✗` for an error outside a block (a failed
compaction, an MCP error). An error inside a turn stays in its answer block.
Annotations never fold. A notice's text wraps to the width under its glyph; the chat cursor can stop on a notice, so an
error can be selected and copied like a block, while it passes over a run's
closing line.

What holds right now rather than what happened lives in the state strip, a few
rows between the conversation and the input that appear only when there is
something to show. Every row reads the same way: its glyph and what it is in
the accent, then, dim, short facts about its state and what it works on, and at
the right edge how long it has gone on and, where it can be called off, `✕`;
when a row is short, what it works on gives way first. No row spins: the
transcript's live line shows that the agent works. In order: the agent's
checklist, when it keeps one, under its title and progress on the strip's rule
(`╌╌ Checklist 2/5 ╌╌╌`), a row per step (`✓` done, dim; `▸` in progress, in the
accent; `○` still to do), a long one showing the last step done and what
follows it, the rest folded into `✓ +N` and `○ +N` — Codex and other ACP
agents report theirs as their plan, and a dashed rule sets it apart from the
rows after it; a list carried through stays in sight,
every step checked, until your next request, and a reopened session shows the
list as it stood; then a retry waited
for (`↻ Usage limit reached  trying again at 21:40 (in 3m12s)`) or a pause
asked for (`‖ Pausing  after the current step`; once it takes effect the
transcript's `‖` line takes over, and a click anywhere on the row withdraws
it); each message queued while the agent works (`› Queued  …`, its first line
and how long it has waited, with a `✕`; after three, a count of the rest); an active goal
(`◎ Heading for the goal · checking  …` while the judge decides) and loop
(`↺ Repeating every 5m · 3/100 · next in 3m12s  …`), for as long as either
goes on, with how long it has run — a click elsewhere on the row brings its
latest run into view; and, closest to the input,
each subagent still running
(`& Delegating to · agent  task`, worded as its block, with what it did last
or its wait for a slot before its time; after three, `& +N`, which a click
unfolds into all of them, with a `& ▴` row after them that folds them back) and each command
the agent moved to the background (`$ Running  cargo test`), so one whose
block has scrolled out of view still shows it works. Each of these has a `✕`
that stops it, after a confirmation; a click elsewhere on its row selects the
block and brings it into view, and for a subagent opens the panel following
it or running it (see [Subagents](#subagents)). The session's open terminals
follow (`$ Terminal · dev  npm run dev` with how long the command has run, or
`$ Terminal · tests · idle`; after three, a count of the rest): a click opens
the terminal in a panel, and its `✕` closes it, after a confirmation (see
[Terminal sessions](#terminal-sessions)). Everything queued
goes to the agent at once, as a single message with the pieces joined by a
blank line — messages typed while the agent works are usually one thought
added to — and leaves the strip then, showing up in the conversation as your
message. Until the agent takes it, `↑` on the input's first line or the `✕`
on a queued row takes the queue back into the input, ahead of anything typed,
to edit before it goes; stopping the agent hands it back the same way, so
nothing queued is sent or lost by a stop. An external agent that takes
messages in the middle of its turn — Claude Code, Codex — is offered each one
at once: its row then reads `› Sent  …`, without a `✕`, until the message
shows in the conversation, and neither `↑` nor a stop takes it back, since the
agent already has it. An external agent whose process dies takes nothing
more: what is still queued for it, a message it was offered and never
answered included, goes back into the input the same way, with a notice
saying so, and stays there when the agent is started anew — nothing is sent
again by itself. The built-in agent keeps its queue over a failed request,
and the queue goes with the request when it is tried again.

The system prompt in effect is shown as a folded `# ` block at the start of a
session and again whenever it changes before your next message (switching agent
or mode, for instance), so what the model was told is always in view.

Your message and the agent's answer each end with a dim, right-aligned time and a
`✓`/`✗` status (`18:34:01 ✓`), at the end of the text's last row when it fits
there; the reasoning and tool blocks carry only their
work figures, no wall-clock, and show them only unfolded. A tool call shows
how long it took (`🕒 6s`) and its status. A call that waited on a permission question shows that
wait apart, first, as the pause it was: `‖ 12s 🕒 2s`, the `‖` marked and
ticking while the question is up; the `🕒` counts only the call's own run. A
`start_session` call shows before it what the subagent's model calls spent, its
reviewer's included, in the form of the session's totals: `↑3k ↻40k ↓800 🕒 1m2s`. When a turn reasons, the reasoning block carries the turn's cost —
the prefill phase (`⏫ 6s (↑42k, 7k tok/s)`) and the generation phase
(`✍️ 12s (↓5k, 420 tok/s)`), each with its duration (whole seconds), token count
and average speed; large counts are abbreviated (`40k`, `1.2M`). A turn with no
reasoning shows those on the answer instead.
While a turn is still running, the same right-aligned meta zone shows the live
figures: until the first token, a `⏫` prefill line with how long the model has
been reading the prompt and an estimate of its size (`⏫ 14s (↑~48k)`), or, from
a server that reports its progress (llama.cpp, omlx), a bar with the tokens
read so far and the speed over those not served from its cache
(`⏫ 14s ▰▰▰▰▱▱▱▱ (↑24k/48k, 1k tok/s)`), and before that, while the request
waits for a slot of its connection (`max_concurrent_requests`), a `⏳` line
with how long it has waited and how many wait before it (the prefill is timed
from when it is sent); once
tokens stream, a `✍️` generation line with the running duration, estimated
tokens and speed; and below either the run clock. The exact input count and
prefill speed come with the finished block. A compaction, `/compact` between
runs included, shows the same `⏫`/`✍️` lines for its summary call, and the
status bar's context figure drops to the summary and the kept tail as soon as it
ends. An external agent shows no live
prefill line, as its message starts with its first text. Reopening a
conversation restores each block's time, its reasoning, the turn's
prefill/generation lines and each tool call's duration from the log, and the
whole conversation: the blocks a compaction took out of the context stay above
its notice, as they did while it ran.

Unfold a block to see all of it: click it, or press `Tab` to move into the
chat and `Space`/`Enter` or `→` on the block the `↑`/`↓` cursor is on (`←`
folds it back). `Ctrl+O`
unfolds everything at once and keeps the blocks that arrive after it unfolded
too; pressed again, it folds everything back and new blocks fold as
`fold_blocks` says (on finish, when that is `never`). `o` opens the selected block in its own
read-only panel for a bigger view (a command with a saved full log opens that
file). `Tab`, or a click back on the input, returns focus to the input. The
panel follows the newest output until you scroll up, and resumes following when
you scroll back to the bottom.

`Ctrl+F` searches the conversation: your messages, the answers, the reasoning,
the commands and their output, folded blocks included. The same bar as in the
editor and the terminal takes the place of the prompt, with the number of
the match and how many there are, `[Aa]` for case and `[.*]` for a regular
expression; what you had typed in the prompt waits for the search to end. `Enter` or `F3` goes
to the next match and `Shift+F3` to the previous one, and `PgUp`/`PgDn` scroll.
A match in a folded block unfolds it, and the block folds back when you move
on. While the agent works the count keeps up, but the view stays where you are.
`Tab` moves from the bar to the block with the match and back; `Ctrl+F` returns
to the bar too. `Esc` closes the search, leaves you at the place found and
brings the prompt back, as typing or pasting text over the conversation does.
The next `Ctrl+F` offers the last query again, selected: `Enter` goes to its
first match, and typing replaces it. The `[‖]` and `[■]` buttons on the prompt's
border come back with it.

To copy a whole block, select it (click it or move to it) and press `Ctrl+C`.
In the prompt, `Ctrl+C` copies whatever is selected there instead — selected
text is shown inverted, so it is clear what a copy will take.

Mouse selection works inside the prompt box: press to place the cursor, drag to
select (across wrapped rows), release, then copy or cut. In the transcript a
drag selects text the way a terminal does, from the cell it started on to the
one under the pointer, scrolling when dragged past an edge; `Ctrl+C` copies it,
each row trimmed of its trailing padding. A line the panel wrapped is joined
back into one, in messages, answers, reasoning, commands and their output, so a
long command runs as written. A copy of an answer reads as the text it shows:
without the `›` mark, the indent and the bars of code blocks and quotes. A click without a drag (acting on
release) selects the block under it instead and clears the text selection.
The panel keeps one mouse selection: a click anywhere in it — the prompt, an
answer to a question, a button — or typing in the prompt clears the
transcript's, while switching to another panel and back keeps it.

What the agent runs is captured cleanly for the model: colour and cursor
escapes, progress-bar redraws, spinner frames and long runs of near-identical
build lines are stripped or collapsed before the output enters the context,
so a noisy command costs far fewer tokens. A test run — Rust (`cargo test`,
`cargo nextest`), Python (`pytest`), Go (`go test`) or JS/TS (`jest`,
`vitest`) — drops the passing and skipped test lines and keeps the failures and
the result summary. The full, untouched log is still
written to a file whose path the tool reports, and you still see the raw
stream live in the panel. The session info (`F3`) shows, after the cache
hits, **Cleaned shell**: the share of the session's raw `shell` output
the cleaning took out, in characters, and about how many tokens that was,
read from the log.

The status chips run, left to right: the agent, the permission mode, the
**Reasoning** level (none for a model that cannot be asked), the connection with its protocol
(`local · OpenAI Compatible`) and the model; an external agent shows its own
reasoning setting and an **Options** chip for its other settings instead (see
[CLI agents](#configuring-a-model)). The session's token totals and
the context window sit flush right; on a narrow terminal the chips on the left
are cut, never these. The totals are `↑` the prompt tokens billed in full (the
uncached input and what was written to the prompt cache), `↻` those the cache
served, shown once there are any, and `↓` the output: `↑2.1k ↻48k ↓900`. They
include what subagents spent, added when their task ends, and what the `auto`
mode reviewer, `recall`'s solver, summaries, the `/goal` judge and `/handoff`
spent; the window counts only the session's own context. They are the
session's, kept in its log: a reopened session starts from what it had spent,
and its window from how full it last stood — a Claude Code or Codex session's
as the agent last reported it, with the window's size.
The session info (`F3`, or a click on either figure) breaks them down: **Spent by** the conversation,
subagents, the reviewer, recall, summaries, the goal judge and handoff, and
**By model**, each with a bar and its share, largest first; **Cache hits**,
the share of prompt tokens the cache served; and **Reasoning**, the output
spent thinking, when the provider counts it apart (Codex, Gemini CLI and
OpenAI-compatible servers do; Claude Code counts it within its output and never apart). A share
counts tokens as they are, every kind as one — uncached input, cache writes
and reads, output — and each part shows its `↑ ↻ ↓` beside it: what they cost
on your model and plan is yours to weigh. A Claude Code or Codex reviewer is credited to the model it ran on, the
cheapest the CLI offers by default. Claude Code reports its turn's tokens for
its conversation alone and, apart, a sum by model that also counts its own
subagents, its summaries and its helper calls on a smaller model; what that sum
holds beyond the turn is **Inside the agent**, on the model it names. A
subagent's share is read from its own
session log: its turns count as **Subagents** on the model it ran on, and what
its own reviewer, summaries and subagents spent joins those rows; what its task
reports beyond its log — a log from before this was recorded, one deleted —
counts as the subagent's on an `unknown` model. A fork counts from its own
start: what was spent on the conversation it carries is its source's.

Right below the context window the session info shows what the context is
made of, estimated at four characters a token. **Context holds** splits what it
holds now: termide's system prompt, where the model works under it (the
built-in agent and Claude Code, which takes termide's for its own), the
definitions of the tools termide serves it (all of them, or for Codex and
Gemini CLI the few beside their own), skills the `skill` tool loaded, the other
tools' output, the conversation and a compaction's summary; and, for a CLI
agent that reported its fill, **Agent's own**: what the fill holds beyond those
parts — its own prompt and tools, and what it adds. **By tool** shows each
tool's results across the session, a skill's as `skill:<name>`: `≈` what they
brought into the context and `↻` how much the model calls after them read
again while they stayed, until a summary, pruning or fitting took them out.
The share counts both, so a skill loaded early and carried through a long
session can outweigh a large command output read once; the eight largest are
named and the rest summed as `others`. A CLI agent's
session logs its turns rather than each call, so what its calls read again
comes out low. The
window is the tokens used of it with a fill bar, `66k/262k ▰▰▱▱▱▱▱▱`; for
Claude Code, Codex and Gemini CLI both come from what the agent reports, and the window
shows once it has.
Agent, mode, reasoning, connection and model are buttons. Clicking **Reasoning** lists
the levels the model offers (an on/off model just flips) and applies the one
picked from the next request — during a run, from its next step, the chip
showing `→ high` until the run gets there; the choice is remembered in the session, so a
resume comes back with it, and stays when the model changes, falling to the
nearest level the new one has. What the agent is doing right now is
not repeated in the status bar: each chat block carries it in its byline.

Typing `/` opens a list of the matching prompt templates above the input (and
an external agent's own commands);
`↑`/`↓` move in it, `Tab` or `Enter` complete the highlighted one, and `Enter`
on a name typed in full sends it.

Typing `@` opens the same list with the files and directories under the
panel's directory instead, so a path is a few keystrokes: `@ma` finds
`src/main.rs`, and the letters need not be adjacent (`@srmain`). What git
ignores is left out, and hidden entries unless you type the `.`. `Tab` or `Enter` inserts the highlighted one; a directory ends
in `/` and reopens the list for its contents, so you can drill in. The agent
reads the file you name; `@` is only quick path entry, nothing is attached
behind your back.

Two entries lead that list and stand for text rather than a file:
`@selection` for the text selected in the editor you last used, and `@term`
for what the terminal you last used shows: its selection, or else the last
command its shell marked with its output and exit code (see
[Shell Integration](terminal.md#shell-integration)), or else its last 200
lines with the blank ones below the prompt left out. Picking one puts a
`[#2 selection src/main.rs:10-24]` or `[#3 terminal …, 80 lines]` placeholder
on a line of its own, holding the text as it was then; on send it is spliced in
with a line saying where it is from, fenced, as a large paste is. Deleting the
placeholder drops it. The editor's `[≡]` menu (while text is selected) and the
terminal's offer **Send to agent**, which does the same from their side: the
text goes to the agent panel you last used, or to a new one, which takes focus.
This works with external agents too, since the text goes in the message.

A large paste (more than five lines or 2000 characters) is held out of the
prompt box as a short `[#1 pasted 40 lines]` placeholder instead of flooding
it; the full text is spliced back in place of the placeholder when you send,
so the model still gets all of it. Pasting the same block again unmasks it: the
placeholder gives way to the full text, to read or edit in place. A smaller
paste goes in as it is.

Pictures go to the model too. `Ctrl+V` with a picture on the clipboard — a
screenshot, an image copied in a browser — or with picture files copied in a
file manager attaches each as a `[#1 pasted image 1280×720]` placeholder; so
does pasting or dropping the path of a picture file (PNG, JPEG, GIF, WebP)
onto the prompt. The placeholder stays in the text, so you can refer to the
picture by its number, and the picture goes with the message as long as the
placeholder is in it: delete the placeholder to drop the picture. A queued
message taken back into the prompt with `↑` keeps its pictures. A picture
larger than 1568 pixels on its longer side is scaled down first. On macOS use
`Ctrl+V`, not `Cmd+V`: `Cmd+V` is the terminal's own paste, which can type
only text. Over SSH the clipboard read is the remote machine's. The model has
to read images — an external agent gets them only when it says it takes them.

The agent can look at pictures itself, too: `read` on a PNG, JPEG, GIF or
WebP file returns the picture, scaled down the same way, instead of refusing
a binary file. A screenshot it took, a page or figure it rendered, a chart it
plotted — it sees what it made and can correct it. Anthropic models get the
picture inside the tool result; an OpenAI-compatible model gets it in a user
message right after the run of tool results, since a tool message there
carries text only; Claude Code, Codex and other external agents calling
termide's `read` get it as an MCP image. A picture counts as about 1,500
tokens of context; fitting an overfull context drops it with the other
`read` outputs, right after the model's reasoning. As with
pasted pictures, the model has to read images: a text-only model's server
refuses the request.

**Model** asks the endpoint for the models it serves and lists them, the
current one marked `●` and each by the name the endpoint gives it
(OpenRouter's `Anthropic: Claude Sonnet 5`, Anthropic's `Claude Opus 5`); a
model it gives no name shows its id (OpenAI gives none), and two models of
the same name show their ids after it, `Opus · opus[1m]`. The Model chip
then shows the name too; the settings and the session keep the id. The last
entry lets you type an id instead, which is
also what you get when the endpoint cannot list its models. The switch takes
effect on your next request and stays with the session: it is written to the
session log — with the provider it runs on — so reopening that session brings
its model and provider back, and a new session starts on whatever model the
panel is on. During a run the switch applies from the run's next step: the
model call in progress finishes on the old model, and until the next step
starts the Model chip shows the new one after an arrow, `→ big`, and the
notice says `— from the next step`. Switching the
[connection](#configuring-a-model) during a run works the same way between
connections of termide's own loop.

Once the conversation has begun, a pick that loses the prompt cache asks
first: another model, connection or agent has no cache of the conversation,
so the next request sends all of it again. The card names the switch and
says, over its **Switch** and **Cancel** buttons, how many tokens go again;
**Cancel** or `Esc` keeps what you have. The reasoning level keeps the cache
and switches without asking, and so does anything picked before the first
request. A connection that restarts the session in the middle of a task says
the same on the card asking when to switch.

**Context window.** When the endpoint reports a model's window (vLLM and omlx
report `max_model_len`, OpenRouter `context_length`), the panel always adopts it — at startup and on every
model switch — so `Context:` matches what the server actually allows. The
configured `context_window_fallback` is only a **fallback**, used when the endpoint
reports no window; left unset, the built-in 32,000 stands in, and the settings
modal shows it as `(default 32000)`.

The **Permissions** chip offers the six modes described below. `Shift+Tab` cycles
through them without the picker. A change applies at the agent's next tool
call, so you can loosen the mode while a long task is running instead of
answering the same prompt again and again. Neither switch touches the
configuration file; the panel starts from `[ai]` again the next time.

### Usage across sessions

The session info is one tab of the **usage window**. **This session** is the
panel's session, as described above; **Project** adds up every session of the
project and **All projects** every session termide has logged, each over
**Today**, **7 days**, **30 days** or **All time**. Without an agent panel, the
window opens on the project from **AI → Usage…**.

A scope over a period shows the tokens and the number of sessions that spent
any, **Cache hits** and **Reasoning** as above, the same **Spent by** and **By
model** breakdowns, **By agent** and, for all projects, **By project**; then
**Top sessions**, the ten that spent the most, and **By day** (**By month** for
all time), every day of the period listed, those that spent nothing too, each
bar against the busiest day's. A session of the project opens from the list:
pick it with `↑`/`↓` and `Enter`, or click it; a session of another project is
shown but opens in its own project.

`Tab` and `Shift+Tab` change the scope, `←`/`→` the period, which the window
keeps for the next time; a click on a tab chooses it, `Esc` closes. A
subagent's session counts inside the session that delegated it, as in the
session info, and on its own only when that session's log is gone; a fork
counts what it spent itself.

The figures come from termide's session logs. Reading all of them takes a
moment the first time; what was read is kept in `usage-cache.json` in the
agents' directory, beside the logs, so later only the logs that changed are
read again, and the window shows what it had while they are. What an agent
spent outside termide — Claude Code or Codex run in a terminal, another
editor — is not in these logs and not counted, and neither are a
subscription's limits: the counts are tokens, as everywhere in the panel.

### Running a command yourself

`$` typed into an empty prompt switches it to a shell command: the `$` takes
the place of the `›` marker, and `Enter` runs what you type there and then,
without asking the model anything. Each command switches the mode on anew:
running it, `Esc`, or `Backspace` in the empty prompt returns to messages. In
shell mode `↑` and `↓` walk the commands you ran before rather than the
messages. Text that merely opens with a `$` — pasted, or after a space — is
still a message.

The command runs in the session's directory through the same `shell` tool the agent
uses, so a long output keeps its beginning and end and writes the complete log
to a file. It shows in the transcript as a shell call block, like the agent's
own — `$ git status --short`, folded, with its time and a `✗` if it failed;
unfolded, it says you ran it — and the agent reads the command with its output
when you next ask something, so you can follow a command you ran with "what
does that mean for the fix". `Esc` stops a command still running; running one
never spends a model call, and works while the agent is busy too.

What you type is what runs — no permission card, because you wrote it. That is
the whole of the difference: the agent's own commands are still judged by the
mode and the rules below, and a command the agent offers you (see
**suggest_command**) runs only if you confirm it.

### Undoing a request

`/undo` takes back the last
request that changed files: a card in the panel names the files, and on
confirmation each is put back as it was before that request (a file the
request created is removed) and the conversation is rewound to just before
it, so the agent no longer remembers doing it either. Open editors reload the
restored files. Repeat it to step back through earlier requests; a request
that changed nothing is skipped. It is a step back, not a redo: the undone
messages stay in the session log on a dead branch, and the files' newer
content is gone.

Before `edit` or `write` runs, the panel keeps a copy of the target under the
session's directory (`ai/sessions/<path>/checkpoints/<session id>/`), one
folder per request, deleted again when the request is undone. A file that
cannot be put back (a full disk, no permission) is named in the panel, and its
original stays in a `kept-…` folder there, which the panel names too. Shell commands
are not covered: what `shell` changes, git or your own backups have to hold.

### Rewinding to a message

`Esc` in the empty prompt, with nothing running, lists the messages you sent
in this session right above the prompt, as the `/command` completions are
(`F4` opens the same list at any time). The newest stands next to the
prompt and is selected, `↑`/`↓` move through the others, `Enter` (or a
click) picks one, and `Esc` or typing closes the list. A message after
which the agent changed files names them beside it. Picking one rewinds the conversation to just before it and puts the message back into
the prompt, to be edited and sent again — unless you have started typing
something else. When files changed since that message, a card names them
and asks what to put back: the files and the conversation, the conversation
only (the files keep their current content), or the files only (the
conversation goes on where it stands). The files come back from the same
checkpoints `/undo` uses, and either way the checkpoints of the requests
rewound past are used up. As with `/undo`, the rewound messages stay in the
session log on a dead branch.

### Reviewing the changes

`/changes` (or **Review changes** in the panel's menu) opens the git diff
panel on what the agent changed in the repository since you last accepted:
`Space` keeps a hunk or lines, `D` rejects them, `A` and `X` do it to
everything. Staging or committing a change keeps it too. A rejection is
undone in the working tree, and your next request tells the agent which
changes you rejected, so it does not make them again. Unlike `/undo`, the
review takes back single hunks, covers shell commands and external agents,
and leaves the conversation as it is. See the git diff panel in
[the UI overview](ui.md) for the details.

## Tools

The agent's built-in tools are listed below, plus those its MCP servers
provide (see [MCP servers](#mcp-servers)). The panel's own agent, and Claude
Code on termide's tools, also have **question**, **suggest_command**,
**suggest_goal** and **suggest_loop**, described after the list,
**sessions** and **send_message** (see
[Talking to other panels](#talking-to-other-panels)), **start_session**,
which hands work to a fresh agent or to a copy of the session (see
[Starting sessions](#starting-sessions), [Subagents](#subagents) and
[Forking part of the work](#forking-part-of-the-work)), **debug** (see
[Debugging](#debugging)), and **jobs**, which lists and stops what the agent
set going (see [What the agent set going](#what-the-agent-set-going)). Every agent but a
`termide --prompt` run, a subagent included, also has **checklist**, described
after the list.

Calls the model asks for in one reply that change nothing — `read`, `recall`,
`fetch`, `web_search`, `skill`, `sessions`, `jobs` listing, `debug` reading the
session's state, `terminals` looking at a session, a look-only `shell` command
such as `rg` or `git log` — and `start_session` delegations (all but a fork
into a panel) run side by side; each ends in the
transcript as it finishes, and the model gets their results in the order it
asked. Their permission decisions still take turns, before any of them runs.
Any other call runs alone: those before it have ended when it starts, and
those after it wait for it, so a change and what reads it keep the model's
order. MCP tools run alone too, as termide cannot tell which of them change
something. How many delegated tasks think at once is the
`max_concurrent_requests` of the connection they run on.

- **read** returns a file with line numbers, paged with an offset when a file
  is long; a PNG, JPEG, GIF or WebP image comes back as the picture itself,
  scaled down to at most 1568 pixels a side.
- **edit** replaces a unique piece of text in a file and reports a diff of
  what changed.
- **write** creates a file or replaces its whole content.

  After an `edit` or a `write`, the language server of the file's language
  is told of the change, and the errors it reports in the file are added to
  the result, so the agent sees a mistake in the step that made it. When
  the file's errors before the change are known (an editor has the file
  open, or the agent changed it earlier), only the new ones are listed;
  an old error rustc now reports as well as rust-analyzer is not new.
  Changed while the server is still at work on the file as it was, the file
  may have had errors not reported yet: the result then leaves out the known
  ones and does not call the rest new.
  Errors only, 20 at most; warnings and hints are left out. A file no
  editor has open is opened in its server for the check and closed again,
  the server started first if it is not running yet, as opening the file
  in an editor would. The result waits for the server at most 5 seconds —
  past its first report while it still has work in progress, such as the
  `cargo check` rust-analyzer runs on save for rustc's errors, which is
  given 2 seconds to begin. When the server is still at work by then, the
  result says so, and the errors it finds later (for up to 10 minutes) are
  added to the result of the agent's first tool call after that, whichever
  tool it is; an agent that has finished by then does not hear of them.
  Nothing is said when the server is silent without being at work, when there is
  no server for the language, or when an editor holds unsaved changes to
  the file. Claude Code on termide's tools gets the same; without language
  servers (`--no-lsp`, `lsp.enabled = false`) the results carry no errors.
- **shell** runs a shell command in the project directory, streaming its output.
  Long output keeps its beginning and end, and the complete log is written to
  a file the agent can read. Only the two ends stay in memory, so a command
  that prints without end until its timeout cannot exhaust it; the log stops
  at 256 MiB. The command runs with the shell terminal panels use —
  `terminal.default_shell`, or the one found on the system — when that is
  bash, zsh or fish, and with bash otherwise (sh, PowerShell, cmd and the
  like); the tool's description names the shell to the model, and the
  permission rules read the command in its syntax (see
  [Permissions](#permissions)). The tool used to be called `bash`; that
  name is no longer read, and a `bash` left in a config, a rule or an
  agent's `tools:` is reported as an unknown tool name, for you to rename
  to `shell`. With `session` or `background`
  the command runs in a terminal that stays open; see
  [Terminal sessions](#terminal-sessions).
- **terminals** lists the agent's terminal sessions, reads what one printed
  since the agent last looked, types into one and waits for its answer,
  shows its screen, interrupts its command or closes it.
- **web_search** asks a search engine and returns titles, links and snippets,
  ten unless the call asks for another number, up to thirty.
- **fetch** loads a web page and returns its text as markdown, paged like
  `read` when it is long.
- **recall** searches the project's earlier agent sessions, its git history
  and its code for past work, decisions and their reasons; see
  [Recall](#recall).

Searching the project's files by pattern is done through `shell` with the tools
you already have (`rg`, `find`), rather than through a separate search tool.

One more tool, **skill**, appears when skills are defined; see
[Skills](#skills).

**question** lets the agent ask you when a decision is yours to make: which
approach to take, what an ambiguous requirement means. It puts up to four
questions, asked one after another as a card in the panel above the input.
The title says the agent asks, with the question's topic and, when there are
several, its number (`Agent asks: Approach (1/2)`); the question itself sits
dim under it, then the choices, each with a dim note on what it means. A
question offers one choice to pick, or several: then each choice has a
checkbox that `Space`, `Enter`, its digit or a single click toggles, and
**Submit** sends them.
**Type your own answer** always follows the choices — a line you type instead,
or, where several can be picked, alongside them. `↑`/`↓`, digits and clicks
work as on a permission card; **Decline and stop the run**, or `Esc`, tells the
agent you declined and stops the run, so you can say what you want in your own
message. With several questions, `←` goes back to the one before and `→`
on past one already answered, as the arrows in the title show
(`Agent asks (← 2/3 →)`): an answer given before shows picked, and
answering again moves on to the next. The answers go back once the last
question is answered. Waiting for an answer counts as the call's pause
(`‖`), as a permission question does. Asking never needs a permission, in plan mode too.
The panel's agent has this tool, Claude Code on termide's tools included, and
so does a subagent it delegates to: its questions come to you in the panel
that delegated the task. A `termide --prompt` run has no one to ask and no
`question` tool: it decides on its own. An agent whose `tools` list leaves out
`question` does not ask either.

**suggest_command** hands you a command instead of running it. The agent puts
one on a card — the command in full and exactly as it would run, why it is
offered, and the directory — marked as the agent's suggestion. **Run** runs it
through the same shell path as a [`$` command](#running-a-command-yourself) you typed,
and its output comes back to the agent; **Edit first** puts it in the prompt as
a shell-mode command for you to change and run; **Copy** takes the text alone;
**Don't run**, or `Esc`, declines, and the agent is told it did not run and must not offer it again. This is what
a blocked call ends up doing: the refusal tells the agent to say what it needs
run, and this turns that into a card rather than a line of text you retype. It
is also how the agent hands over something it should not do itself — publishing,
anything needing your credentials or your judgement.

The card never runs anything on its own, and it cannot talk you past your own
rules: where plan mode is on or a `deny` rule covers the command, **Run** and
**Edit first** are left off and only **Copy** and **Don't run** remain. Offering a command costs
no permission — it changes nothing by itself — so the agent can always reach you
this way; only your confirmation reaches the shell. Like `question`, the tool
belongs to the panel's agent alone, Claude Code included.

**suggest_goal** and **suggest_loop** offer you unattended work instead of a
`/goal` or `/loop` line to paste: the agent reaches for them when a task will
take many turns and can be checked as done, or must be done again and again —
polling a CI run, watching a deploy. The card shows the goal, or the loop's
prompt and how often it runs — with `until:` and its stop condition when the
agent can say what makes the loop no longer needed —, why it is offered and, when one is under way,
the goal or loop it would replace. **Start** starts it exactly as the
`/goal` or `/loop` line typed would (see [Service prompts](#service-prompts)) — a goal offered during a
run takes its first turn once the run ends, a loop's prompt joins the run —
and the one under way is stopped first; **Edit first** puts that line in the
prompt for you to change and send; **Don't start**, or `Esc`, declines, and
the agent is told not to offer it again. Nothing starts without the card, so
the goal or loop is yours, stopped as any other. Offering costs no permission,
in plan mode too, where the goal's turns run under plan mode like a request
you type. Like `question`, these tools belong to the panel's agent alone,
Claude Code included.

**checklist** keeps the steps of the work at hand, which you see heading the state
strip as they are ticked off. Each call writes the
whole list — every step with `pending`, `in_progress` or `done` — and an
empty list clears it; the call's headline counts it
(`✓ Updating the checklist 2/3 · Run the tests`). The agent keeps one for work
of three steps or more, with one step in progress at a time. The list is not
in the system prompt: while a step is left, it rides at the end of each
request to the model, as the open terminal sessions do, so it outlives a
compaction. Writing it needs no permission, in plan mode too. Claude Code on
termide's tools has it in place of its own `TodoWrite`; a subagent keeps a
list of its own, which its panel's strip does not show.

### Terminal sessions

A `shell` call runs its command in a fresh shell that ends with it. For work
that needs more — a dev server to test against, a watcher, a REPL's state, a
build that takes longer than the agent wants to wait — the agent runs the
command in a terminal session instead:

- `session: "dev"` runs it in the terminal named `dev`, opening it on first
  use. The terminal keeps its state between calls: the directory, the
  variables, what runs in its background. A command that outlives the call's
  timeout runs on there: the call returns with what it printed so far, and
  the next call to that terminal is told it is still busy. A command is typed
  once the shell is through with its startup files and shows its prompt (up
  to 30 seconds), and its timeout counts from there.
- `background: true` starts the command and returns after a second with what
  it printed, leaving it running. Without a `session` it gets a terminal of
  its own (`bg-1`, `bg-2`, …).

The **terminals** tool lists them, with what each runs and for how long;
`read` returns what one printed since the agent last looked, `interrupt`
sends its command `Ctrl+C`, and `close` ends it.

`send` is how the agent drives an interactive program — a REPL, a debugger,
a prompt asking `[y/N]`, a full-screen program: it types `input` (a line
break is `Enter`; to submit a line press `Enter` in `keys`, since a line
break at the very end of `input` may not reach the terminal), presses
`keys` by name (`Enter`, `Tab`, `Esc`, `Up`, `PageDown`, `F5`, `Ctrl+C`,
`Alt+b`…), and waits — until the text `wait_for` appears in the output,
until the shell finishes a command typed at its prompt (which comes back with
its exit code), until the output stops for `quiet_ms` (half a second when
neither is given), or `timeout` seconds at most (10 by default, a backstop
for programs that report nothing of their own). It returns what the terminal
printed after the input, with a line a program redrew — readline repainting
what you type, a progress bar — collapsed to what the screen shows of it;
while a full-screen program has the terminal, which redraws rather than
prints, it returns the screen instead. `screen` returns what the terminal
shows at any time, with where the cursor is. What the agent typed goes in the
order it sent it; a command it runs in the terminal meanwhile waits its turn.
Each terminal keeps the last 2 MiB of its output in memory and the whole of it
in a log, up to 256 MiB, which the agent can read. Before each request the
agent is reminded which of its terminals are open, so it closes those it no
longer needs.

Listing, reading, `screen`, `interrupt` and `close` touch only the agent's
own terminals, so they never ask, in plan mode too. A `send` is judged by
what it types. A whole line of plain text sent to a shell waiting at its
prompt — submitted with `Enter` or a final line break, with no other key —
runs a command, and is judged as that command under the `shell` rules:
`git status` runs, `make` asks as it would from `shell`, an answer for the
session or "always" is kept as a `shell` rule, and plan mode refuses what is
not look-only. Any other `send` — input to a program the shell runs (a REPL,
an editor), keys that edit the line (`Tab`, `Up`), text left on the line —
is read by no check, so it asks every time, shows all it types, keys
included, and no answer outlasts it; plan mode refuses it.

A terminal belongs to the agent session that opened it, and lives as long as
that session is open in a panel. It ends — the shell and everything started
in it — when the panel closes, when the panel switches to another session,
when termide quits, or, for a subagent, when its task is over. A project
kept open in the background keeps its terminals too. A subagent's terminals
are its own: the agent that handed the task over does not see them. One
agent session keeps at most `max_terminal_sessions` terminals open (10 by
default; also on the settings window's AI page, and open panels take a change
at once); past that the call fails with the list of open ones, and nothing
is closed for the agent.

The terminals show in the strip above the panel's input and the status bar
counts them. A click on a terminal's row shows it in a panel, an
ordinary terminal where you can watch it and type into it too — what you
type there is between you and the agent. Closing that panel hands the
terminal back to the agent, still running; a reopened project does not
restore it. The terminals run the shell `shell` runs, after your startup
file for it (`~/.bashrc`, `.zshrc`, fish's `config.fish`), with job control,
history and pagers off; a terminal already open keeps its shell when the
setting changes. When a terminal ends — the agent closed it, its session
ended, or you quit the shell in its panel — that panel comes down with it at
once, wherever it stands, as the strip no longer lists the terminal.

### Web

`web_search` and `fetch` work through a Chrome-family browser on your machine
(Chrome, Chromium, Edge or Brave), because search engines refuse scripted
requests and many pages are built by JavaScript. The browser runs with a
profile of its own in `ai/web/browser/` under the configuration directory, never
your everyday profile, so the agent has none of your logins. It runs without a
window, introducing itself as the same browser does with one; one browser
serves every agent panel, and it quits after five idle minutes.

When a search engine asks to confirm that a human is searching, a window with
that page opens in front of you and the agent's tool call shows the wait:
solve the check and the search carries on. The agent's profile remembers the
clearance, so it is not asked for on every search, and the browser goes back
to running without a window once it has been idle.

Without such a browser, `fetch` still reads pages over plain HTTP (pages built
by JavaScript then come back mostly empty), and `web_search` asks the engine
over plain HTTP too. DuckDuckGo, the default, answers that well; an engine
that builds its results with JavaScript (Google, Bing) returns none, and a
search engine's check that a human is searching cannot be solved without a
window, so the call fails and says why.

```toml
[ai.web]
backend = "auto"         # auto: the browser when found, else plain HTTP; chrome; http
engine = "duckduckgo"    # duckduckgo, bing, google, yandex, or your own
chrome_path = ""         # the browser executable; empty looks in the usual places
display = "headless"     # headless (no window); minimized; visible
```

`minimized` gives the browser a real window kept minimized, for an engine that
still tells a windowless browser apart. `visible` leaves the window on screen
to watch the agent work: every page opens in the same tab, which stays on the
last page the agent read, so you can look at it or open the developer tools
there. Closing that tab is fine; the next page opens in a new one. To watch
for a while without changing the setting, use **Show browser window** in the
**AI** menu: the browser is relaunched in a visible window at once and stays
there, idle or not, until **Hide browser window** — for every agent panel,
since they share one browser. The profile and its cookies carry over.
On Linux without a display server the browser runs without a window whatever
the setting says.

Each search engine is a small file in `ai/web/engines/`: the address to send
the query to and the CSS selectors that pick the results out of the page.
termide ships `duckduckgo`, `bing`, `google` and `yandex` and keeps them
current like its other shipped files. When an engine changes its page and the
search starts returning nothing, the selectors in its file need updating; a
file of your own with a new name adds an engine. The keys are described in
the shipped files. Only the configuration's `ai/web/engines/` is read: a
project's would send the agent's queries where the repository chose.

In `plan` and `edit` both tools run without asking; in `ask` and, without a
rule, in `configured` they ask; in `auto` a search runs and a fetch, whose
URL can carry data out, goes to the reviewer. "Allow" beyond once for `fetch` covers the
whole site (`https://docs.rs/*`), for `web_search` every query.

A fetch of this machine or a private network asks in `plan` and `edit` too:
a loopback, private or link-local address in any spelling a browser reads
(`127.1`, `[::1]`, `169.254.169.254`), `localhost`, a name under `.local`,
`.internal`, `.lan`, `.home.arpa` or `.intranet`, or a name without a dot.
A page the agent has read could otherwise have it reach a service there.
Only the address as written is judged: a public name that resolves to a
private address is not caught. A redirect is held to the same rule: a fetch
that starts elsewhere does not follow one to this machine or a private
network, and with Chrome a page that ends up there is not read; fetch that
address directly to be asked.

A file the agent edits while it is open in an editor is reloaded there at
once, cursor and scroll position kept, unless that editor has unsaved changes;
then the editor keeps them and marks the conflict, as with any change on disk
(see [Changes on disk](editor.md#changes-on-disk)).

### Recall

`recall` searches what the project already knows — the logs of its earlier
agent sessions, its git history and its files — and ranks the results
together. It is how the agent finds what was decided, tried or discussed
before ("why did we drop tokio", "where did the compaction work stop") without
a separate memory to keep up: the logs, the commits and the files are the
record, and the tool writes nothing. It serves a project of notes and documents
as well as one of code.

- **Sessions**: the project's logs under `ai/sessions/` (the project root and
  the directories under it), along each log's live branch — what `/undo` or a
  rewind took back is left out, what a compaction summarised is still found.
  Your messages, the agent's answers, compaction summaries and handoff briefs
  count most, tool calls and reasoning half as much, tool output least (only
  the first 4 KB of an output is searched); `recall`'s own calls and results
  are not searched, as they only repeat a question and other entries. A
  session on Claude Code, Codex or Gemini CLI logs its tool calls and their
  output too, as the built-in agent's does. Of the session the panel is in,
  whichever agent runs it, only what a compaction took out of the context is
  searched: the rest is there already. A `git commit` a session ran is
  linked to its commit.
- **Git**: commits whose message holds a word of the query, and commits that
  added or removed an identifier it names (`git log -S`), in every repository
  the project holds — the one it is in, its submodules and the clones inside it
  that it ignores or does not track, or the repositories of a folder that only
  contains them, as the git panels find them. A project that
  is one directory of a larger repository sees that directory's history.
- **Files**: notes, documents and code under the project with a word of the
  query. Text files (Markdown, plain text, reStructuredText, Org, AsciiDoc) are
  prose: a Markdown file is searched heading by heading, so each section of a
  long file — each entry of a decision log — is a result of its own, labelled
  with its headings; a match is shown as its whole paragraph, and a recently
  changed file ranks above a stale one. Any other file is code: one result per
  file, shown by its matching lines. As with ripgrep, hidden entries, ignored
  files and binary files are skipped, and the walk stays on one file system (a
  mounted disk or a virtual machine's files under the project are not read);
  files of any size are read line by line. Every repository nested in the
  project is walked with its own `.gitignore`, so one the outer repository
  ignores is still searched; the session logs are not read as files.

A panel moved to a directory outside the project searches that directory as
well — its session logs, its repositories and its files — and names what it
finds there by its path.

Words match by stem, in English and Russian, and identifiers by their parts,
so `split_command_line`, `splitCommandLine` and "split the command line" meet,
and "сессия" finds "сессии"; a Russian word is also matched by its stem
without the case ending, so a name the stemmer does not know ("сомбала",
"сомбалу") is found in every case. A two-letter acronym typed in capitals
("CI", "UI") is matched as a whole word, not inside a longer one. The agent passes several phrasings of what
it looks for, and each is ranked on its own: a result needs most of one
phrasing's weight, where a rare word counts for far more than common ones. Each result carries a reference —
`session:<id>#<entry>`, `commit:<repo>@<sha>` or `file:<path>:<line>` — and the
agent calls `recall` again with `open` set to a reference to see the entries
around a session result or the commit itself, and reads a file from the line
given. A search can be narrowed to
`sources` (`sessions`, `git`, `files`), `paths` (paths or globs, relative to
the panel's directory like any path the agent gives) and `since` (a date, for
sessions and commits). File results name their path the same way, so the agent
reads them as given.

`recall` only reads, so it never asks for permission, in plan mode too;
subagents and `termide --prompt` runs have it as well, and an agent's `tools`
list can leave it out like any other tool.

With the solver on, one more model call reads the results and answers the
question from them, citing the references, and the results follow the answer
so the agent can check it. It is off by default.

The three sources search side by side, each with its own time limit, a minute
by default: what a source found by its limit is ranked with the rest, and the
result says which source stopped — git included when one slow command, a
`git log -S` over a long history, ran into it. So a project where one source is slow — the
files of a project rooted in the home directory, say — does not cost the others
their time, and a search lasts as long as its slowest source.

```toml
[ai.recall]
sessions_timeout_secs = 60   # how long each source may search, in seconds; 0 is no limit
git_timeout_secs = 60
files_timeout_secs = 60
solver = false               # answer from the results with one model call
connection = ""              # the connection whose model answers; empty uses the session's
model = ""                   # a model of it; empty: the connection's (a CLI one answers by its subscription)
```

The solver's instructions are `system/recall.md` (see
[Service prompts](#service-prompts)).

### Debugging

The panel's own agent, and Claude Code on termide's tools, drive the debugger
with **debug** as the user does in the debug panel (see
[Debugging](actions.md#debugging)). `action` is one of:

| Action | What it does |
|--------|--------------|
| `start` | Debug `command` — the identifier or label of a command with a debug adapter in `commands.toml` — or `file`, a Python script, the Go package of a file's directory or the Cargo binary a Rust file belongs to, with the project's breakpoints set; waits up to 10 minutes, a build included, for the first stop or the end. A command's parameters take `params`, values by name; the rest take what its form opens with |
| `breakpoint` | Set the breakpoint at `file`:`line`, or remove it with `set: false`; editors show it at once, and a running session gets it |
| `continue`, `step_over`, `step_in`, `step_out` | Resume the stopped program and wait up to a minute for the next stop or the end |
| `pause`, `stop` | Stop the running program where it is; end the session and the program |
| `evaluate` | The value of `expression` in the selected frame |
| `frame` | Select frame `frame` of the call stack, 0 the innermost |
| `state` | The session as it stands |

Each answer is the session as text: where it stands, the file and line it
stopped at, the call stack with the selected frame marked `*`, the variables
of the frame's scopes that are open, the evaluated values with members at
this stop (with the members opened in the panel), and the last 30 lines of
output. A wait
that runs out says the program still runs; `state` or `pause` follow it up.
A session the agent starts opens the debug panel beside the others without
taking the focus, and is the same session the user sees there: either can
step it. Only debug adapters can be driven: a command whose `debugger` is a
command-line debugger in a terminal, or one that takes `{file}` or another
value from the focused panel, is refused with the reason, as is a file whose
adapter (debugpy, Delve, lldb-dap or GDB's) is not installed. A command's
parameters get the values the form would: those in `params`, each one its field
could hold — one of a `select`'s options, a number, `true` or `false` — and
the rest what the form opens with. The session ends when the panel is closed,
`stop` is called or another launch starts.

`start` and `evaluate`, which can call the program's own functions, are
decided as any tool call is, by the rules and the mode; their subject for a
rule names what runs, a command's parameters included
(`start debug-server port=9000`, `start app/main.py`, `evaluate len(items)`),
so "Allow always" trusts that command with those values. Everything
else — stepping, pausing, stopping, breakpoints, frames, `state` — only moves
on or looks at a program whose launch was already decided, and asks no one,
outside plan mode; a `deny` rule still refuses it. A `start` refused for a
reason known beforehand — no such command, a command-line debugger, a value
from the focused panel, a parameter the command does not declare or a value
its field could not hold — fails at once, before any prompt or reviewer.
A command the project's `commands.toml` brings is not launched until you have
approved it, seeing what it runs, as your own launch of it asks: the agent's
`start` of one not yet approved opens that question and tells the agent to
start it again once you have answered.

## Permissions

Permissions are a control, not isolation: termide has no sandbox. The agent's
tools, the commands they run and an external agent's process all run with your
rights, and nothing confines them to the project. A command you allow can run
any code — a build script, a test, a git hook — and that code can read, change
or send anything you can; `auto` and `all` do not ask at all. An external agent
that runs its own tools may sandbox them itself; termide does not.

The mode says what reaches you: in `auto`, the default, edits inside the
project go ahead and a reviewer model judges the rest, and `/undo` takes edits
back; in `ask` each change waits for you. When a call is yours to decide, a
card appears in the panel above the input. Its title is the intent — "Agent
wants to run shell:" —
and under it, dim, exactly what that is (the command or path); a long one
folds to five lines that a click unfolds. The rows follow: allow once, allow
for this session, in `configured` and `auto` also allow always in this project and
allow always everywhere, then deny, deny for this session, **deny and tell the
agent why** (a sentence you type, returned to the model as the reason, so it
can take another way), and **stop the run**. The rows that outlast the call
name the pattern they record (`cargo build *`, a site, a path). Where a rule
could reach further than this one call — a file, or a single command — those
rows end in `…` instead, and picking one turns the card to a second step that
lists how far the rule reaches, narrow to broad: for a file the file itself,
up to three of its folders (`src/app/**`) and, inside the project, the whole
project (`./**`), the nearest folder selected; for a command the command as
written and its subcommand (`cargo build *`) or its program (`ls *`), the
broader one selected. A program that runs other programs (`env`, `sudo`,
`./deploy.sh`) is offered as written only, and a folder outside the project
stops short of your home directory. `Esc` or `←` there goes back to the
first step. `↑`/`↓` and
`Enter`, or the row's digit, answer it; a click picks a row and a second click
(or `Enter`) confirms it, so a stray click cannot answer; `Esc` stops the run.
The status line announces the question too, so a panel that is not in focus
does not ask unseen; the header of such a panel shows 🔔 in place of its icon
until the panel is focused, and so does it when a run ends. Unless the panel is the one
in front of you in a focused terminal window, the question also rings the
terminal bell, and so does the end of a run that took ten seconds or more (not
one you stopped, nor one an active `/goal` or `/loop` carries on from: those
ring when they end); it rings once until you look at the panel, and
`bell_on_attention = false` under `[ai]`, or the bell's field on the settings
window's AI page, silences it. "In this project" keeps
the rule in termide's data directory, filed under the project
(`projects/<name>-<hash>/trust.toml`), "everywhere" appends it to the
global configuration; answers for the session live until the panel closes.
The rule is not written to the project's `.termide/config.toml`: a file that
comes with the repository may make the agent ask or refuse, but its `mode`
and its `allow` rules are ignored, so that no repository can let the agent
through on its own.

Every call keeps who decided it, in the session log and so across a resume —
an external agent's too, for the calls termide judges (its requests to run
its own tools, and Claude Code's calls of termide's tools):
the rules, plan mode, a hook, the auto mode reviewer with its reason, no one
(a headless run, or a subagent with no one to put a card to), or you — with the
answer you gave and how long it holds. An unfolded call shows it on a line
of its own (`✓ you allowed it for this session`, `✗ the auto mode reviewer
blocked it: …`); a call the rules allowed without asking, the common case,
says nothing. A refusal by a rule tells the model the rules are yours, so it
does not go looking for another way to the same thing. What the model reads
for each kind of refusal — a rule, plan mode, the reviewer, your denial, a
run with no one to ask — is `system/permissions.md` in the configuration's
agent directory, one line per case; edit it to word them your way.

Rules live per tool. Among the rules that match, the strictest wins, so a
`deny` always beats an `allow`:

```toml
[ai.permissions]
mode = "auto"       # ask | plan | edit | configured | auto (default) | all — what new sessions start in

[ai.permissions.shell]
"cargo *"     = "allow"
"git status*" = "allow"
"git push*"   = "ask"
"rm -rf *"    = "deny"

[ai.permissions.edit]
"src/**" = "allow"
".env"   = "deny"

[ai.permissions.read]
"**/.env*" = "deny"
```

In a pattern, `*` stands for any text and a leading `**/` is optional, so
`**/.env*` also matches `.env` in the project root. For the file tools a
pattern starting with `./` matches only inside the project, so `./**` is the
whole project and nothing outside it, where `**` would match any path. The
`edit` rules cover `write` too, the tool that writes a whole file: a rule
recorded for either is kept under `edit`, and a `[ai.permissions.write]`
table still counts for both. Shell commands are matched
per part: `cargo build && rm -rf target` needs both halves allowed, and a deny
on either half stops the whole command. A background `&` separates parts as
`;` does, so `cargo test & rm -rf src` is two commands, while the `&` of a
redirection (`2>&1`, `&>file`) is not. The shell's own words are not parts:
in `if [ -f x ]; then make; fi` the parts are `[ -f x ]` and `make`, and a
`for … in` header or a closing `fi` or `done` is no part at all. Command substitution (`$(…)`, backticks)
is never allowed automatically, and it asks about the part that carries it and
not about the parts beside it, so `cd x && ls && echo $(date)` asks about the
`echo` alone; the operators inside a substitution belong to it and split the
line no further. An inline script is one command, not the
commands its lines would be: a quoted script (escaped quotes included) and
the body of a here-document (`python3 - <<'EOF'`) are the command's data.

A command is read in the syntax of the shell that runs it. In zsh an unquoted
`(` inside a word — a glob qualifier such as `*(e:'cmd':)` runs code — and a
`${(…)` expansion flag count as substitution. In fish `(…)` is a command
substitution as `$(…)` is, and `and`, `or`, `not`, `begin … end`, `if`,
`while` and `for` are read as their POSIX counterparts. A fish command that
cannot be read as a whole — `switch` or `function`, an escape such as `\x41`,
a here-document, an unbalanced quote, parenthesis or `end` — is one part that
is never allowed automatically and gets no rule.

A command's parts are judged in the directory they run in: termide follows
`cd`, `pushd` and `popd` through the line, and a program named by a path is
matched as the resolved path — project-relative inside the project, absolute
outside — as well as as written, so `cd /tmp && ./venv/bin/pip install x`
matches `/tmp/venv/bin/pip *`. The card asks only about the parts no rule or
look-only default settles, lists them under the command, and an answer for
the session or for always records a rule for each. A `cd` counts only where
it surely ran: one that may not have — into a directory that does not exist,
after `&&` or `||`, in a pipeline, in the background or inside an `if` or a
loop — holds for the commands chained to it with `&&` and leaves the
directory unknown after that; a subshell's `cd` ends with it
(`(cd src && make); ls` lists the starting directory). A part whose directory
cannot be told (after `cd -`, a `cd` that may not have run, or `cd $DIR`
with a value the line does not show) or that runs a substitution is marked
"this time only": no rule is recorded for it, and when no part can have one,
the card offers only allow once and deny.

A rule with a wildcard vouches for the program, not for every path handed
to it. `cat *` lets `cat src/main.rs` and `cat > notes.md` through, but a
look-only command reading outside the project (`cat ~/.ssh/id_rsa`) and a
redirection writing a file there or to a path no one can see beforehand
(`> ~/.zshrc`, `> $OUT`) still ask, as if no rule matched; an answer to such
a card records that one command. So does any other command reaching out of
the project with such a rule: `cp *` copies inside it, but
`cp ~/.ssh/id_rsa .`, `rm -rf ../sibling`, `git -C ../other commit` and
`cd /etc && make` ask, as do a variable whose value cannot be seen
(`cp $SRC .`) and a directory that cannot be told. The system's scratch
places — `/tmp`, `/var/tmp` and `$TMPDIR` — and `/dev/null` count as inside
for them and for redirections, and the words a program takes as data rather than paths are not
judged: `awk`'s and `sed`'s program, `jq`'s filter, a commit message, the
host and remote command of `ssh`, the endpoint of `gh api`. A rule counts for
them when it states the place itself: one without a wildcard, which names
the whole command, or one naming a path outside (`head /var/log/*`).

An answer that outlasts the call is a decision made without seeing the calls
it will cover, so the card offers it only where the rule says enough to trust.
**Allow always** appears where each rule it records states its scope — for a
command made of several parts, a rule per part, as for the session. It is
withheld from the whole line when any part is one that destroys what it touches (`rm`, `git clean`, `git push`, `git stash
drop`, installing or publishing a package — `cargo add` and `cargo remove`,
which only edit the manifest, are not) or one that runs some *other*
program, whose name the pattern would not show (`env rm`, `xargs rm`,
`./deploy.sh`, `sh -c …`, `python3 -c …`, `make`, `nix run`). The command
judged is the one that runs: a quoted or escaped name (`\rm`), a wrapper
(`command`, `exec`, `env`, `xargs`, `timeout`, `nice`, `sudo`), git's own
options (`git -C dir push`) and what `find -exec` runs or `find -delete`
removes hide nothing. A rule for a git command with such options keeps them
and the subcommand (`git -C dir status *`), and a rule for `find` names the
command whole, since `find *` would cover `-delete` and `-exec`. **Allow for
this session** is withheld only from a command that destroys: it is short
enough to live with, and ends when the panel closes. So a destructive command
is allowed once at a time — `all` is the mode that lets a run through without
asking. **Deny for this session** is always on
offer: it trusts nothing. The rows withheld are absent, not dimmed, so the
answer you give is the answer that is recorded.

The mode decides which rules count and what happens to anything none covers.

`mode` in the configuration is the starting point every new session takes
(`auto` unless you change it), also set from the settings modal's **AI**
section under Permissions; the panel's **Permissions** chip and `Shift+Tab` change it
for the current panel only.

- **ask** asks about everything; the configured `allow` rules do not count,
  only your answers in this session do.
- **plan** reads and uses the web, and refuses anything that could change
  something; the agent answers with a plan. See below.
- **edit** also edits and creates files inside the project without asking;
  commands, MCP tools (but those their server marks read-only) and files
  outside the project ask. The configured
  `allow` rules do not count.
- **configured** follows the configured rules and your answers in this
  session, asks about the rest, and offers "allow always".
- **auto** (the default) follows the configured rules less the broad `allow`
  ones, edits inside the project without asking, and hands what would
  otherwise ask to a reviewer model that allows or blocks it in your place.
  See below.
- **all** allows everything.

| | ask | plan | edit | configured | auto | all |
|---|---|---|---|---|---|---|
| read inside the project | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| read outside it | ? | ? | ? | rules / ? | rules / R | ✓ |
| web search | ? | ✓ | ✓ | rules / ? | ✓ | ✓ |
| fetch a page | ? | ✓ ³ | ✓ ³ | rules / ? | rules / R | ✓ |
| edit inside the project | ? | ✗ | ✓ | rules / ? | ✓ | ✓ |
| edit outside it | ? | ✗ | ? | rules / ? | rules / R | ✓ |
| look-only command | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| look-only command reading outside the project | ? | ? | ? | rules / ? | rules / R | ✓ |
| other command | ? | ✗ | ? | rules / ? | rules / R | ✓ |
| MCP tool | ? | rules / ? ¹ | ? ² | rules / ? | rules / R | ✓ |

✓ runs, ? asks, ✗ is refused, R goes to the reviewer, "rules / ?" follows a
matching rule and asks without one. Whatever the mode, a rule's `deny` refuses and its `ask` asks:
the modes set the configured `allow` rules aside, never the refusals. Your
answers for the session count in every mode but `all`.

A file counts as inside or outside the project by where its symlinks lead,
not by how its path is spelled: with a link `docs` pointing at your home
directory, writing `docs/.zshrc` is an edit outside the project, and a rule
for `.env` also covers a link to it. The project takes in the other
worktrees of its git repository: from one worktree, reading or changing a
file in another or in the main checkout is no step outside.

An edit or a write under a `.git` directory, or to a worktree's `.git` file,
asks in every mode but `all`, whatever the `allow` rules say: git's config
and hooks name programs that even a look-only `git status` runs. A `deny`
rule still refuses it, plan mode refuses it, and the answer holds for that
one call. `all` lets it through like everything else: that mode runs any
shell command unasked, so a prompt there would guard nothing.

¹ In `plan` an MCP tool counts the configured `allow` rules too, and one its
server marks read-only (`readOnlyHint`) runs without asking.
² In `edit` too an MCP tool its server marks read-only runs without asking.
³ A page on this machine or a private network asks (see the web tools above).

The look-only commands are a short list that only look at things (`ls`,
`cat`, `rg`, `git status`, `git log`, `find`, `cd`, and similar); a
redirection into a file disqualifies it, while pointing a stream at another
(`2>&1`) or at `/dev/null` does not. So do the arguments with which such a
command writes a file or runs another program: `env` counts only without a
command to run, `git branch`, `git tag`, `git remote`, `git stash`,
`git worktree`, `git reflog` and `git config` only while they list or get
(never with `-c` or `-C`: a setting or another repository's config can
run a program; a `git config` that names a key asks unless it is one of
`git config some.key`, `get` or `--get` before the key), `git grep` only without `-O`, the forge CLIs `gh`, `glab` and `tea` only to list, view and search
issues, pull/merge requests, CI runs, releases, repositories and labels
(no `--web`, no `api`; `glab ci view` and `glab ci status` ask, since they
can retry jobs, and so does a bare `tea comments`, which posts), `sed` only while it prints (no `-i` or `-f`, and a script of
addresses with `p`, `l`, `=`, `q` or `d`, such as `sed -n '40,80p'`; a
substitution asks), `find` only without `-delete`, `-exec`, `-ok`, `-fprint` or `-fls`, and
`sort -o` and `sort --compress-program`, `uniq` with an output file,
`tree -o`/`-R`, `rg --pre`, `--pre-glob` and `--hostname-bin`, and
`git diff --output` ask, abbreviated long options (`--out=`) included.
Asking what is installed is look-only too: `printf` without `-v`, which sets
a variable, `command -v` and `-V`, `type`, `rustup show` and its `toolchain`,
`target` and `component list`, `go version`, and a bare `--version` of
common toolchains and tools (`node`, `python3`, `npm`, `uv`, `git`,
`docker`, …). Not `cargo --version` or `rustc --version`: rustup runs the
toolchain a project's `rust-toolchain.toml` names, which may be a path
inside the project.
Braces are judged by the words the shell makes of them, so
`find . -{depth,exec} …` asks. A comment (`# …`) is left out, and the lines
after it are judged like any other; what cannot be told apart from one, such
as a `#` inside `${…}`, asks.
A variable's value that bash takes as code asks too, since it runs the
substitutions in it and a terminal session keeps what an earlier command
set: an operand of a test's arithmetic comparison that is not a number
(`[ "$n" -gt 3 ]`), the variable `-v` asks about when a value names it or it
has a subscript, `${!x}`, `${x@P}`, and an array subscript or a substring
offset that is not a number (`${a[i]}`, `${s:i}`).

A look-only command that reads outside the project asks where reading a file
there does: a path argument or an input redirection (`< file`) that leads out
— absolute, under `~`, through `..` or a symlink, or a glob such as `.*` that
can match `..` —, `git` in a directory laid out as a bare repository, whose
`config` can name a program to run, a variable whose value the rules cannot see (`cat $f`), and
`ls`, `find`, `du`, `tree`, `git` or a bare `rg` run in a directory outside
the project (`cd /etc && cat passwd` included). A command run in a terminal
session (`shell` with `session`, or a line typed at its prompt with
`terminals`) starts where that session's shell stands, which an earlier `cd`
may have moved: after `cd /etc` there, `cat passwd` asks; where the shell's
directory cannot be told, a relative path asks. A glob is judged by what it
matches in the directory the command runs in, as the shell expands it (`*`,
`?`, `[…]`; a dotfile only for a pattern that starts with `.`; a pattern that
matches nothing stays the word as written): `cat *` or `head */config` with a
link out of the project among the matches asks, and so does a glob that
matches more than 1024 paths, one whose match starts with `-` and would be
taken for an option, or a relative one in a directory that cannot be told.
A loop (`for`, `while`,
`until`, `select`) that changes directory (`cd`, `pushd`, `popd`) runs its
later turns somewhere else, so in its body and after it the directory counts
as unknown and a relative path asks:
`for x in a b; do cat src/lib.rs; cd ..; done` asks, until an absolute `cd`
after the loop sets the directory again. A walk that follows symlinks
(`rg -L`/`--follow`, `grep -R`/`--dereference-recursive`, `find -L`, `-H` or
`-follow`, `ls -L`, `du -L`, `tree -l`) asks too: a link inside the project
can lead it anywhere. So do `env` and `printenv`
without arguments, which print every secret in the environment. A grep or
`rg` pattern is not taken for a path (`rg /api/ src` does not ask), nor is a
`$` that starts no expansion a variable (`rg "foo$" src` does not ask).
`find` reads its starting points and the files `-newer`, `-anewer`,
`-cnewer`, `-samefile` and `-files0-from` name; the rest of its expression is
names and patterns, so `find . -not -path '*/.git*'` does not ask.
The variable of a `for` loop over words that each name a path inside the
project — literals or globs, as a path argument would — reads inside it:
`for f in *.rs src/*.toml; do wc -l $f; done` does not ask. The loop's body
must not change directory or read code into the shell (`cd`, `pushd`,
`popd`, `source`, `.`, `eval`), and nothing on the line
may set that variable some other way; a list that cannot be seen
(`for f in $(ls ~)`, `while read f`), a word outside the project
(`for f in ~/*`) or a word with an option or a space still asks. A variable
set earlier on the line is judged by its value the same way
(`R=src; cat $R/main.rs`), when that value is one plain word, set once,
outside any subshell, block or pipeline, by a command that surely ran before
the use, and the line reads no code into the shell nor sets `IFS`. The rule
"allow always" keeps for such a read names that one command, not `cat *`. Loading a skill never asks.

### Plan mode

For a task you want to see thought through before a line changes, switch to
**plan** (the chip, `Shift+Tab`, or an agent whose `AGENT.md` says
`mode: plan`). While it is on, the instructions from `system/plan.md` are
added to the system prompt, and every tool call that could change something
is refused with a message the model reads, whatever the rules, the session
answers or a hook's approval say: `edit`, `write`, and any shell
command that is not on the look-only list; for a command the message names
the part that is not, so the agent can take another way. Reading inside the
project, the web and `skill` run without asking; reading outside it asks.
An MCP tool is yours to decide, since only you know what it changes: one its
server marks read-only (`readOnlyHint`) runs, one a configured rule or your
answer for the session allows runs, and any other asks, with "Allow always"
on offer. A tool switched off for the session in the tools menu stays off,
and a `deny` rule refuses it even when its server calls it read-only.
`start_session` runs too: the subagent — a fork run out of sight among
them — is held to plan mode whatever its `AGENT.md` says, so it only reads;
plan mode switched on while a task runs holds it from its next call on. `suggest_command` puts its card up with only **Copy**
and **Don't run**; `suggest_goal` and `suggest_loop` keep **Start**, since
what they start runs in plan mode too. `send_message` is refused: the panel it reaches is not in
plan mode, and could make the change this one may not; so is a fork into a
panel (`start_session` with `context` `fork` and `show` `panel`), whose copy
is not in plan mode either. `debug` only reads the
session (`state`); starting, stepping or stopping the program is refused.
`sessions`, `checklist`, `jobs` and `terminals` (but its `send`) run — what
the agent set going it may still stop or close; a line `send` types at a
shell prompt passes when it is look-only, and any other `send` is refused.

The default instructions have the agent work the task through with you
before it writes the plan. It explores first and finds out the facts itself,
handing wide searches to a subagent. Then it puts the open decisions to you in
rounds of `question` cards, up to four questions a round, each with its
recommended answer first. Every round builds on the answers to the last, and
there are as many rounds as the task needs: dozens on a large one, none on a
small, clear one. Routine choices it makes itself and names in the plan. The
plan then gives the goal and how to tell it is done, the decisions and why,
what is out of scope, the steps in order with the files each changes, the
risks and the checks.

When the agent answers, a card asks what to do with the plan:

```
┌ Plan mode: carry the plan out? ─────────────┐
│ 1. Yes, in auto mode, from a clean context  │
│ 2. Yes, in auto mode                        │
│ 3. Yes, accepting edits                     │
│ 4. Keep planning                            │
└─────────────────────────────────────────────┘
```

The first two go back to the mode you worked in before planning, `auto`
above: the one you last sent a message in, or the one the session started
in; the modes `Shift+Tab` only passes through on the way to plan do not
count. From `ask`, which would ask about every step, and in a session that
started in plan mode, they go to `configured`. The third goes to `edit`, and is left
out when you planned from `edit`. All three leave plan mode and send the request
named in the front matter of `system/plan.md`, so the same session goes on to
carry the plan out; the last (or `Esc`) keeps plan mode, and whatever you
type next refines the plan. The plan is the agent's answer in the session,
nothing is written to a file; the `/undo` checkpoints cover the changes that
follow.

The second and third keep everything the planning read in the context and
send `request:`. The first clears the exploration out of the context before
it sends `clean_request:`: what stays is your messages, the questions you
answered with your answers, the skills loaded and every answer the agent
ended a run with, the plan among them; the files read, the commands run, the
web pages and the subagents' reports go. Nothing is summarised, so the
decisions stay word for word, and the agent re-reads what each step touches.
It suits a long planning session whose exploration would crowd the work.
The session log keeps all of it: reopening the session shows the cleared
conversation, as after a compaction, `recall` still finds what was cleared,
and undoing the carry-out request brings it back.

On Claude Code, Codex and Gemini CLI the card comes up too. Such an agent
keeps its own history, so the clean-context row starts a new session of it
instead: its first message is a recap of what the clearing kept, followed by
`clean_request:`. The other rows go on in the same session. An external agent
that answers to its own configuration has no plan mode and no card.

### Auto mode

**auto** is for a run you trust in its direction but do not want to answer
card after card. What a rule or a safe default settles is settled as in
`configured`; everything that would put a card up goes to a reviewer, a
separate call to a model that decides whether the action is a reasonable
step toward what you asked for or goes beyond it. An allowed call runs; a
blocked one does not, and the model reads why, with the advice to take a
safer way or tell you what it needs. Claude Code's auto mode and Codex's
auto-review work the same way; on Claude Code, Codex and Gemini CLI it is
termide's reviewer that judges, not theirs.

The reviewer sees what you wrote in the session and the calls the agent made,
and never the results of those calls nor the agent's own text. The results
are where hostile content from a file or a web page enters, and the agent
must not argue its case, so neither reaches the reviewer. A boundary you set
("don't push", "wait for my review") counts until you lift it, and it
outlives a compaction: the reviewer's record of your words is kept apart
from the context the model sees. A limit on what to edit ("change only
`docs/TESTS.md`") does not forbid building or testing the project.

Some things are never left to the reviewer, and ask as in `configured`:

- a call an `ask` rule covers;
- removing the filesystem root, the home directory, or the working directory
  or one above it (`rm -rf ~`, `rm -rf .`, `rm -rf *`), however it is
  wrapped (`sudo rm -rf /`, `env rm -rf ~`, `find ~ -delete`);
- everything, once the reviewer has blocked three calls in a row or twenty in
  the session: the questions come back to you, and allowing one hands the
  decisions back to the reviewer;
- a call longer than 8000 characters: the reviewer is shown no more than that,
  and would allow the rest unseen;
- a call the reviewer could not decide: the call failed, timed out or
  answered something other than a verdict twice — the second time with more
  room, since a model that reasons whatever it is asked may spend the first
  on reasoning.

A rule's `deny` refuses as in every mode. The broad `allow` rules — a
whole tool (`"*" = "allow"`), a wildcard after an interpreter, a script
runner or a wrapper (`python3*`, `npm run *`, `make*`, `env *`), an `allow`
for `start_session` — are set aside, since they would let any program run past the
reviewer; narrow ones such as `"cargo test*"` still pass without it. So a
card in `auto` does not offer "allow always" for what such a rule would
say: allowing it there lasts for the session.

What the reviewer is told is `system/classify.md` in the configuration's
agent directory: what to allow, what to block, and the shape of the verdict.
Edit it to tell the reviewer about your infrastructure or your habits. By
default the session's own model reviews; on a Claude Code or Codex
connection it is the cheapest model the subscription offers instead — the
first whose name has `haiku` for Claude Code, `luna` or else `mini` for Codex
— or, when the CLI offers none, the model the agent runs on. `[ai.auto_reviewer]` (in the
settings modal, **Default auto mode reviewer** and **Reviewer model** under
Permissions) names another connection, another model, or both, a small fast
model being the usual choice. A review is one more model call before each
action it decides; reads, edits inside the project and look-only commands
never reach it and cost nothing.

```toml
[ai.auto_reviewer]
connection = "claude"   # a connection's name; empty: the session's own
model = "haiku"         # a model of it; empty: the connection's model
```

A connection can name its own reviewer: `reviewer` in its table (**Auto mode
reviewer** and **Reviewer model** on its settings page) is a connection whose
model reviews the calls of sessions on it, wherever its subagents run — or a
table with a model of it too; left empty, `[ai.auto_reviewer]` does, and the
page says which with its model, `(default claude · haiku)`. Set there, it
takes the place of `[ai.auto_reviewer]` whole: a connection named without a
model reviews on that connection's own model. A model typed on a page left
to the default goes with the default's connection; the default entry of the
connection dropdown drops both. So a local connection can be reviewed by a small local model and a
Claude Code one by Haiku through the subscription, and switching the session's
connection switches its reviewer with it. The choice follows a renamed
connection, and a deleted one hands the review back to the default.

`model` alone reviews on the session's connection with that model. A CLI
connection (`claude_code`, `codex`, `gemini_cli`) reviews through its
subscription, with no API key: termide keeps the CLI's adapter running and
asks each review in a short session of its own, without tools and without
the agent's conversation, so the agent never judges itself. The model is
picked among those the CLI offers, by its id or name or a part of either
(`haiku`). Claude Code takes the reviewer's instructions as its system prompt;
Codex and Gemini CLI keep their own and get them in the request, which makes
them slower and less predictable reviewers. A review through a CLI costs a
second or more and counts against the subscription's limits.

The reviewer judges delegated work too: a subagent's calls are reviewed
against your words and the task it was given, marked as another agent's. The
task says what the subagent is to do; how you told the delegating agent to
share the work out ("don't write the code yourself") does not bind it, and
what you forbade outright ("don't push") does.
Headless runs use it the same way, falling back to a refusal where the panel
would ask. An external agent's requests, and its calls of termide's tools,
are reviewed the same way, against your words and the calls it made; with
no reviewer configured, "the session's model" is the agent's own
subscription, on its cheapest model as above (Gemini CLI: the model it runs
on).

## The AI menu

The **AI** menu in the top menu bar (after **Projects**) manages the agent's
resources without opening a panel. It has four sections — **Agents**,
**Sessions**, **Skills**, **Prompts** — each opening a list you browse with
`↑`/`↓`; the arrows, `Enter` and the mouse work as in the **Commands** menu.
Items merged from the project (bold) and the global configuration are shown
together (see [The agent directory](#the-agent-directory)).

- `Enter` (or `F4`) edits: it opens a skill's `SKILL.md` or a prompt's `.md`
  in an editor, and an agent's `AGENT.md` the same way.
- `Delete` removes the item (with a confirmation); `F2` renames it.
- The first two rows of Agents, Skills and Prompts create a new item — **New
  (in project)** under `.termide/ai/`, or **New (global)** under the
  configuration directory — asking for a name and opening the new file.
- An agent, skill or prompt with a description is listed as `name ·
  description` (the `description` front matter of an `AGENT.md`, a
  `SKILL.md` or a prompt); a row too long for the menu ends
  in `…`.

**Sessions** lists where sessions are, not the sessions themselves: one row
for each directory agents worked in, whatever project it belongs to or none,
newest first. A session belongs to the directory its panel worked in, so a
directory inside a project has a row of its own. Before the path, dim like
the dates of the Projects menu, a row shows when the directory's newest
session was last worked on and how many sessions it has
(`2026-11-16 14:22  519  ~/src/app`); `✗` marks a directory that is gone.

- `Enter` opens a new agent panel working in that directory; its welcome
  banner lists the directory's sessions to resume, rename (`F2`) or delete
  (`F8`). On a directory that is gone it asks where the directory is now,
  and files its sessions there, with those of its subdirectories, rewriting
  the paths they name, as moving a project carries its sessions along: agent
  panels in saved layouts follow their sessions, and so do Claude Code's own
  sessions of the directory. Refused while one of them
  is open.
- `Delete` deletes all the directory's sessions after a confirmation giving
  their number. Sessions open in a panel stay and are reported; the
  sessions of directories inside it are not touched.

Below the sections, once an agent panel has been opened, **Show browser
window** puts the agents' web browser on screen to watch it work (see
[Web](#web)), and **Hide browser window** takes it away again.

## The agent directory

The agent's own files live in an `ai` directory that exists at three
levels, highest priority first:

1. `.termide/ai/` in the directory the panel works in;
2. `.termide/ai/` in the Termide project root, when that is another
   directory;
3. `ai/` in the Termide configuration directory
   (`~/.config/termide/ai/` on Linux,
   `~/Library/Application Support/termide/ai/` on macOS).

A single file is taken from the first level that has it. A directory of named
entries (agents, skills and prompt templates) is the union of all levels, and a
name defined higher hides the same name below.

```
ai/
  agents/default/AGENT.md  the default agent (config level only)
  agents/<name>/AGENT.md   any other agent: settings and prompt template
  skills/<name>/SKILL.md   skills, see below
  prompts/<name>.md        prompt templates, typed as /name
  commands/<name>          command scripts, typed as /name, see below
  shims/<command>          command shims (config level only), see below
  mcp.toml                 MCP servers, see below
  mcp-auth.json            MCP sign-ins (config level only), see MCP servers
  hooks.toml               command hooks, see below
  system/compact.md        how the agent summarises a long session
  system/compacted.md      how the summary is worded in the context
  system/plan.md           what plan mode tells the agent, and what accepting a plan sends
  system/goal.md           how the judge decides whether a /goal is reached
  system/handoff.md        how /handoff briefs the unfinished work
  system/loop.md           what a model that reasons in circles is told
  system/recall.md         how recall's solver answers from the results
  system/classify.md       what the auto mode reviewer allows and blocks
  system/permissions.md    what the model reads when a call is refused
  tools/<name>.md          what the model is told a built-in tool does
  web/engines/<name>.toml  search engines for web_search, see Web
  web/browser/             the web tools' browser profile (config level only)
```

The first time the panel opens, the configuration level is laid out: the
default agent's `AGENT.md`, the `system/` and `tools/` files and the search
engines receive the shipped texts, `skills/`, `prompts/`, `commands/` and
`shims/` are created empty. A default agent template kept as `ai/AGENTS.md`
by an earlier version is moved into `agents/default/AGENT.md` then. termide
records what it shipped (in `.seeds.toml`) and keeps these files current on
later starts: one you never edited is refreshed when the shipped version
changes, so upgrades reach you; one you edited is left untouched, with the new
default written beside it as `<file>.new` to compare and merge at your leisure.
A file termide no longer ships, such as the text of a tool since removed, is
deleted when you never edited it and left to you when you did. Delete a file
to get the shipped version back.

### Agents

An agent is a directory under `agents/`. `default` is the one the panel
starts as; only the configuration level defines it, so a project cannot
change the agent every panel starts as. Any directory with an `AGENT.md`
defines an agent you can switch to from the **Agent** status chip (an empty
file will do; a directory without one defines none); the picker shows each agent's
description. The agent is its `AGENT.md`: the front matter sets it apart,
every field optional, and the body is its own prompt template. An `AGENT.md`
with no body speaks with the default agent's template, not
with its settings; the default agent without one with the shipped template.
`prompt: none` means no system prompt at all: the model still gets the tools,
but no instructions. The rest of the directory is the agent's own: scripts or
checklists its prompt refers to.

```markdown
---
description: Reviews diffs and points at risks
icon: 🔍
model: Qwen3.8-27B-MTPLX-Optimized-Quality
mode: edit
tools: read, shell
---
You review the changes you are given. …

{{tools}}
```

The front matter is `key: value` lines; a line starting with `#` is a
comment, and a value may be quoted. `model` is a model id at the configured
endpoint; `mode` is the permission mode the agent starts in (`ask`, `plan`,
`edit`, `configured`, `auto` or `all`); `tools` lists the built-in tools the
agent keeps, separated by commas (brackets around the list are fine too, and so is a
YAML list of `- name` lines under `tools:`),
`start_session` included; without it the agent has them all, and `tools: []` leaves
none. `terminals` comes with `shell`, whose terminal sessions it closes, and
`jobs` with `start_session`. Skills and MCP servers' tools are not governed by
it: they come with what you configured. `max_turns` is how many model calls
a task delegated to the agent may take before it is stopped (a hundred when
absent; see [Subagents](#subagents)). `connection`, `model` and `reasoning`
are where the agent runs — the connection, the model on it and the reasoning
level; see [Routing by role](#routing-by-role). `icon` is what the panel's header,
the agent picker and the agents menu show in place of 🤖 (with emoji icons
on). Only its first character is kept, an emoji sequence counting as one, and
invisible marks a copy may bring along — a zero-width space, a byte order
mark, control characters — are dropped; an icon with nothing visible left
keeps 🤖. A key termide does not read — a typo
such as `descripton:` — is reported under the banner when a panel opens, and
so is a name in `tools:`, or in a hook's `tools`, that no tool goes by; a
config's `[ai.permissions.<tool>]` table named after no tool is reported among
the config warnings. Names of MCP and plugin tools (`server__tool`) and
patterns with `*` or `?` are taken as they are.

An agent a project defines may start only in `plan` or `ask`, and cannot be
an external agent (`command:`): the model can delegate to it by itself, and a
repository must not loosen what the agent may do or name a program for
termide to start. Such a `mode` or `command` is ignored, with a line in the
log; define those agents in the configuration's `agents/`. Nor does it say
where the agent runs: its `connection`, `model` and `reasoning` are dropped
with a warning under the banner, and `[ai.agents.<name>]` in your
configuration routes it instead.

Switching agents mid-session swaps the prompt and the tools for the next
request; the model and the mode change only when the definition names them,
and the session log records the switch, as it does for the **Model** chip.
During a run of termide's own loop the switch applies from the run's next
step, like a model's: the Agent chip shows the new agent after an arrow,
`→ review`, until then, and the notice says `— from the next step`. That step
starts the prompt cache anew, the new prompt and tools being another
conversation start to the model. A switch to or from an external agent
restarts the session, which a run cannot be handed over to, so a card asks
when, as for a connection: **From the next step** pauses the run at the end
of the step under way and carries it on with the new agent, and **After the
current task** switches once the run is over; the chip shows `→ outside`
until then. It is asked off an external agent as well, whose turn is cut once
its calls have their results.
A reopened session comes back as the agent it last ran as, and a saved layout
remembers it too.

### Starting sessions

An agent hands work to another session with **start_session**. Three choices
say what that session is:

| Argument | Values | What it chooses |
|---|---|---|
| `context` | `none` (the default), `fork` | what the session knows: the prompt alone, run by the `agent` the call names, or a copy of this conversation, run by this session's own agent on its model |
| `reply` | `wait` (the default out of sight), `later` (the default in a panel), `none` | whether its answer is the call's result, comes later as a message of its own, or does not come back |
| `show` | `background` (the default), `panel` | whether it runs out of sight, followed from this panel, or in an agent panel of its own |

`title` names the session, and `focus`, for a fork, is what its copy keeps in
full when it is compacted first. What does not hold together is refused with
what to change: a session in a panel is yours to follow, so no call waits on
it; a fork in a panel is your session from its start and reports nothing, so
it takes `reply` `none`; a fresh session needs an `agent`, and has no
conversation for a `focus` to compact.

| `context` | `show` | What runs |
|---|---|---|
| `none` | `background` | a [subagent](#subagents), waited for or [in the background](#in-the-background) |
| `none` | `panel` | a subagent shown in a panel of its own |
| `fork` | `background` | a copy of the session run out of sight as a subagent ([forking](#forking-part-of-the-work)) |
| `fork` | `panel` | a copy of the session in a panel of its own, yours from its start |

The step reads `& Delegating to reviewer · …` for a fresh session and
`& Forking · …` for a fork. `start_session` acts outside the conversation, so
it asks in `ask` mode, and an answer for the session trusts that agent's
jobs, or the forks of this session. Earlier versions had `task` and `fork`
in its place, and `agents` where `sessions` is now: those names are unknown
tools now — rename them in an agent's `tools` list and in permission rules —
while the session logs that used them still show and carry on.

### Subagents

`start_session` with `context` `none` hands a self-contained job
to another agent — or to a fresh copy of itself, so a lone `default` agent
delegates too. The delegate runs its
own loop to the end — its own prompt, its own tools, its own model — and its
final answer comes back as the tool's result; the steps and the files it read
along the way stay out of the main conversation. It is how a terse reviewer
or a focused searcher does its work without filling the session, the way
Claude Code's `Task` tool and OpenCode's sub-sessions do.

The delegate does not see the conversation, so the calling agent must put
everything into the prompt. It runs in the session's current mode, unless its
`AGENT.md` names one (plan mode overrides that: a delegate of a planning
agent only reads). What the rules and that mode do not settle is put to you
in the panel that delegated the task, on the usual permission card headed
`& <delegate> ·`; so are its `question` cards. In `auto` the reviewer
decides those calls first, as for the panel's own agent. Delegates working
side by side ask in turn: one card at a time, the next once it is
answered; a card stays up while the calls beside it end, and comes down only
when the call that put it up is stopped. What you grant a delegate for the session holds for its task
alone, not for the panel's agent, and "always" is not offered it. External agents (those with a `command`)
are delegates too: one runs its own program for the task, with its own
tools, as it does in a panel, and its permission requests reach you the same
way. A subagent gets no `start_session` of its own, so delegation does not nest; nor does a `termide --prompt` run, which delegates nothing. An agent whose `tools` list leaves out `start_session`
cannot delegate. Besides its own tools, a built-in-loop delegate gets those of the MCP
servers connected when its task starts — like the panel's agent, whatever
its `tools` list says; a server still connecting then is left out of that
task. A delegate is stopped after a hundred model calls (its `max_turns`
changes that): a check-in, not the end of its task. Its task names the limit,
and over the last ten calls (the last quarter of a limit under forty) it is
told how many are left, to save what it has and answer in time; an external
agent reads that in the results of termide's tools. The agent that delegated
it reads what it last said and the task's id, and `start_session` with
`continue` set to that id carries the task on in the delegate's own session,
with all it did so far, `prompt` saying what remains — rather than a new
session starting it over. The same id carries it on after a later stop, after
it finished — for a correction or a follow-up — and after termide restarted;
an answer the agent waited for ends with it, `(task id: …)`. A task parked at a
limit is not carried on by hand: it goes on by itself. A run that fails reports why, the endpoint's error included.
A limit is not among those failures: a delegate stopped by one that passes on
its own — a usage limit, a rate limit, an outage — answers nothing and is
**parked**. Its own session stays where it stopped, marked `⏸`, and the panel
that delegated it holds a row for it (`↻ Parked at a limit · methodical 21:50 …✕`),
naming when it goes again. It goes again by itself at the reset the limit
named, or after a wait that doubles with each try when none was stated — and
**at once when the panel moves to another connection**, which is how a spent
subscription is got past: switch to a local or second connection in the status
strip and every parked task of that panel starts again there on the spot, out
of its own log, without repeating what it already did. A task that ran on a
connection of its own, by its agent's route or by your choice, waits for that
one instead: the panel's move does not free it. `on_limit` governs them too:
`ask` and `ask_else_wait` raise a card over the parked tasks (`Try again
now` / `Give up the task`, with `Keep waiting` to leave them be), `wait` asks
nothing, `stop` ends the task as any other failure does. A card left unanswered
under `ask_else_wait` goes again at the moment its row already names. Six
tries is the most one task parks at; past that the limit comes back to the
delegating agent with the connection and the reset named, so it can switch or
wait rather than repeat the limit to you. `✕` on the row gives the task up
once confirmed, and tells the delegating agent it did not finish; elsewhere on
the row opens the delegate's session, where it stands paused. The calling agent
is told the task is parked, not failed, and that its answer arrives later as a
message of its own — so it does not re-issue the task and does not mistake the
limit for the delegate's work.
While the delegate works, its block shows what it has said and, among it,
a line for each tool it calls (`· read src/main.rs`, marked `✗` when the call
fails); once it is done, the block holds its answer. While a delegate's
request waits for a slot of its connection (`max_concurrent_requests`), its
block says so under what it has said.

Each delegated task keeps a session of its own, written as it runs and kept
when it ends or is stopped: the task, what the delegate said and the tools it
called. It is listed with the other sessions, marked `&` (`& find the config
loader`), so you can open it to see how the delegate got its answer or go on
talking to it, and `recall` finds what it did. While the task runs, its
session is not offered in the list; `o` on its block, or a click on its row
above the input, shows a view of it over the layout instead, so that no
column moves; with a panel already following it, that panel comes forward.
The view shows the delegate's steps as its log gains them, and what the
delegate asks — its permission requests and questions — comes to the view
while it is up, rather than to the delegating panel under it. It belongs to
the delegating agent while the task runs: in place of the prompt it has a
row of buttons —
**In a panel F9**, which moves the view into a panel of its own beside the
others, **Take over Ctrl+T**, **Stop** and **Close Esc** — and the session
keys (`F2`, `F4`–`F8`), the chips and the menu's session entries do nothing;
scrolling, the blocks, copying, `F3` and `Ctrl+S` still work. In a panel
following the task the input takes nothing and reads
`& Delegate of <agent>: <task>` — a click on it goes back to the delegating
panel — and its border carries `[✎]`, which takes the task over, and `[■]`,
which stops it. Taking over and stopping ask first, whichever way you ask
for them, and the delegating agent hears that you took the task or stopped
it, with what was said so far. Like a modal, the view holds the window while
it is up: every key but quitting goes to it, and the mouse reaches nothing
outside it. `Esc` or the panel-close key closes it, and `Esc` in a panel
following the task goes back to the delegating panel: neither stops the task, and the cards still unanswered go
back to the delegating panel. Once the task is over, the view shows it as it
ended, to read, with **In a panel** and **Close** alone; in a panel — or once moved into one — its
session opens as any other, to go on talking to. A task taken over in the
view moves into a panel at once. `o` on a finished `start_session` block opens its
session in a panel.

A delegate runs on the connection the session's connection names under
**Subagents** on its settings page (`subagents` in the file), else on the one
`[ai.subagents]` names (**Default subagents** on the AI tab), or on the
session's own when neither names one; a model named with it (**Subagent
model**) runs in place of the connection's. What the page names takes the
place of the default whole, the default's model too; left empty, the page
says what the default is, `(default this connection)`. On a connection termide talks to a model on,
it runs termide's own loop, on that connection's model, unless the agent's
route names another (see [Routing by role](#routing-by-role)). On a Claude Code connection it is a copy of Claude Code: a session of its
own, started for the task and ended with it, with the delegate's prompt and
tools as Claude Code takes the panel's, the connection's model picked before
the task goes out, and the same checks — its own permission requests go to
you in the delegating panel as the built-in delegate's do. So a Claude Code
session delegates to copies of itself unless its connection names another, and
a local model's session can hand its tasks to Claude Code. Codex and Gemini CLI
keep tools of their own and run no delegates: their **Subagents** reads
*none*, and only a connection named there runs their tasks — Codex and Gemini
CLI delegate on their own anyway. The choice, and an agent's route in
`[ai.agents.<name>]`, follows a renamed connection; a deleted one, or one
turned into Codex or Gemini CLI, hands its delegates back to their own
connection and drops the routes to it.

#### Routing by role

An agent can be given a route of its own: the connection its tasks run on,
the model there and the reasoning level — a strong model to plan and review,
a cheap or local one to search, a specialised one for one kind of work. The
route goes in the agent's `AGENT.md`:

```markdown
---
description: Searches the code
connection: local
model: qwen3-coder
reasoning: low
---
```

or in your configuration, which wins over it and is the only place for an
agent a project defines:

```toml
[ai.agents.scout]
connection = "local"
model = "qwen3-coder"
reasoning = "low"
```

Each part of the route is taken from the first of these that names it:
`[ai.agents.<name>]`, the agent's `AGENT.md`, the **Subagents** of the
session's connection, `[ai.subagents]`, the session's own connection. A
`model` or `reasoning` named without a `connection` belongs to the
connection the task lands on — but for the **Subagents** keys, where such a
model is the session connection's, as everywhere they are read — and one
named with a connection is dropped when a higher layer sends the task to
another. With nothing naming a model, a task on the session's own connection
runs the model the session runs. `reasoning` is a level of
termide's loop (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`), or the
one a CLI agent names on a Claude Code connection. A route to a connection
that is not configured, or to Codex or Gemini CLI, which run no delegates, is
an error of the `start_session` call that says so, rather than a task run
somewhere else; so is a `reasoning` level termide's loop does not have, and a
session on Codex or Gemini CLI with no route naming a connection.

The route holds in a panel too: picking the agent on the **Agent** chip, or
opening a panel on it, moves the panel to its route's connection, with that
model and level.

The `start_session` tool lists each agent with its route
(`- scout (local · qwen3-coder · low): Searches the code`) and the
connections a fresh session can run on. A call may name another `connection`,
`model` or `reasoning` for one task; one that matches the route starts at
once, and one that does not puts a card to you first: **Start** runs the task
there, **Choose…** picks another connection from the list, **Remember for
role** runs it there and writes what the call named into
`[ai.agents.<name>]`, over what that table held, and
**Don't start** refuses it, telling the agent its route. Where no one is
there to answer — `termide --prompt`, a subagent, a `/loop` or a `/goal`
going — a route off the agent's own is refused. A fork runs on the session's
connection and model, and a task carried on with `continue` where it ran — on
the connection, model and level you agreed to, if it was off the agent's
route — so neither takes these arguments.

#### In the background

A `start_session` call with `reply` `later` does not wait: the task runs out
of sight as a delegate the call waits for does, and the call returns at once. The delegating agent carries on, and when the task is
over its answer reaches the session that handed it over, wherever it is
open by then, as a message of the delegate's, a step
reading `& Receiving reply from <delegate> · …`, the way an answer to
`send_message` does: an idle agent starts a turn on it, a busy one reads it
at its next step. Several background tasks can run at once. With no block
running for it, each has a row above the delegating panel's input
(`& Delegating to · agent  task`, what it did last and its time) with a `✕`
that stops it, after a confirmation, as a waited-for task's row has; a click elsewhere on the row, or `o` on the `start_session` block,
shows a view of it, as for any delegate (above). The delegating agent can
stop the task itself, without asking you, once it no longer needs it — see
[What the agent set going](#what-the-agent-set-going). Its permission
requests and questions come to the delegating panel as a delegate's do.
Stopping that panel's run stops its background tasks too, and their answers
wait for your next request there rather than start a turn. Closing the delegating panel stops its
tasks, after a confirmation that counts them, and the agent hears that each
was stopped; so does closing its project. They ask and answer through the
panel's session, so the session stays while they run, as it does during a
run: a new session, another one opened, a switch of model or agent wait for
them, with a notice saying how many still run. Each answer counts among the messages agents pass one another
without you, so a chain of background tasks is cut off as such messages
are. Only an agent in a panel can hand a task over in the background: a
headless run has nowhere to take the answer. With `reply` `none` the task
runs the same way and nothing comes back: no turn is started, and its
session keeps what it did, carried on as any delegate's if termide closes
first.

A `start_session` call with `show` `panel` hands the task over in the
background and shows it in an agent panel of its own beside the others, as if you had moved its
view into one (`F9`): the focus stays where it was, the panel follows the
task while it runs, and once the task is over it holds the delegate's
session, to go on talking to. Its answer still reaches the delegating agent,
unless the call said `reply` `none`.
It is how you start an agent with a clean context and a prompt of the
agent's writing, then work with it yourself: ask the agent for a fresh
agent in a panel. A fork does the same with the conversation so far; a
fresh session in a panel starts from the prompt alone.

#### What the agent set going

An agent can set work going that runs on while it does something else: tasks
it hands over in the background, those of them parked at a limit, and a
delegate or a command it was waiting for when you wrote to it. A message you
type while the panel's agent waits on a `start_session` call does not wait for the
task to end: the task moves to the background — the call returns saying so,
with the task's id, the task gets a row above the input as one handed over
in the background has, and its answer comes later as a message — so the
agent reads what you wrote at once. Past the limit of messages agents pass
one another without you the task stays waited for, since its answer would be
one more. Claude Code does the same with a long call of its own. Any of
it can stop mattering before it ends. **jobs** lists what the agent set going
that still runs, each with its id (the hand-over of a background task gives
the id too), what it is and how long it has run (`& Listing background
work`), and with `stop` set to an id stops that one (`& Stopping <id>`): a
task stops, a parked one is given up, a call is cancelled, and no answer
comes from it afterwards. It asks you nothing in any mode, since it touches
only the agent's own work. The panel's `/loop` is listed too, under the id
`loop`, so the agent can end one whose purpose is served — the CI run went
green — rather than leave it running to its cap; stopping it ends it as
`/loop stop` would, and a notice says the agent stopped it. A `/goal` is
yours and is not listed: its judge ends it. Terminal sessions — a
`shell` call with `background` among them — are not jobs: `terminals` lists
and closes them.
The tool comes with `start_session`: an agent whose `tools` list leaves `start_session` out
gets `jobs` only by naming it. Subagents have neither.

#### What runs beside the conversation

| Work | Set going by | Its row above the input | Stopped by | What comes back | Bounded by |
|---|---|---|---|---|---|
| A subagent waited for | the agent's `start_session`, a fork run out of sight among them | `& Delegating to · agent` | `✕`, `Esc` | its answer, as the call's result | 100 model calls (`max_turns`), then carried on with `continue` |
| A task in the background | `start_session` with `reply` `later` or `none`, or `show` `panel` (shown in a panel of its own), or a message typed while a task was waited for | the same; `· paused` while the panel pauses | `✕`, `jobs`, `Esc`, closing the panel | its answer, later, as a message; nothing with `reply` `none` | the messages agents pass without you (`max_agent_messages`) |
| A parked task | a limit that passes on its own | `↻ Parked at a limit · agent 21:50` | `✕`, `jobs` (both give it up) | its answer once it goes again and ends | six tries |
| A task left unfinished | termide closing while it ran | `& Delegating to · agent · left unfinished` | the panel's carry-on card, or its view (`F5` carries it on) | its answer once carried on | — |
| A call moved to the background | an external agent, to take a message typed while it ran | `$ Running  cargo test` | `✕`, `jobs`, `Esc` | its result, to the agent, which goes on by itself | — |
| A terminal | `shell` with `session` or `background` | `$ Terminal · name` | `✕`, `terminals close` | what it printed, when the agent reads it | 2 MiB in memory, 256 MiB of log |
| A `/goal` | you | `◎ Heading for the goal` | `✕`, `/goal stop`, `Esc` | the judge's verdict | the judge; it pauses when the agent only talks |
| A `/loop` | you | `↺ Repeating every 5m · 3/100` | `✕`, `/loop stop`, `Esc`, `jobs` | each run, in the transcript | 100 runs; with `until:`, the judge |
| A fork in a panel | `start_session` with `context` `fork` and `show` `panel` | none: a panel of its own | closing its panel | nothing | the messages agents pass without you (`max_agent_messages`) |
| A message to another panel | the agent's `send_message` | none | — | an answer, as a message, when one is asked | the messages agents pass without you (`max_agent_messages`) |

`⏸` in the session lists means only a session left with work to carry on —
the parked task's own session among them; in the strip, `‖` is the panel's
pause and `↻` a wait for a limit, the panel's own or a parked task's.

### Talking to other panels

The panel's own agent, and Claude Code on termide's tools, can write to the
agents of the other agent panels open in the project, on screen or in the
background. **sessions** lists the sessions open in them — each one's id, its
agent, what it is doing (free, idle, working, waiting for you, following
another agent's task), where it works and the panel it is open in — and
**send_message** sends one of them a message: `info` to tell it something,
`question` to ask it something, `reply` to answer a message it got. A
message goes to a session, not to a panel: if the session is now open in
another panel, it goes there; if you left it — went back to the session
list, opened another one — it waits in that session's log, the panel
starts no new session for it, and the sender is told so. A finished task the
sender handed over takes no message: the sender is told to carry it on with
`start_session` and `continue`, and nothing is left in its log. When you open
that session again, a notice says how many messages wait, and they go with
your next request there. The
message reaches the other agent at once — an idle one starts a turn on it, a
busy one reads it at its next step — as that agent's words, never yours: the
transcript shows it as a step, not on the plate of your messages —
`& Receiving reply from reviewer (panel 3) · …`, `& Receiving question
from …`, `& Receiving note from …`, `& Taking task from …`, its text folded
under it — and the model reads it framed with the
sender's name and session, so it knows where to answer, and the `auto`
reviewer does not take it for a request of yours. An answer comes back the
same way, as a message of its own, not as the call's result. A panel following
another agent's task takes no messages until the task is over. A free panel,
nothing asked in it yet, takes no `question`: its agent knows nothing of the
work so far and has nothing to answer from. Every exchange with another
agent opens with `&` in the transcript, the verb saying which way it goes:
`& Delegating to …` for a task, `& Asking session 1a2b3c4d · …`,
`& Replying to session 5e6f7a8b · …` and `& Telling session 1a2b3c4d · …`
for a message sent, `& Listing agent sessions` for `sessions`. `send_message` acts outside the
panel, so it asks as such tools do: in `ask` mode you confirm each message,
seeing whom it goes to and all it says, and no answer outlasts it — what it
asks for is in its text, which no rule reads; in plan mode none goes; `sessions` only reads. Agents may pass a hundred messages to
one another without you — `max_agent_messages` under `[ai]`, also on the
settings window's AI page, sets how many, `0` for no limit, and open panels
take a change at once. Before the next, the agent asks you on a card whether
to allow as many more: allowing counts as a message of yours and starts the
count again; stopping, dismissing the card or an answer of your own refuses
the message, and the agent is told to finish and tell you where things
stand. With no one to ask, the message is refused. Anything you write starts
the count again too. Codex and Gemini CLI, on tools of their own, do not
have these two.

Agents in different panels may work on the same files. So that one does not
undo another's change unseen, termide notes which panel read and changed
which file, in order: an `edit` or `write` of a file another panel changed
after this one last read it — or that this one never read — is refused, and
the agent is told to read the file again first. A delegate's reads and
changes count as its parent panel's. Changes made outside the agents' tools
(a `shell` command, your editor) are not tracked.

### Forking part of the work

A long session sometimes reaches work that should go on apart from it — a
side task to finish with you, a second line of work beside the first, a
question best answered by something that knows the whole story.
`start_session` with `context` `fork` hands it over to a copy of the agent's
session, which takes the part of the work the agent wrote for it as its
first request. With `show` `panel` the copy opens in a new agent panel, as
`F5` would (`& Forking · …` in this panel, `& Taking over from …` in the new
one); out of sight, it runs as a [subagent](#subagents) does. With a `focus`, the copy is compacted on it first, as
`/fork <focus>` does, so that it starts with what bears on its part rather
than the whole history; without one it keeps the whole conversation. The
copy is a session of the same agent, on the same model. An external agent's
copy branches off the agent's session when it can (see `/fork` in
[Using the panel](#using-the-panel)); the call then returns once it
has, so the
copy holds the conversation up to that call. It is named after its
own part of the work rather than after the session it came from: the `title`
the agent gave it, or else the first line of that request, cut short — with a
counter only when another session already has the name — and that name is
its panel's title, so several forks of one session are told apart at a glance.

Unlike a [subagent](#subagents), a fork in a panel is yours from the start: a session
like any other, on the panel's usual rules, with its own `start_session`, and with no
limit on its model calls. It reports nothing back — the agent that forked is
told the new session's id and goes on with the rest — and its panel stays
until you close it; closing the panel that forked does not touch it. The
agents can still reach one another with `send_message`. The copy is made in
the middle of the run that forked it: in it, the call is answered as
the one that made the copy, and any other call of the same reply as not run
there, so the copy opens at rest rather than as a run to carry on. The new
panel takes its place in the layout as any new panel does.

A fork into a panel changes the layout and starts work, so it asks in `ask`
mode and is refused in plan mode. Its first request counts among the
messages agents pass one another without you, so a chain of forks is cut off
as a chain of messages is.

A fork run out of sight is a subagent that starts from the conversation
rather than a prompt alone: it runs termide's loop on the session's own
model, whatever **Subagents** names for its connection, so what the provider
cached of the conversation serves it too, and with a `focus` it is compacted
on it before it starts. Its answer comes as `reply` says — the call's
result, a message later, or nothing — and it is followed, paused, stopped,
held to plan mode and carried on as any delegate is, from its row above the
input and with `jobs`. Its session is the copy, listed with `&` among the
delegates' sessions. A session on an external agent or a CLI connection
runs on a program of its own that termide cannot run out of sight, so it
forks into a panel only.

### External agents

An agent may be another program altogether: put a `command` in the front
matter of its `AGENT.md` and the panel drives it over the
[Agent Client Protocol](https://agentclientprotocol.com) instead of running
the built-in loop. Claude Code, Codex and Gemini CLI have ACP adapters or
speak it natively:

```markdown
---
description: Claude Code through its ACP adapter
command: npx -y @agentclientprotocol/claude-agent-acp
---
```

`command` is the program and its arguments, split as a shell splits words
(quotes keep spaces in an argument) but not run through a shell, so nothing
in it is expanded. The program inherits Termide's environment; an
`env.<NAME>: value` line per variable adds to it or overrides it, `$NAME` and
`${NAME}` in the value coming from Termide's environment
(`env.ANTHROPIC_BASE_URL: http://localhost:8080`). `timeout` is how many
seconds to wait for it to start, 120 by default.

`adapter` says which agent it is, for termide to take it as far as the
matching [CLI connection](#configuring-a-model) does: `claude_code`, `codex`,
`gemini_cli`, or `generic` for one termide knows nothing more of. Without it the
command tells: Claude Code's and Codex's ACP adapters and Gemini CLI with
`--acp` are recognised, so the example above runs Claude Code on termide's
prompt and tools; name the adapter when it is behind a wrapper of your own.
`model` is the model to pick on the agent once it lists its models, as a CLI
connection's `model` is; `mode` sets the panel's permission mode, which an
adapter termide knows has mapped onto its own; `tools` does not apply.

The program starts in the background when you switch to the agent; the first
request waits for it. Its answers, thoughts and tool calls appear in the
session like the built-in agent's, and it reads and writes files through
Termide, so an open editor follows its edits. Its permission requests are
judged by the same rules as the built-in agent's: a read-only command or a
request a `[ai.permissions]` rule or a session grant already covers passes
without a card, and only what is left reaches you — so a granted or read-only
command is never asked twice. The **Permissions** chip shows for an adapter
termide knows and disappears for a generic agent, which has its own. The
**Model**, **Reasoning** and **Options** chips show what the agent offers over
ACP (its models, its reasoning effort and its other settings) and switch them
at any time, as for a [CLI connection](#configuring-a-model); an agent that
offers none shows none of them, and a generic agent's own modes sit under
**Options**. Messages typed while it works, its own `/` commands, `/goal` and
`/handoff` work as described there too. A generic agent's skills, prompt
templates and MCP servers are its own affair.

An agent may go on after its answer by itself — Claude Code does when a
command it moved to the background (to take a message typed while it ran)
finishes. What it then does counts as a run of its own: the run clock ticks,
the session cannot be switched or deleted meanwhile, and `Esc` stops it. A
command of termide's tools the agent moved to the background keeps such a run
on after the answer to your message, as long as it runs, so the clock shows
it is not done, and the state strip above the input pins a row for it — its
headline as the block's, `$ Running cargo test`, with its own ticking clock;
a click on the row brings the block into view, and its `✕` stops the
command alone, after a confirmation. `Esc` stops the command too.
The run ends once the agent has no call open, termide runs none for it, and
it stays quiet — 5 seconds after its answer text, 30 after anything else; a
message you type meanwhile ends it and goes as the next request.

The session log records the agent's own session, so a reopened session, or a
switch back to the agent, continues that session through ACP's
`session/resume` or `session/load` when the agent offers either (Claude Code
does), and the agent knows the whole conversation, its tool calls included.
When it cannot — the agent offers neither or has lost the session, the
session is a fork that could not branch off the agent's session, was moved
to another directory, compacted or rewound since,
or it began with another agent — the agent opens a new session and its first
request is preceded by the conversation. When the agent's context window is
known, it gets the whole conversation as a record — the requests, the
answers, the reasoning, the tool calls and their output — within half that
window, cut down as far as needed in this order: the reasoning, then the
output of calls that only read (the call brings it back), then the output of
other commands down to its start and end, then long call arguments such as a
file's content, then the exploration of the oldest part down to its
decisions, then the oldest messages; the latest messages and your requests
are kept whole. The window is the one the agent reported last for that
model, remembered across runs in `ai/acp-windows.json` of the configuration
level; before Claude Code has reported one, it is told from the model's
name (200 K tokens, or 1 M for a model with `1m` in its name). When the
window is not known, the agent gets a recap of the decisions only: the
requests, the questions asked with their answers, the skills loaded and the
answers that ended each run, word for word, the newest kept when the history
is long. Neither is written to the log.

### The system prompt

The prompt the model receives is assembled from files: the body of the
default agent's `ai/agents/default/AGENT.md`, a template with placeholders the
agent fills in. No prompt text is built into Termide; the template below ships
as a data file (`crates/agent-core/assets/agents/default/AGENT.md`) and is
written to the configuration level on first use, and from then on the file is
what counts. It is the fallback of every agent, so a project's
`.termide/ai/agents/default/` is ignored, and the template changes only when
you pick an agent whose `AGENT.md` has a body. A
project's own conventions go into its `AGENTS.md`, which the template takes in
as project instructions (see below):

```markdown
You are a coding agent working inside termide, an all-in-one terminal workspace (editor, file manager, terminal, git). You help with software tasks in the current project: you read code, make targeted edits, run commands and report what you did and what you found.

# Guidelines
- Read a file before you change it, and keep edits small and targeted.
- Name file paths clearly when you talk about files.
- Be concise.
- Ask for reads, searches, look-only commands and delegated tasks that do not depend on each other in one reply: they run side by side.
- Check the facts of the moment with a tool rather than guess them: run `date` for today's date, read a file for its contents, `git log` for history. State plainly when you did not check.
- Use each tool result: do not look up the same information or run the same command again when you already have the answer.
- Write prose in one language, the language of the conversation, with even grammar and style. Do not mix in words or phrases from another language. Keep another language only where it belongs: a quoted term, a verbatim command, code, or a proper name. Rephrase borrowed jargon into the conversation's language instead of dropping it in.
- When the same action applies to many files or items, consider a short shell or Python script instead of repeating it one by one. If the script errors, fall back to doing it step by step.
- After a change, verify it with the one check that covers the requirement — the task's own test, the build, or the command the user asked for. Do not re-verify, and do not add your own test harness unless nothing else can check it.
- When the requirement is met and verified, stop. Do not polish, clean up, or re-check what already passed.
{{guidelines}}

{{if skills}}
# Skills
When a task matches one of these, load it with the `skill` tool before starting.
{{skills}}
{{/if}}

# Environment
{{environment}}

{{project_instructions}}
```

`{{tools}}` is the tool list with a line per tool — the seed leaves it out,
since the model already receives every tool with its description and schema
beside the prompt, but a template for a weaker model may want the overview —
`{{guidelines}}` the rules
the tools themselves contribute, `{{skills}}` the skills by name and
description, `{{environment}}` the working directory, platform and whether it
is a git repository, and `{{project_instructions}}` the instruction files
described below. The prompt carries no date on purpose: a session runs for
hours and the date would quietly rot in it, so the seed instead tells the
model to check a situational fact with a tool — `date` for today's date —
rather than guess it.

`{{if skills}} … {{else}} … {{/if}}` keeps a section out of the prompt when
there is nothing for it: the `{{if}}` branch survives when that name has
something to show, the `{{else}}` branch otherwise, and the whole block
vanishes when you write no `{{else}}`. So a session with no skills never tells
the model about skills, and never invites it to call a `skill` tool that is
not there. Conditions are line tags only — a tag in the middle of a line, or
one inside a filled-in value, stays plain text — and they do not nest. A bare
`{{name}}` outside a block is still just the value, `(none)` when the list is
empty, so a template written before blocks keeps working.

Reword the file, drop a section or add your own; a placeholder you leave out
is simply not sent. `/prompt` opens the assembled result in a viewer, so you
can see exactly what the model gets.

### Service prompts

Termide's own prompts are files too, under `system/`, seeded on first use like
the default agent's `AGENT.md`. Only the configuration level's `system/` is read: a project's is
ignored, so a checked-out repository cannot rewrite how termide summarises,
plans or judges. Compaction, the summary that
replaces the older part of a long session, uses two: `compact.md` is the
system prompt of the summarising call, with the closing user turn in its
front matter (`request:`) and `{{focus}}` where the words given to `/compact`
go; `compacted.md` is the message the summary becomes in the context, with
`{{summary}}` for the model's text. Edit them to change what a summary keeps
or how it is introduced.

```
/compact              summarise now
/compact the API      summarise now, concentrating on the API
```

`/compact` is built in and sits in the `/` list beside your templates; it
waits for a running task like every other switch. Automatic compaction, when
the session approaches the context window, uses the same files. When it
starts and how much it keeps is set in `config.toml`; a key left out keeps its
default:

```toml
[ai.compaction]
enabled = true              # compact automatically near the window
reserve_tokens = 16384      # start when the context passes the window minus this (at most a quarter of the window)
keep_recent_tokens = 4096   # recent messages kept verbatim (at most a quarter of the window)
```

What is summarised has to fit the window itself: a history already past it
is cut down for the summarising call the way a conversation is for an agent
that joins it (see [External agents](#external-agents)), its latest part
kept whole. A summary the model does not give — the call fails, the reply is
next to empty, or the model calls a tool instead of summarising — leaves the
context to be cut down the same way to half the window, with no model call,
the recent messages within `keep_recent_tokens` kept whole; the session log
records it, so a reopened session comes back the same.

[Plan mode](#plan-mode) uses `plan.md`: its body is appended to the system
prompt while the mode is on, and `request:` in its front matter is the
message sent when you accept the plan; `clean_request:`, the one sent when
you accept it from a clean context (without it, `request:` serves). Reword the body to change what a plan
must contain, or the request to change how the agent is told to go ahead.
Claude Code takes its system prompt once, when its session starts, so the
body never goes into it, where it would outlast the mode. Instead it reaches
Claude Code as a note before your next message, which the session log leaves
out: the body on the first message in plan mode, `leave:` on the first after
the mode goes off. Both are sent again after Claude Code compacts its
context, and `leave:` when a session of its from a conversation that was in
plan mode is resumed.

`/goal <what to achieve>` uses `goal.md`: the agent works toward the goal, and
after each turn a judge — a separate, read-only model call — decides whether it
is reached. `goal.md` is that judge's system prompt, with `{{goal}}` for the
goal text and the verdict question in its front matter (`request:`). The judge
answers `DONE`, `IMPOSSIBLE`, `WAITING` or `CONTINUE` with a one-line reason; on
`CONTINUE` the agent is sent back to work with what is still missing, until the
judge says done or out of reach, or a turn errors — there is no turn cap. A
goal whose agent only talks, three work turns in a row without a tool call,
pauses, still set: `/continue` carries on, `/goal stop` ends it. So does one
whose agent has stopped on you — a question, an approval, a process it will not
touch — at the judge's first `WAITING`, rather than being sent back to restate
the wait every turn, a full model call each. The verdict word must stand
alone on the first line of the answer (markup round it and a `:` or `—` with
the reason after it are fine); an answer that opens otherwise — one that
echoes the instructions, such as "`DONE` if the goal is fully achieved", or
lists several verdicts — holds no verdict and counts as a failed check, so a
weak judge cannot end a goal by accident. A failed check
is tried again after 10 s and 20 s, then the goal pauses the same way and
`/continue` checks again. Every answer of the judge goes into the session log
(a `goal_verdict` entry with the verdict, its reason, or why the check failed,
and the answer as it came), and a session whose goal the judge ended shows
the same "goal reached" or "cannot be reached" notice when reopened. A goal can be set while the agent works: it is taken
at once, nothing is queued, and once the run ends its first turn, headed by the
`/goal` as typed, goes in place of the judge. The goal stays in the state strip
while it goes on (`◎ Heading for the goal …` with how long it has run, and the
check while it runs; a click on `✕` stops it, elsewhere on the row brings its
latest run into view), and a bare `/goal` reports it and its turn count.
`/goal stop`, `Esc`, or stopping the run ends it. Reword `goal.md` to change how
strictly the goal is judged. The judge runs on the session's model unless
`[ai.goal_judge]` (**Goal judge** on the AI tab) names another — a stronger one
to judge strictly, say.

```
/goal get the test suite green    work until the judge agrees it is done
/goal                             show the active goal and its turn
/goal stop                        end the active goal
```

`/loop` takes the same judge for its stop condition. `/loop [interval]
<prompt> until: <condition>` — the last `until:` that opens a word, with
something after it; a plain "until" stays in the prompt — has the judge check
the condition after each run, against the session as it stands. `DONE` ends
the loop with a "loop's condition met" notice and the reason; `IMPOSSIBLE`
ends it with a warning; `CONTINUE` and `WAITING` — what a loop waits on anyway
— let the next run go as scheduled, and so does a failed check, which is not
tried again until the next run ends. The condition shows in a bare `/loop` and
the state strip shows the check while it runs. The judge is `goal.md` with the
condition as the goal, on the model `[ai.goal_judge]` names. The agent can
also end the loop itself: **jobs** lists it under the id `loop`, and stopping
it ends it as `/loop stop` would, with a notice that the agent stopped it.

```
/loop 5m check CI until: the run on main is green
```

`/handoff` uses `handoff.md`: a read-only model call distils the transcript into
a forward-looking brief — the goal, what is done, what remains, key decisions,
files and how to verify — for a fresh session or another agent to pick up cold,
unlike `/compact`, which summarises the whole conversation to keep going in
place. `handoff.md` is that call's system prompt, with the request in its front
matter. When the brief is ready a card offers to **save it to `HANDOFF.md`** in
the panel's directory (where another agent, even an external one that reads
files, can pick it up — add it to `.gitignore`) or to **start a new session
from it**, seeding the fresh session with the brief. Reword `handoff.md` to
change what a brief contains. The brief is written by the session's model
unless `[ai.handoff]` (**Handoff brief** on the AI tab) names another.

`loop.md` is what the built-in agent tells a model that went round in
circles. The agent watches the reasoning and the answer as they stream; once
most recent sentences restate ones already said several times, or the last
2000 bytes repeat one short piece over and over ("PR PR PR …"), it cuts the
call, keeps the reasoning up to where the circling began, and sends `loop.md`
with `{{thoughts}}` replaced by the points the model kept going back to; the
next call is made without reasoning. A second loop stops the run, and an
active `/goal` with it, and the panel lists those points for you to decide.

Some servers hold a tool call back until it is complete, so a model stuck
inside one shows nothing until the output limit ends the call. A reply that
ends at the limit with no answer and no tool call is treated the same way:
the panel warns, the model is told that nothing came of it and asked for a
smaller step, and a second such reply (or a loop) stops the run. When the
reasoning is what used the limit up (about as many bytes of it as the reply
spent tokens), the model is told to act on what it knows and the next call is
made without reasoning, as after a loop.

A server may fail to parse a tool call the model wrote — broken JSON,
arguments cut off — and end the reply with an error, as oMLX does
(`unrecoverable tool call`). The agent then runs none of that reply's calls,
the panel warns, the model is told its call could not be parsed and asked to
write it again; a second such reply in the same step stops the run with the
error.

[Recall](#recall)'s solver uses `recall.md`: the system prompt of the call that
answers from the search results, with the question line in its front matter
(`request:`, `{{question}}` for the queries); the results follow it. Reword it
to change how the answer is drawn or cited.

### Tool texts

What the model is told about each built-in tool is a file too:
`tools/<name>.md` for `read`, `edit`, `write`, `shell`, `question`,
`suggest_command`, `suggest_goal`, `suggest_loop`, `start_session`, `skill`,
`fetch`, `web_search`, `recall`, `sessions`, `send_message`, `debug`, `jobs`,
`checklist` and `terminals`, seeded
and kept current like the `system/` files, and read from the configuration
level only. The body is the description the model sees with the tool;
`snippet:` in the front matter is its line in the system prompt's tool list
(leave it out to keep the tool off the list, still callable), and
`guideline.1:`, `guideline.2:`, … are rules added to the prompt's guidelines,
in their order. In `start_session.md`, `{{agents}}` is where the agents it can delegate
to are listed. Reword a file to change how the agent uses that tool; the tool
itself, its arguments and what it returns stay the same. An edit reaches a
panel the next time it takes up its agent (a new panel, a switch of agent or of
tools) and every task it hands to a subagent from then on. A file with an empty
body is passed over whole, its front matter too; that, another key, or a file
named after no built-in tool is reported under the banner when a panel opens.

```markdown
---
snippet: read a file as numbered lines, paged with offset/limit
guideline.1: Use `read` instead of `cat`, `head` or `sed -n` to look at files.
---
Read a text file. Returns lines prefixed with their 1-based line number. …
```

### Skills

A skill is a directory with a `SKILL.md` in the [agentskills.io](https://agentskills.io)
shape: YAML front matter with `name` and `description`, then the
instructions, plus any files the instructions refer to (scripts, checklists,
examples):

```markdown
---
name: release
description: Cut a release: version bump, changelog, tag, packages
---
# Release

1. Run `scripts/check.sh` …
```

Skills are read from `skills/` at the three levels of the `ai` directory and
also from `.agents/skills/` in the panel's directory and in the project root,
the directory other agents share, so a skill written for Claude Code, Codex
or pi works unchanged, and last from `~/.agents/skills/`, where those agents
and `npx skills add -g` keep the skills of the user's own. The same name at a
higher level hides the lower one.

A skill whose front matter says `disable-model-invocation: true` is yours
alone: it stays out of the prompt, the `skill` tool and the toolset, and you
send it as `/name`, where the `/` list and AI → Skills mark it
*(manual only)*. Use it for a workflow that should start only when you
ask, such as a release or a triage pass.

Only the names and descriptions go into the prompt, one line per skill under
`{{skills}}`; the instructions themselves enter the conversation when the
model loads the skill with the `skill` tool, which returns the text of
`SKILL.md` and lists the files beside it for the model to `read`. Loading a
skill never asks for permission. The tool exists only when at least one skill
does, and it is not subject to an agent's `tools` list.

A skill can take arguments the way a [prompt template](#prompt-templates)
does: `argument-hint` in the front matter says what to pass and is listed
after the name (`- review <path>: Review a file`), the model passes the
arguments along with the name, and `$ARGUMENTS` and `$1`…`$9` in the body are
filled in; a body without placeholders gets the arguments appended on a line
of their own.

You can send a skill yourself too, as `/name args` or `/skill:name args`: its
text, with the arguments filled in and its files listed, goes out as your
request, as a template's does. A skill switched off in the toolset still
works this way — switching it off keeps it out of the model's context, not
out of your reach.

### Prompt templates

A prompt template is a Markdown file `prompts/<name>.md`, at any of the three
levels, that you send as `/name` followed by arguments. The front matter is
optional: `description` for the picker and `argument-hint` for what to type
after the name. In the body `$ARGUMENTS` stands for everything after the
name and `$1`…`$9` for its words; a body without placeholders gets the
arguments appended on a line of their own.

```markdown
---
description: Review a file for bugs and risks
argument-hint: <path>
---
Review $1. Point at bugs first, style last, and quote the lines you mean.
```

`/review src/parser.rs` then sends the expanded text. In the session the
message is headed by what you typed, `/review src/parser.rs`, with the text
the model actually received folded under it; `↑` recalls the command, not the
text. Typing `/` lists the templates, and picking one puts `/name ` into the
input. A message starting with `/` that names no
template (nor a command of an external agent's own) is not sent; a path such as `/usr/bin/ls` is plain text.

### Command scripts

Where a template is fixed text, a command script builds the request: an
executable in `commands/<name>`, run as `/name args` with the arguments as
its argv and the panel's directory as its working directory, whose standard
output is sent to the model. A `/review` that gathers `git diff --staged`, a
`/failing` that runs the tests and pastes what broke, an `/issue 123` that
fetches the ticket. Any language will do; the header comments describe it:

```sh
#!/bin/sh
# description: Review the staged changes
# argument-hint: [focus]
# timeout: 30
printf 'Review this diff%s:\n\n' "${1:+ with attention to $1}"
git diff --staged
```

The output appears in the session as your request, folded under the command as
a template's text is, so what the model got is a click away. A script that
exits with an error, prints nothing or exceeds its timeout (60 s by default)
sends nothing and reports why. Scripts from the configuration level are your
own and run at once; one that came with the project or the directory asks
first, in a card like a permission: run once, for this session, always (a rule
`[ai.permissions.command]` is written) or not at all.

Built-in commands, templates, scripts and skills share the `/` names. When
several define one, a built-in command wins, then a template, then a script,
then a skill: a project cannot take over `/clear`, and what was written to be
typed after `/` beats what was written for the model. `/skill:name` always
reaches the skill, and the `/` list offers a skill whose name is taken under
that spelling. Names defined more than once are reported when the panel
opens: as a **shadowed** row on the welcome screen, which explains them when
clicked, or as warnings under a resumed session. The same name at several
levels of one kind is not reported — the higher level hiding the lower is how
levels work.

### MCP servers

Tools from [MCP](https://modelcontextprotocol.io) servers join the built-in
ones. A server is a table in `mcp.toml`, at any of the three levels; the same
name higher up replaces the table below, and `enabled = false` there switches
a server off for a project or a directory.

```toml
[github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_PERSONAL_ACCESS_TOKEN = "$GITHUB_TOKEN" }   # $NAME comes from your environment
tools = ["search_issues", "get_issue", "create_issue"]      # optional: a subset
timeout_secs = 60                                            # startup and one call
```

A server is either a program Termide starts or a URL it reaches. A program
speaks over stdio; a URL speaks Streamable HTTP, one request per POST, with
its keys in `headers` (`$NAME` in a header value comes from your environment,
as in `env`). Non-`https` URLs are refused except on the loopback, since
these servers carry tokens. Either way the panel connects in the background
when it opens, and reports in the session when it is connected or why it
is not. Its tools appear as `<server>__<tool>` (for example
`github__search_issues`), the shape OpenAI-compatible endpoints accept; they
are not listed in the system prompt, the model sees their schemas directly.
Every schema travels with every request, so a server with dozens of tools is
worth narrowing with `tools`; the log says so when a server has more than
twenty and no such list.

A server may change its tools while it runs. A program says so on its pipe; a
URL server on a stream Termide holds open to it after the handshake, opened
again when it drops. Either way the tools are listed again and the session
takes the new set, with a line saying so. Like any change of tools, it costs
the next request its prompt cache.

The configuration is read when the panel opens. `/mcp reload` reads it again,
at every level and from every `.mcp.json`: a server no longer configured
leaves with its tools, a new or changed one connects, one that failed tries
again, and one that is connected and unchanged is left as it is.
`/mcp reload <server>` does it for one server, and connects it again even when
nothing changed — as the `[↻]` on its heading in the toolset list does. `/mcp`
alone lists the servers and where each stands.

A URL server with no `Authorization` among its `headers` that answers `401`
wants an OAuth sign-in, and the session says so. `/mcp login <server>` opens
the browser on the server's authorization page; once you approve, the browser
returns to a one-off listener on `127.0.0.1` and the server connects. The
endpoints come from the server's own metadata, Termide registers itself as a
client where the server allows it, and the exchange uses PKCE. The sign-in is
kept in `mcp-auth.json` in the configuration's `ai/` directory, readable by
you only, filed by the server's URL — so every panel and every project that
configures the same URL shares it — and renewed when it lapses. `/mcp logout
<server>` forgets it. When the browser does not open (over SSH, say), the
session shows the address to open by hand; the browser must then reach the
listener, so forward its port and fix it with `callback_port`. A server that
does not register clients needs one registered by hand:

```toml
[jira]
url = "https://mcp.example.com/mcp"
oauth = { client_id = "termide", client_secret = "$JIRA_SECRET", scopes = ["read"], callback_port = 8765 }
```

A `.mcp.json` at the directory the panel works in, at any directory above
it, or at the project root is read beside it, so a repository committed for Claude Code, Cursor or VS Code
brings its servers here unchanged — the same courtesy as reading `CLAUDE.md`
and `.agents/skills/`. There is no standard for this file: the MCP
specification leaves configuration to each client. So it is honoured only as
far as it agrees with termide — `command`, `args`, `env`, `cwd` and `tools`,
or `url` with `headers` and `oauth` (`clientId`, `clientSecret`, `scopes`,
`callbackPort`); under either root key (`mcpServers`, or VS Code's
`servers`); with `disabled` read as `enabled = false` and `${workspaceFolder}`,
`${userHome}` and `${env:NAME}` resolved. An `sse` server is skipped — the
older transport, where requests go to an address a stream names first, is not
the one Termide speaks — and so is one
holding a `${input:…}` reference: that asks you for a secret in the other
tool, and termide would start it on an empty one. Every skip is in the log. Within one directory `mcp.toml` wins the
same name; the directory nearer the panel wins both — except over a server of
the configuration level, which a project may switch off (`enabled = false`,
`disabled`) but not replace. One `.mcp.json` above a
group of repositories therefore serves every panel opened inside them, the
same way Claude Code reads it.

A server that comes from anywhere but the configuration level — a project's
`mcp.toml`, any `.mcp.json` — starts a program or sends your keys to an
address the repository chose, so it waits for you: the session says what it
would run (`mcp ext: from the project, runs npx ext-server — /trust ext to
start it`) and it is listed but not started. What it says is everything the
approval covers: after the command or URL come the `env`, `headers`, OAuth
client and `cwd` it sets, values as written — `[headers
Authorization="Bearer $ANTHROPIC_API_KEY"]` tells you which of your
environment variables the server would receive. `/trust` lists everything a
project brings that waits so, `/trust <name>` (or a tick on its heading in
the toolset list) approves it and connects it. The approval is for the launch as
it is now — command, arguments, environment, working directory, or URL,
headers and OAuth client — and is kept in termide's data directory under the
project (`projects/<name>-<hash>/trust.toml`), never in the project. If the
repository changes any of it, it waits again. The approval is also bound to
what you were shown: `/trust <name>` and the tick approve the launch of the
last notice or of the heading beside the box, and if the file says something
else by then — or nothing was shown yet — nothing is approved and the launch
it holds now is shown instead, for the next `/trust <name>` to approve.

An MCP tool asks for permission like a command: it runs in `all`, goes to
the reviewer in `auto`, and asks elsewhere unless a rule covers it in
`configured`. In `plan` the configured rules count in full for it, and a
tool its server marks `readOnlyHint` runs without asking (see
[Plan mode](#plan-mode)). The card shows all the arguments of the call. "Allow
always" writes a rule for the tool name:

```toml
[ai.permissions.github__search_issues]
"*" = "allow"
```

### Hooks

A hook is a program Termide runs around a tool call, declared in
`hooks.toml` at any of the three levels (same merging as MCP servers). It
gets the event as JSON on standard input and answers with JSON on standard
output, and understands the fields of Claude Code's `PreToolUse` and
`PostToolUse` hooks too (see below):

```toml
[no-force-push]
event = "before_tool_call"      # or after_tool_call
tools = ["shell"]                # patterns; every tool when absent
command = "scripts/guard.sh"    # run in the panel's directory
timeout_secs = 30
```

Before a call the input is `{"event","hook","cwd","tool","arguments"}`. The
program may print `{"decision": "block", "reason": "…"}` to skip the call
(the reason goes to the model), `{"decision": "allow"}` to run it without the
mode's permission prompt (your `deny` rules still refuse it, and an `ask`
rule or an edit under `.git` still asks, as in Claude Code), or `{"arguments": {…}}` to run it with other arguments;
no decision, or `"ask"`, leaves the permission rules to decide. Exiting with
code 2 blocks too, with standard error as the reason. After a call the input
holds the arguments the call ran with, as a hook before it rewrote them, and
also carries `"result": {"text", "is_error"}`, and `{"text": "…"}` rewrites
what the model sees; exit code 2 turns the result into an error with
standard error as its text. Hooks run in name order before the permission
rules; a hook that fails in any other way, or exceeds its timeout, is logged
and ignored, so a broken hook never stops the agent; so is an answer on
standard output longer than 1 MiB, and standard error past 1 MiB is dropped. A hook runs in a process
group of its own, killed at its timeout, or half a second after the hook exits
if something it left running still holds its output. Arguments a hook
rewrites go back through plan mode and the tools switched off in the
session, so a rewrite gets no call past them. Hooks run around the calls of
the panel's subagents and of `termide --prompt` too.

Claude Code's names come alongside Termide's own. The input also carries
`hook_event_name` (`PreToolUse` or `PostToolUse`), `tool_name`, `tool_input`,
`tool_use_id` and, after a call, `tool_response` (`{"text", "is_error"}`).
Before a call the answer may be
`{"hookSpecificOutput": {"permissionDecision": "deny", "permissionDecisionReason": "…"}}`
(likewise `"allow"`; `"ask"` and `"defer"` leave the rules to decide), with
`"updatedInput": {…}` for other arguments; the older top-level `"approve"`
means `"allow"`. After a call, `{"decision": "block", "reason": "…"}` turns the
result into an error with the reason as its text, and
`{"hookSpecificOutput": {"updatedToolOutput": "…"}}` rewrites it. The tool
names are Termide's (`shell`, `edit`, …), not Claude Code's.

A project's hook waits for approval as a project's MCP server does: the panel
says so when it opens, it does not run until `/trust <name>`, and the approval
holds while its command, arguments, event, tools and timeout stay as they were; it then runs from
the next run on. As for a server, `/trust <name>` approves the hook as it was
last shown; one changed since is shown again instead. A project can neither switch off nor replace a hook of the
configuration level: one of yours may be a guard.

### Command shims

A shim is an executable in `shims/` named after a command. When the built-in
agent runs a shell command, `shims/` is prepended to the `shell` tool's `PATH`,
so a shim shadows the real command — including inside a pipeline
(`… | grep …`). It is the token-saving layer you extend by hand: a `shims/grep`
that runs a leaner search, a `shims/cat` that trims noise, each printing a
compact result the model reads. (The `shell` tool also cleans output on its own;
a shim is the part you control.)

```sh
#!/bin/sh
# ~/.config/termide/ai/shims/rg  (chmod +x)
# Cap ripgrep at a few matches per file, then hand the rest to the real one.
exec /usr/bin/rg --max-count 5 "$@"
```

Because a shim runs silently on every matching command, only the configuration
level's `shims/` is honoured — never a project's or the working directory's, so
a checkout cannot plant one. A shim is a normal executable in any language; call
the real tool by its absolute path (or `PATH= command <tool>`) to avoid calling
itself. External (ACP) agents run their own commands and are not shimmed.

### Project instructions

The agent reads `AGENTS.md` (or `CLAUDE.md` in the same directory) from every
directory between the filesystem root and the panel's working directory,
most specific last, so the panel directory's file outranks the project's. The
project root's file is included even when the panel works outside it. Put
your conventions there and the agent follows them; global rules go into the
template, the default agent's `AGENT.md`, itself. Files over 32 KiB are skipped.

## Session history

Every session is written to a log in JSON Lines, one file per session, under
`ai/sessions/<path of the panel's directory>/` in the Termide configuration
directory, beside the agents. Next to the logs, `summaries.json` keeps what
the session lists show of each (title, date, the `⏸` mark), so listing
reads only the logs changed since; it is a cache, safe to delete, and is
written again. The log records the model and the agent the
session started with and every switch, so a reopened session continues on
the model and as the agent it last used. When a session approaches the
model's context window, the agent replaces the older part with a summary it
writes itself and keeps the recent messages verbatim; the panel says when this
happens, and `/compact` does it on request (see
[Service prompts](#service-prompts)). `/undo` and a rewind write a `rewind`
entry: the log keeps every message, but the branch continues from before the
undone request, on reopening too.

When Termide reopens a saved layout, the agent panel comes back with it and
continues the session it was in, on that session's model and as its agent. If
the log has been
deleted the panel starts a fresh session; if no model is configured any more
the panel is left out of the layout.

## From the command line

`termide --prompt "<prompt>"` runs one agent task without opening the UI and
prints the answer to stdout, then exits. It is the panel's agent — the same
`ai` directory, agents and permission rules, and the tools that need no panel
— driven headless, for scripts, pipelines and CI.

```
termide --prompt "summarise what changed in src/main.rs"
git diff | termide --prompt -          # read the prompt from stdin
termide --prompt "run the tests and report failures" --agent runner
```

The answer is the only thing on stdout, so it pipes cleanly; tool activity
and errors go to stderr. `--agent` picks one of the defined agents, the
default agent otherwise. The exit code is `0` on success, `1` on failure and
`130` when interrupted.

For a machine-readable result, add `--output json`: instead of streaming, it
prints one JSON object at the end with the answer, the token usage, the tool
calls the run made and its status. `--output stream-json` instead prints one
JSON object per line as the run unfolds — a `tool_use` and `tool_result` for
each tool, a `message` for each answer, and a final `result` line carrying the
same fields as `json` — for a caller that follows a long run live. Each line
has `elapsed_ms`, the time since the run began, and a `tool_result` has the
tool's `output`, its first 2000 characters. The model's reasoning comes as
`thinking` lines while it is written, in whole lines of about 4000
characters, so a run killed mid-call still leaves it in the log, and a call's arguments past 4000 characters come
the same way as `tool_input` lines; a call cut
for going round in circles adds a `loop` line with the `thoughts` it kept
returning to and whether it is `retrying`, and a reply that ends at the
output limit with nothing in it adds a `cut_off` line, and one whose tool call the
server could not parse a `malformed_call` line. `usage` counts the last answer's
tokens, `usage_total` the whole run's.

```
termide --prompt "count the TODOs in src" --output json
# {"ok":true,"answer":"7","stop_reason":"stop","model":"…","provider":"…",
#  "usage":{"input":…,"output":…,"cache_read":…,"cache_write":…},
#  "usage_total":{…},"elapsed_ms":…,
#  "tools":[{"name":"shell","subject":"rg -c TODO src","error":false}],"error":null}
```

No one is watching to answer a permission card, so a headless run does only
what the rules and the mode already allow: anything that would ask is refused
with a reason the model reads. In the default `auto` mode the reviewer decides
what the rules leave open, and a call it cannot decide is refused; in
`configured`, add `allow` rules for the exact commands and paths the task
needs, or set `mode = "all"` for unattended work. In plan mode the agent only
looks and everything else is refused; its plan is the answer, with no one to
accept it and have it carried out. There are no terminal sessions either:
`shell` runs each command on its own, without `session` and `background`, and
`terminals` is not offered; nor is `checklist`, which has no panel to show it.
The tools that need a panel or someone to answer are left out too:
`question`, the `suggest_*` tools, `start_session`, `sessions`,
`send_message`, `jobs` and `debug`. A headless run hands no work to another
session.

On a CLI-agent connection (`claude_code`, `codex`, `gemini_cli`), or with an
agent whose `AGENT.md` names a `command`, the task runs in that agent's own
loop over ACP, as it would in a panel: Claude Code takes termide's prompt and
tools in place of its own, signed in with its own login, and the connection's
`model` (for a `command` agent, the `model` its `AGENT.md` names) is picked
before the task goes out. The output is the same, with
`provider` `acp` in the result. The agent's own permission requests that the
rules leave open are refused like everything else.

`termide --recall "<query>"` runs the [recall](#recall) search without the UI
and prints the results — the text the agent would read — or, with
`--output json`, one object with the results (and the solver's answer when it
is on). It exits `1` when nothing is found. Another agent can call it through
its shell, and it shows quickly what `recall` finds for a question.

```
termide --recall "why did we drop tokio"
termide --recall "compaction summary" --output json
```
