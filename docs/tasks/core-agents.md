# Task: seyal-core agent orchestration features (M05/M06/M07) — owner: claude, worktree worktrees/core-agents, branch core-agents
Read AGENTS.md, docs/adr/0002-agent-native-api.md, docs/security.md, crates/seyal-core/src/{agent,agents_api,runtime,requests,vcs,vcs_api,work,work_api}.rs.
New files (src/agents_ext.rs + tests/agents_ext.rs) plus minimal registration in runtime.rs. Satisfy the acceptance column of these backlog ids
(terminal_feature_backlog.csv), marking "Partial: ..." only for what you really test:
AGT-004 labels; AGT-005 agent read/capture (formats plain/ansi? at least plain with scrollback tail, bounded); AGT-006 send raw keys list;
AGT-010 blocked-agent handling (answer an observed approval prompt only via explicit action, never auto); AGT-011 attach/takeover flag
(human takes control => automation refused until released); AGT-012 focus; AGT-014 program status protocol (OSC-based or `agent.report`
file/socket from inside the pane via env SEYAL_AGENT_* injected at start); AGT-015/016/017 detection manifest (data-driven patterns per kind,
overridable by a JSON file, `agent.explain` returns which pattern matched); AGT-021/022/023/024 subagent aggregation, semantic state vs metadata,
metadata TTL/bounds, rollups; AGT-025 delegation (parent -> child task with result return; depth and fan-out limits); AGT-026 cancellation;
AGT-033/034 wrapper-aware discovery & suspended identity if feasible; AGT-035 presets; AGT-039/040/041 inbox grouping, settle/mark-unread,
queued replies while busy (delivered when idle, never into a human draft); AGT-042/043/044 agent mail (bounded mailboxes, wake, result mail);
AGT-045/046 fan-out attempts in separate worktrees + comparison summary (observed diff stats, never agent claims); AGT-047 review line comments
stored per checkpoint; AGT-050/051 ship preview (commit/push/PR as separate confirmed steps bound to exact commit; conflict recovery report only).
Distinguish claims from observed facts in every result (`source` field). No auto-approval, no invented progress.
Run cd crates/seyal-core && sh scripts/with-zig.sh cargo test --release, cargo clippy --release -- -D warnings, cargo fmt. Commit small. Final note <= 12 lines.
