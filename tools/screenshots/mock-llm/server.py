#!/usr/bin/env python3
"""Deterministic OpenAI-compatible endpoint for the screenshot recordings.

Serves `GET /v1/models` and a streamed `POST /v1/chat/completions` that plays
a fixed conversation: the step is chosen by how many tool results the request
already carries, so every recording sees the same turns in the same order.
Standard library only; listens on loopback and never makes a request itself.

The second argument picks the server it stands in for (`server.py PORT
FLAVOR`): the default reports its window as vLLM does; `llamacpp` reports
none, names its one model by its `--alias`, and streams its prompt-processing
progress when asked (`return_progress`), its cache growing turn by turn;
`omlx` lists several models with their windows and streams the progress too;
`openrouter` lists a gateway's models with their names and windows
(`context_length`), streams the reasoning as `reasoning`, has no progress to
give, and caches Anthropic's models only when the request asks
(`cache_control`), as OpenRouter does; `deepseek` refuses a request with tools
whose earlier answers lack their `reasoning_content`, as DeepSeek's API does.
OpenRouter is reached by name, so its recordings map `openrouter.ai`
to loopback and serve it on port 80 (see env/local-server-scene.sh).
"""

import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODEL = "qwen3-coder-30b-a3b"
CONTEXT_WINDOW = 65536
FLAVOR = "default"

# The models each flavor lists; the first is the one a request without a
# model gets. llama.cpp serves the one model it loaded; omlx every one in its
# model directory, with its window.
MODELS = {
    "default": [{"id": MODEL, "object": "model", "max_model_len": CONTEXT_WINDOW}],
    "deepseek": [{"id": "deepseek-flash", "object": "model"}],
    "llamacpp": [
        {
            "id": "qwen3.6-35b-a3b",
            "object": "model",
            "owned_by": "llamacpp",
            "meta": {"n_ctx_train": 262144},
        }
    ],
    "omlx": [
        {"id": m, "object": "model", "owned_by": "omlx", "max_model_len": 262144}
        for m in (
            "Qwen3.8-Flash-Next-oQ4e-mtp",
            "Qwen3.8-27B-oQ6",
            "GLM-5.2-Air-oQ4",
            "gemma-4-31b-it-oQ4",
        )
    ],
    "openrouter": [
        {"id": i, "name": n, "context_length": w}
        for i, n, w in (
            ("anthropic/claude-haiku-5", "Anthropic: Claude Haiku 5", 200000),
            ("anthropic/claude-opus-5.5", "Anthropic: Claude Opus 5.5", 1000000),
            ("anthropic/claude-sonnet-5", "Anthropic: Claude Sonnet 5", 1000000),
            ("deepseek/deepseek-v4", "DeepSeek: DeepSeek V4", 163840),
            ("google/gemini-3.5-flash", "Google: Gemini 3.5 Flash", 1048576),
            ("google/gemini-4-pro-preview", "Google: Gemini 4 Pro Preview", 1048576),
            ("moonshotai/kimi-k3", "MoonshotAI: Kimi K3", 262144),
            ("openai/gpt-6-luna", "OpenAI: GPT-6 Luna", 400000),
            ("openai/gpt-6.1-sol", "OpenAI: GPT-6.1 Sol", 400000),
            ("qwen/qwen3.6-35b-a3b", "Qwen: Qwen3.6 35B A3B", 262144),
            ("qwen/qwen3.8-coder-plus", "Qwen: Qwen3.8 Coder Plus", 1000000),
            ("z-ai/glm-5.2", "Z.ai: GLM 5.2", 202752),
        )
    ],
}

# The prompt a fresh session sends (system prompt and tool schemas), and the
# prefill speed the progress is paced at, in tokens per second.
PROMPT_BASE = 9400
PREFILL_SPEED = 2600

# One entry per step. `reasoning` and `text` stream as deltas; `tool` ends the
# step with a single tool call. The edit strings must match fixtures exactly.
SCRIPT = [
    {
        "reasoning": "The user wants low-stock items flagged in the reorder "
        "report. I should read the report module first to see how rows are built.",
        "text": "Let me look at how the reorder report is built.",
        "tool": ("read", {"path": "inventory/report.py"}),
    },
    {
        "reasoning": "`reorder_rows` lists every item below its reorder point but "
        "never marks the critical ones. I'll add a `critical` flag for items at "
        "or below a quarter of the reorder point.",
        "text": "The report lists items under their reorder point but does not "
        "mark the critical ones. I'll add a flag for stock at a quarter of the "
        "reorder point or less.",
        "tool": (
            "edit",
            {
                "path": "inventory/report.py",
                "old_string": "            rows.append((item.sku, item.name, item.on_hand, item.reorder_point))",
                "new_string": "            critical = item.on_hand <= item.reorder_point // 4\n"
                "            rows.append((item.sku, item.name, item.on_hand, item.reorder_point, critical))",
            },
        ),
    },
    {
        "reasoning": "Now run the test suite to make sure nothing else depends on the "
        "four-column rows.",
        "text": "Now the tests.",
        "tool": ("shell", {"command": "python3 -m unittest -q"}),
    },
    {
        "reasoning": "",
        "text": "Done. `reorder_rows` now returns a fifth column, `critical`, set when "
        "an item's stock is at or below a quarter of its reorder point, and the "
        "suite passes (6 tests).\n\n"
        "- `inventory/report.py` — the new flag in `reorder_rows`\n"
        "- the CSV export picks it up unchanged, since it writes every column\n\n"
        "Want me to highlight critical rows in the terminal report as well?",
        "tool": None,
    },
]

# A second conversation, played when the user asks to "delegate the stock
# scan": the agent hands a task to a subagent in the background, says
# so, and quotes the subagent's report when it comes back. The subagent
# knows its task by SUBTASK, takes SUBAGENT_DELAY seconds so its row stays in
# sight, and names the model it was asked for, which shows where a side
# model setting sent it.
DELEGATE = "delegate the stock scan"
SUBTASK = "SUBTASK: list the items under their reorder point"
SUBREPORT = "SUBREPORT: 3 items under their reorder point, checked on "
SUBAGENT_DELAY = 4
# A model id answered with a refused key (401), whatever the request.
LOCKED_MODEL = "locked-model"
DELEGATE_SCRIPT = [
    {
        "reasoning": "",
        "text": "I'll hand the stock scan to a subagent.",
        "tool": ("start_session", {"agent": "default", "prompt": SUBTASK, "reply": "later"}),
    },
    {"reasoning": "", "text": "The scan runs in the background.", "tool": None},
]
# Asked to delegate it "and again", the agent hands the scan over once more
# when the first report comes back: that second hand-over is one more
# message passed without the user, which the TUI harness's agent-message-limit
# needs to meet the limit.
AGAIN = "and again"
AGAIN_STEP = {
    "reasoning": "",
    "text": "Once more, in the background.",
    "tool": ("start_session", {"agent": "default", "prompt": SUBTASK, "reply": "later"}),
}
# Asked to delegate it "in a panel" (the TUI harness's delegate-panel), the
# agent hands the scan over to be shown in an agent panel of its own.
IN_PANEL = "in a panel"
IN_PANEL_STEP = {
    "reasoning": "",
    "text": "I'll hand the stock scan to a subagent in a panel.",
    "tool": ("start_session", {"agent": "default", "prompt": SUBTASK, "show": "panel"}),
}

# Asked to delegate it "on another model" (the TUI harness's delegate-route),
# the agent names a model for the subagent off its role's route, which the
# user is asked about first.
ELSEWHERE = "on another model"
ELSEWHERE_MODEL = "qwen3-coder-asked"
ELSEWHERE_STEP = {
    "reasoning": "",
    "text": "I'll hand the stock scan to a subagent on another model.",
    "tool": (
        "start_session",
        {"agent": "default", "prompt": SUBTASK, "reply": "later", "model": ELSEWHERE_MODEL},
    ),
}

# Asked to "fork the stock scan" (the TUI harness's fork-background), the
# agent hands the scan over to a copy of its session run out of sight, whose
# answer comes back later. The copy knows the conversation: its report says
# whether it saw the user's request, and on which model it ran.
FORK = "fork the stock scan"
FORKTASK = "FORKTASK: count the items under their reorder point"
FORKREPORT = "FORKREPORT: "
FORK_SCRIPT = [
    {
        "reasoning": "",
        "text": "I'll fork the stock scan.",
        "tool": (
            "start_session",
            {"context": "fork", "prompt": FORKTASK, "reply": "later", "title": "Stock scan"},
        ),
    },
    {"reasoning": "", "text": "The fork runs in the background.", "tool": None},
]


def fork_step(done, users, model):
    last = users[-1] if users else ""
    if FORKREPORT in last:
        found = last[last.index(FORKREPORT) + len(FORKREPORT) :].split(".")[0]
        return {"reasoning": "", "text": "The fork is back: " + found + ".", "tool": None}
    if FORKTASK in last:
        time.sleep(SUBAGENT_DELAY)
        seen = "saw" if any(FORK in u for u in users[:-1]) else "missed"
        text = FORKREPORT + seen + " the request, on " + model + "."
        return {"reasoning": "", "text": text, "tool": None}
    return FORK_SCRIPT[min(done, len(FORK_SCRIPT) - 1)]


# A third, played when the user asks to "break the count" in a Cargo project
# (the TUI harness's agent-lsp-errors): the agent makes a number a string,
# then repeats what the edit's result said of the language server's errors.
BREAK = "break the count"
LSP_NOTE = "The language server reports"
BREAK_SCRIPT = [
    {
        "reasoning": "",
        "text": "I'll make the count a string.",
        "tool": (
            "edit",
            {
                "path": "src/main.rs",
                "old_string": "let count: u32 = 3;",
                "new_string": 'let count: u32 = "three";',
            },
        ),
    },
]


# The same with a mistake only rustc finds, in a project whose check is slow
# (agent-lsp-late-errors): the agent reads the file until a result brings the
# errors that came after the edit's, and repeats them.
LATE_BREAK = "use the count twice"
LATE_NOTE = "The language server has checked"
LATE_READS = 30


def late_break_step(done, messages):
    if done == 0:
        edit = {
            "path": "src/main.rs",
            "old_string": "let count: u32 = 3;",
            "new_string": "let count = String::new();\n    drop(count);",
        }
        return {"reasoning": "", "text": "I'll use it twice.", "tool": ("edit", edit)}
    note = lsp_echo(messages, LATE_NOTE)
    if LATE_NOTE in note["text"] or done > LATE_READS:
        return note
    time.sleep(1)
    return {"reasoning": "", "text": "", "tool": ("read", {"path": "src/main.rs"})}


# A fourth, played when the user asks to "message the other panel" (the TUI
# harness's agent-send-message): the agent sends another panel a message,
# which asks the user, then says how it went.
MESSAGE = "message the other panel"
MESSAGE_SCRIPT = [
    {
        "reasoning": "",
        "text": "I'll tell the other panel.",
        "tool": (
            "send_message",
            {"to": "1a2b3c4d", "kind": "info", "text": "The reorder report is done."},
        ),
    },
    {"reasoning": "", "text": "The message is dealt with.", "tool": None},
]


# A fifth, played when the user asks to "write the stock notes" (the TUI
# harness's agent-artifact-card): the agent writes a Markdown file, whose
# block gets the card that opens it in the Markdown viewer.
NOTES = "write the stock notes"
NOTES_SCRIPT = [
    {
        "reasoning": "",
        "text": "I'll write the notes down.",
        "tool": (
            "write",
            {
                "path": "notes/stock-notes.md",
                "content": "# Stock notes\n\nThree items are under their reorder point.\n",
            },
        ),
    },
    {"reasoning": "", "text": "The notes are written.", "tool": None},
]


# A sixth, played when the user asks to "keep a checklist" (the TUI
# harness's agent-checklist): the agent writes its checklist, ticks a step,
# then says whether the end-of-request note reminded it of the list.
CHECKLIST = "keep a checklist"
CHECKLIST_NOTE = "Your checklist (keep it current with `checklist`)"


def checklist_step(done, messages):
    steps = ["Read the report", "Flag the critical items", "Run the tests"]

    def items(finished):
        return [
            {
                "text": text,
                "status": "done" if i < finished else "in_progress" if i == finished else "pending",
            }
            for i, text in enumerate(steps)
        ]

    if done == 0:
        return {"reasoning": "", "text": "A checklist first.", "tool": ("checklist", {"items": items(0)})}
    if done == 1:
        return {"reasoning": "", "text": "One step done.", "tool": ("checklist", {"items": items(2)})}
    reminded = any(CHECKLIST_NOTE in content_of(m) for m in messages)
    return {"reasoning": "", "text": "Reminded: %s." % ("yes" if reminded else "no"), "tool": None}


# A seventh, played when the user asks to "debug the stock server" (the TUI
# harness's agent-debug-approval): the agent starts a debug command the
# project's commands.toml brings, then repeats the first line of the answer.
DEBUG = "debug the stock server"


def debug_step(done, messages):
    if done == 0:
        return {
            "reasoning": "",
            "text": "I'll start it under the debugger.",
            "tool": ("debug", {"action": "start", "command": "debug-stock"}),
        }
    answers = [m.get("content") or "" for m in messages if m.get("role") == "tool"]
    text = answers[-1] if answers else ""
    if isinstance(text, list):
        text = "".join(part.get("text", "") for part in text if isinstance(part, dict))
    return {"reasoning": "", "text": "Debug: " + text.splitlines()[0], "tool": None}


# An eighth, played when the user asks to "ask the delegates" (the TUI
# harness's agent-question-sibling): the agent hands two tasks over side by
# side and waits for both; one delegate asks the user a question, the other
# reports while that question is still on screen. The agent then says what
# the asking delegate made of the answer.
ASK_DELEGATES = "ask the delegates"
QTASK = "QTASK: ask the user which store to scan first"


def ask_delegates_step(done, messages):
    if done == 0:
        return {
            "reasoning": "",
            "text": "Two delegates at once.",
            "tools": [
                ("start_session", {"agent": "default", "prompt": QTASK}),
                ("start_session", {"agent": "default", "prompt": SUBTASK}),
            ],
        }
    for message in messages:
        text = content_of(message)
        if message.get("role") == "tool" and "Store answer: " in text:
            found = text[text.index("Store answer: ") :].split(".")[0]
            return {"reasoning": "", "text": "Delegates back. " + found + ".", "tool": None}
    return {"reasoning": "", "text": "Delegates back. Store answer: nothing.", "tool": None}


def asking_delegate_step(done, messages):
    """The delegate of QTASK: asks, then reports what came back."""
    if done == 0:
        return {
            "reasoning": "",
            "text": "Asking.",
            "tool": (
                "question",
                {
                    "questions": [
                        {
                            "question": "Which store first?",
                            "options": [{"label": "North"}, {"label": "South"}],
                        }
                    ]
                },
            ),
        }
    text = " ".join(content_of(m) for m in messages if m.get("role") == "tool")
    outcome = "dismissed" if "dismissed" in text else "South" if "South" in text else "North" if "North" in text else "?"
    return {"reasoning": "", "text": "Store answer: %s." % outcome, "tool": None}


def lsp_echo(messages, start=LSP_NOTE):
    """The final step of BREAK: the first lines of the LSP note in a result."""
    for message in messages:
        if message.get("role") != "tool":
            continue
        text = message.get("content") or ""
        if isinstance(text, list):
            text = "".join(part.get("text", "") for part in text if isinstance(part, dict))
        if start in text:
            note = text[text.index(start) :].splitlines()
            return {"reasoning": "", "text": "LSP: " + " | ".join(note[:2]), "tool": None}
    return {"reasoning": "", "text": "LSP: nothing reported", "tool": None}


def content_of(message):
    return json.dumps(message.get("content"))


# Pacing: a visible spinner and a believable tokens-per-second figure.
CHUNK_DELAY = 0.04
PREFILL_DELAY = 0.6


def words(text):
    out, cur = [], ""
    for ch in text:
        cur += ch
        if ch == " ":
            out.append(cur)
            cur = ""
    if cur:
        out.append(cur)
    return out


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("mock-llm: " + (fmt % args) + "\n")

    def send_json(self, obj, status=200):
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.rstrip("/").endswith("/models"):
            self.send_json({"object": "list", "data": MODELS[FLAVOR]})
        else:
            self.send_json({"error": {"message": "not found"}}, 404)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        request = json.loads(self.rfile.read(length) or b"{}")
        if not self.path.rstrip("/").endswith("/chat/completions"):
            self.send_json({"error": {"message": "not found"}}, 404)
            return
        messages = request.get("messages", [])
        if request.get("model") == LOCKED_MODEL:
            # A connection whose key is refused: the TUI harness's
            # agent-failure-other-connection scenario moves off it.
            self.send_json({"error": {"message": "Incorrect API key provided"}}, 401)
            return
        answers = [m for m in messages if m.get("role") == "assistant"]
        if FLAVOR == "deepseek" and request.get("tools"):
            if any("reasoning_content" not in m for m in answers):
                error = "The `reasoning_content` in the thinking mode must be passed back to the API."
                self.send_json({"error": {"message": error}}, 400)
                return
        if not request.get("tools"):
            # A service call (title, compaction, judge): a short plain answer.
            # The /goal judge is told it is one in its system prompt
            # (agent-core's goal.md) and gets the verdict it waits for.
            system = " ".join(
                str(m.get("content")) for m in messages if m.get("role") == "system"
            )
            if "judge of an autonomous coding session" in system:
                text = "DONE\nCritical items are flagged and the 6 tests pass."
            else:
                text = "Flag low-stock items in the reorder report"
            step = {"reasoning": "", "text": text, "tool": None}
        else:
            done = sum(1 for m in messages if m.get("role") == "tool")
            step = SCRIPT[min(done, len(SCRIPT) - 1)]
            users = [content_of(m) for m in messages if m.get("role") == "user"]
            model = request.get("model") or MODELS[FLAVOR][0]["id"]
            # Only the user's request says DELEGATE: the subagent's task does
            # not, though the report back may repeat the task.
            main = any(DELEGATE in u for u in users)
            if FLAVOR == "deepseek" and len(users) > 1:
                # The TUI harness's agent-reasoning-demanded.
                step = {
                    "reasoning": "",
                    "text": "All %d answers came with their reasoning." % len(answers),
                    "tool": None,
                }
            elif any(FORK in u for u in users):
                step = fork_step(done, users, model)
            elif any(BREAK in u for u in users):
                step = BREAK_SCRIPT[done] if done < len(BREAK_SCRIPT) else lsp_echo(messages)
            elif any(LATE_BREAK in u for u in users):
                step = late_break_step(done, messages)
            elif any(DEBUG in u for u in users):
                step = debug_step(done, messages)
            elif any(ASK_DELEGATES in u for u in users):
                step = ask_delegates_step(done, messages)
            elif any(QTASK in u for u in users):
                step = asking_delegate_step(done, messages)
            elif any(CHECKLIST in u for u in users):
                step = checklist_step(done, messages)
            elif any(NOTES in u for u in users):
                step = NOTES_SCRIPT[min(done, len(NOTES_SCRIPT) - 1)]
            elif any(MESSAGE in u for u in users):
                step = MESSAGE_SCRIPT[min(done, len(MESSAGE_SCRIPT) - 1)]
            elif not main and any("SUBTASK" in u for u in users):
                time.sleep(SUBAGENT_DELAY)
                step = {"reasoning": "", "text": SUBREPORT + model + ".", "tool": None}
            elif main:
                handed = sum(1 for m in messages if "SUBTASK" in json.dumps(m.get("tool_calls")))
                if any(AGAIN in u for u in users) and handed == 1 and any(
                    "SUBREPORT" in u for u in users
                ):
                    step = AGAIN_STEP
                elif any(AGAIN in u for u in users) and handed == 2 and (
                    sum(1 for u in users if "SUBREPORT" in u) < 2
                ):
                    step = {"reasoning": "", "text": "Waiting for the second scan.", "tool": None}
                elif any("SUBREPORT" in u for u in users):
                    report = next(u for u in users if "SUBREPORT" in u)
                    found = report[report.index("checked on ") :].split(".")[0]
                    step = {
                        "reasoning": "",
                        "text": "The subagent is back: 3 items, " + found + ".",
                        "tool": None,
                    }
                elif done == 0 and any(IN_PANEL in u for u in users):
                    step = IN_PANEL_STEP
                elif done == 0 and any(ELSEWHERE in u for u in users):
                    step = ELSEWHERE_STEP
                else:
                    step = DELEGATE_SCRIPT[min(done, len(DELEGATE_SCRIPT) - 1)]
        kwargs = request.get("chat_template_kwargs") or {}
        if kwargs.get("enable_thinking") is False:
            step = dict(step, reasoning="")
        self.model = request.get("model") or MODELS[FLAVOR][0]["id"]
        # Which model each call asked for, read by the TUI harness's
        # `mock-llm-asked` step.
        kind = "tools" if request.get("tools") else "service"
        sys.stderr.write("mock-llm: asked %s (%s)\n" % (self.model, kind))
        sys.stderr.flush()
        self.caches = not (
            FLAVOR == "openrouter"
            and self.model.startswith("anthropic/")
            and "cache_control" not in request
        )
        self.stream(step, messages, request.get("return_progress") is True)

    def chunk(self, delta=None, finish=None, usage=None, progress=None):
        obj = {
            "id": "chatcmpl-demo",
            "object": "chat.completion.chunk",
            "created": 1767225600,
            "model": getattr(self, "model", MODEL),
            "choices": [] if usage else [{"index": 0, "delta": delta or {}, "finish_reason": finish}],
        }
        if usage:
            obj["usage"] = usage
        if progress:
            obj["prompt_progress"] = progress
        data = ("data: " + json.dumps(obj) + "\n\n").encode()
        self.wfile.write(b"%x\r\n%s\r\n" % (len(data), data))
        self.wfile.flush()

    def stream(self, step, messages, progress):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        prompt = PROMPT_BASE + 180 * len(messages)
        # What the previous request of the conversation left in the cache: all
        # of it but the messages added since.
        cache = PROMPT_BASE + 180 * max(len(messages) - 2, 0) if len(messages) > 2 else 0
        if not self.caches:
            cache = 0
        if FLAVOR in ("default", "deepseek"):
            prompt, cache = 2400 + 180 * len(messages), 0
            time.sleep(PREFILL_DELAY)
        elif FLAVOR == "openrouter":
            time.sleep(PREFILL_DELAY)
        else:
            started = time.monotonic()
            processed = cache
            while processed < prompt:
                time.sleep(0.25)
                processed = min(prompt, processed + PREFILL_SPEED // 4)
                if progress:
                    elapsed = int((time.monotonic() - started) * 1000)
                    self.chunk(
                        {},
                        progress={
                            "total": prompt,
                            "cache": cache,
                            "processed": processed,
                            "time_ms": elapsed,
                        },
                    )
        produced = 0
        self.chunk({"role": "assistant", "content": ""})
        reasoning = "reasoning" if FLAVOR == "openrouter" else "reasoning_content"
        for piece in words(step["reasoning"]):
            self.chunk({reasoning: piece})
            produced += 1
            time.sleep(CHUNK_DELAY)
        for piece in words(step["text"]):
            self.chunk({"content": piece})
            produced += 1
            time.sleep(CHUNK_DELAY)
        # A step makes one call (`tool`) or several side by side (`tools`).
        calls = step.get("tools") or ([step["tool"]] if step.get("tool") else [])
        if calls:
            self.chunk(
                {
                    "tool_calls": [
                        {
                            "index": i,
                            "id": "call_%d_%d" % (len(messages), i) if i else "call_%d" % len(messages),
                            "type": "function",
                            "function": {"name": name, "arguments": json.dumps(args)},
                        }
                        for i, (name, args) in enumerate(calls)
                    ]
                },
                finish="tool_calls",
            )
            produced += 20 * len(calls)
        else:
            self.chunk({}, finish="stop")
        usage = {"prompt_tokens": prompt, "completion_tokens": produced * 2}
        if cache:
            usage["prompt_tokens_details"] = {"cached_tokens": cache}
        self.chunk(usage=usage)
        data = b"data: [DONE]\n\n"
        self.wfile.write(b"%x\r\n%s\r\n0\r\n\r\n" % (len(data), data))
        self.wfile.flush()


def main():
    global FLAVOR
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 10000
    FLAVOR = sys.argv[2] if len(sys.argv) > 2 else "default"
    if FLAVOR not in MODELS:
        sys.exit("mock-llm: flavor default, deepseek, llamacpp, omlx or openrouter, not %r" % FLAVOR)
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()


if __name__ == "__main__":
    main()
