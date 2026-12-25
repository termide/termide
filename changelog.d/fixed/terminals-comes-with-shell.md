- **An agent with `shell` can close its terminals.** `shell` told an agent whose
  `tools` list left `terminals` out to use it, so a terminal it opened could only
  be killed. `terminals` now comes with `shell`, as `jobs` does with
  `start_session`.
