# MCP surface (design note)

Problem: a real Claude (haiku, `--strict-mcp-config`) asked to "open a new pane that runs echo hi from claude" answered
that Seyal exposes no tool that creates a pane. Cause: `seyal-term --mcp` listed 519 tools (~153 KB), and some generated
schemas were invalid JSON Schema (`"type": "any"`).

Options: (a) keep one tool per action and rely on client-side tool search; (b) curated high-level tools + escape hatches;
(c) a single `seyal_call`. Chosen: (b). A short sharp list is what models choose from reliably; `seyal_actions_search`
and `seyal_call` keep the long tail reachable without listing it; the `full` profile remains a setting.

Result: 21 tools (11 KB), every schema valid (test). Setting `mcp.profile = curated|full`, `mcp.tools_allow`,
`mcp.tools_deny`; env `SEYAL_MCP_PROFILE` overrides.

Verification (real `claude -p --model haiku --mcp-config … --strict-mcp-config --allowedTools mcp__seyal`, private service):
- before (519 tools): "seyal exposes no tool that creates a pane" (fell back to a headless session).
- curated v1: opened a pane but typed `echo hi from claude\n` with a literal backslash-n (model double-escaped), so the
  command never ran. Fix: `seyal_pane_new` takes `submit: true` (press Enter) and the description says not to put \n in text.
- curated v2: 2 of 2 runs opened the pane, the command ran, and the model reported "hi from claude".
