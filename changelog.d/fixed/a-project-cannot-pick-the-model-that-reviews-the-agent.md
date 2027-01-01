- **A project cannot pick the model that reviews the agent**: a repository's
  `.termide/config.toml` could name the model that checks the agent's calls in
  `auto` mode, and so let through what yours would stop. `[ai.auto_reviewer]`
  and a connection's `reviewer` now count only in the global settings; found
  in a project, they are ignored with a line in the log.
