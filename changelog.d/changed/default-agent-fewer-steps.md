- **The default agent works in fewer steps.** The system prompt now tells it
  not to look up the same fact twice, to script work that repeats across many
  files instead of doing it one by one, to verify a change once with the one
  check that covers it, and to stop when the requirement is met rather than
  polishing what already passed. It also writes in one language with even
  style, keeping another language only for a quoted term, command, code, or
  name. On Terminal-Bench this lifts the default-prompt pass rate across
  local models — Flash-Next 52.8% to 60.7%, Qwen4 59.6% to 65.2%, Qwen3.6
  39.3% to 42.7% — mostly by finishing inside the time budget instead of
  timing out.