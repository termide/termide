- **Delegated tasks run where their role is routed.** An agent's `AGENT.md`
  takes `connection:`, `model:` and `reasoning:`, and `[ai.agents.<name>]` in
  the configuration sets or overrides them (the only way for an agent a
  project defines), so an orchestrator on a strong model hands searches to a
  cheap or local one and reviews to another. Each part comes from the first of
  `[ai.agents.<name>]`, `AGENT.md`, the connection's **Subagents**,
  `[ai.subagents]` and the session's connection; a route to a connection that
  is missing, or to Codex or Gemini CLI, is an error that says so. An agent
  picked in a panel moves it to its route's connection. `start_session` lists
  each agent's route and the connections on offer, and may name another
  `connection`, `model` or `reasoning` for one task: a card asks first —
  **Start**, **Choose…**, **Remember for role** (saved to
  `[ai.agents.<name>]`) or **Don't start** — and with no one there (headless,
  `/loop`, `/goal`) it is refused.
