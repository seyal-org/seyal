# Task: seyal-core remaining breadth (M05-M10) — owner: claude, worktree worktrees/core-more, branch core-more
Read AGENTS.md, ADR-0002, docs/security.md and the existing modules (agents_ext, work, remote_ext, script_ext, state_ext). New files + minimal registration. For each id satisfy the acceptance column
(terminal_feature_backlog.csv), mark status only with test evidence; if an id is infeasible/out of scope, mark it "Deferred: <reason>" (e.g. Lua runtime: decide and record in docs/adr/0003 whether to embed Lua or define
the scripting surface as JSON plugin actions + tape — recommend the latter unless cheap and safe; implement the chosen one for SCRIPT-008..011/016/021).
STATE-003/024 history restoration with explicit restored boundary; STATE-005/006/007 native agent resume (provider ids exist) + program resume protocol + detection-based resume rules, safe allowlist, fail closed;
STATE-013 job output matching (regex, bounded); STATE-016 background summary action (concise); STATE-017 scheduling (cron-like, bounded, persisted, never runs destructive things without a stored approval);
STATE-009/025 live handoff/upgrade: design + ADR + the schema/versioned handoff snapshot (no unverified claims);
AGT-018/019/020 integration inventory (what's installed, versions), setup hooks (generate hook config snippets for known agents, never edit user files without confirm), native adapters via the report channel;
AGT-031/032/036/037/038 change attribution (observed by path+time window, never claimed), evidence/review gates (required checks before ship), status disabled mode, conversation thread record, context usage reporting (claimed);
WORK-014/015/019/023/025/026/027/030 handoff with scoped evidence (no credentials), workflow composition (explicit DAG over actions with typed outputs, partial failure), file explorer/preview (authorized, bounded),
repo identity normalization, manual+pull dispatch, opt-in automatic dispatch with safety switches (pause, quiet hours, failure cutoff), ready-to-publish surface (commit/push/PR separate, bound to commit);
SCRIPT-026/027/028/029 version-matched agent skill file install action, compatibility adapters (a CLI shim mapping common pane/agent verbs of other tools onto our actions — name them generically in code: `compat-pane`, `compat-mux`),
action bridge for external UIs; SEC-007/008/010/013/015/017 credential brokerage (scoped env injection from a protected store, never logged), execution isolation (macOS sandbox-exec profile / Linux unshare option, documented limits, disabled
when unsupported — never simulated), resource measurement (per-session CPU/RSS via ps), power efficiency notes/measurements, diagnostics bundle action (redacted), update channels (version check design only; no network by default);
REMOTE-010/015/017/021/024 where feasible without a network transport (SSH service mode, open remote file locally, clipboard via ssh, cross-host composition metadata); others "Deferred" with reason.
No names of other products in code/comments. Tests in crates/seyal-core/tests/more.rs etc. cargo test --release, clippy -D warnings, fmt. Commit small. Final note <= 14 lines.
