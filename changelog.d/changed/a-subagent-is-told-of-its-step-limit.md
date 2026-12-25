- **A subagent is told of its step limit.** It used to be cut off without
  warning, often before it wrote its result down. Its task now names the limit,
  and near the end it is told how many steps are left, to save what it has and
  answer; Claude Code reads this in the results of its tools.
