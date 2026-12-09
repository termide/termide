"""What the stand-in ACP adapters beside this file share: JSON-RPC over
stdin/stdout, requests to the client and the wait for their answers, text
streamed a word at a time, and the demo task's edit, as mock-llm/server.py
plays it. Each adapter answers the protocol's methods in its own words and
hands the rest to `serve`. Standard library only.
"""

import json
import os
import sys
import threading
import time

# The demo project's edit and test run.
OLD = "            rows.append((item.sku, item.name, item.on_hand, item.reorder_point))\n"
NEW = (
    "            critical = item.on_hand <= item.reorder_point // 4\n"
    "            rows.append((item.sku, item.name, item.on_hand, item.reorder_point, critical))\n"
)
REPORT = "inventory/report.py"
TESTS = "python3 -m unittest -q"

CHUNK_DELAY = 0.04

_out_lock = threading.Lock()
_replies = {}
_replies_cv = threading.Condition()
_next_id = 1000
_prompts = 0


def send(message):
    message["jsonrpc"] = "2.0"
    with _out_lock:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()


def reply(request_id, result):
    send({"id": request_id, "result": result})


def update(session_id, body):
    send({"method": "session/update", "params": {"sessionId": session_id, "update": body}})


def ask(method, params):
    """Send the client a request and wait for its answer's result."""
    global _next_id
    with _replies_cv:
        _next_id += 1
        request_id = _next_id
    send({"id": request_id, "method": method, "params": params})
    with _replies_cv:
        while request_id not in _replies:
            _replies_cv.wait()
        return _replies.pop(request_id)


def note(line):
    """What it was sent, a line at a time, for the TUI harness to check:
    only when $MOCK_ACP_LOG names a file, so the recordings write nothing."""
    path = os.environ.get("MOCK_ACP_LOG")
    if path:
        with open(path, "a") as log:
            log.write(line.replace("\n", " ")[:200] + "\n")


def words(text):
    out, cur = [], ""
    for ch in text:
        cur += ch
        if ch in " \n":
            out.append(cur)
            cur = ""
    if cur:
        out.append(cur)
    return out


def stream(session_id, kind, text):
    for piece in words(text):
        update(session_id, {"sessionUpdate": kind, "content": {"type": "text", "text": piece}})
        time.sleep(CHUNK_DELAY)


def text_content(text):
    return [{"type": "content", "content": {"type": "text", "text": text}}]


def prompt(params, request_id, run_task, hit_limit):
    """Play the task for the first prompt and the used-up limit for any
    later one, off the reading thread so that the client's answers to
    `ask` still come in."""
    global _prompts
    _prompts += 1
    work = run_task if _prompts == 1 else hit_limit
    threading.Thread(target=work, args=(params.get("sessionId"), request_id), daemon=True).start()


def serve(handle):
    """Read the client's messages until stdin closes. An answer goes to the
    `ask` waiting for it; a request or notification to
    `handle(method, request_id, params)`, which tells whether it took it; a
    request it did not take gets an empty result."""
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except ValueError:
            continue
        method = message.get("method")
        request_id = message.get("id")
        if method is None:
            if request_id is not None:
                with _replies_cv:
                    _replies[request_id] = message.get("result")
                    _replies_cv.notify_all()
            continue
        if not handle(method, request_id, message.get("params") or {}) and request_id is not None:
            reply(request_id, {})
