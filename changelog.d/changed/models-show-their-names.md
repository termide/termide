- **Models show their names.** The agent's model pickers and the connection
  settings list a model by the name its endpoint or agent gives it alone —
  Anthropic's `Claude Opus 5` (from the `display_name` the API now gives),
  OpenRouter's `Anthropic: Claude Sonnet 5`, an ACP agent's `Opus` — rather
  than beside its id; a model without a name shows its id, and models that
  share a name add their ids, `Opus · opus[1m]`. The status bar's Model chip
  shows the name too once the model list has been fetched. Only the id is
  saved and sent.
