# Task: seyal-term UI breadth (M03/M04/M11) — owner: codex, worktree worktrees/term-ui2, branch term-ui2
You own crates/seyal-term/ (core changes only as tiny justified accessors). Read AGENTS.md, ADR-0001/0002, docs/term-keys.md. Everything via registry actions.
Satisfy acceptance (terminal_feature_backlog.csv) and mark status "Partial: ..." only with a test: ACT-005/006/010 text-input and single/multi-choice picker popovers (used by palette, request.create pick/prompt,
`ui.prompt`-style actions from agents; presentation constraints, keyboard + IME), ACT-007/008/012 client targeting + first-answer-wins arbitration + per-client action queue (core adds `client.*` if needed),
ACT-014/015/016/034 key sequences/modes, indexed+custom commands (user keymap file validated; core keybinding registry exists), keymap inspection + presets + conflict diagnostics UI (showkeys/spotlight ACT-038),
ACT-017..021/025 context menus, tab/pane appearance, header/toolbar (minimal, optional), window prefs, ACT-022/035 themes (built-in dark/light + import of a simple theme file; core settings),
ACT-026/027/028 agent status indicators in tab headers + notifications (system notification for blocked/done with suppression when focused), MUX-022/023/024 new window / quick terminal (global
hotkey only if feasible without private APIs; else document) / tear-off view, MUX-026 client-local seen state, MUX-028/029 path insertion + open shell in directory, MUX-031 floating header double-click expand,
MUX-032 focus-follows-pointer option, MUX-033 explicit window-management mode (printable keys + bare Escape reach the child in terminal mode), MUX-042 edge-vs-center drag targets with preview,
MUX-045 scratch group toggle, MUX-046 search all panes with previews (uses core session.search), CORE-007 IME/dead keys, CORE-013..016 font family/size/style settings, fallback, ligature toggle, line height,
CORE-031/037 multifocus copy mode + mouse selection details (word/line, shift-extend), CORE-032 hints (URL/path/hash quick-select overlay), WORK-005/006/007 changes popover, background activity popover and
review sheet from changes.get/job.list/inbox (concise by default, details on demand; distinguish observed vs claimed). Keep PTY throughput >= 70 MiB/s, frame CPU < 4 ms, idle ~0 (--bench). Pure tests; no other products' names in code.
Commit small; final note <= 12 lines with what is not done.
