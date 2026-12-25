- **A finished subagent can be asked for more.** `start_session` with `continue`
  carries on a task that finished, not only one stopped at its step limit, and
  the answer names the id it takes. A `send_message` to such a task is no longer
  left in a log nobody opens: the agent is told to use `continue`.
