# Task: seyal-core window management operations (M03) — owner: codex, worktree worktrees/core-mux, branch core-mux
Read AGENTS.md, docs/adr/0002-agent-native-api.md, crates/seyal-core/src/layout.rs and the layout actions in runtime.rs.
Extend layout.rs (pure, unit-tested) and its actions (add specs + arms; keep the file organized; new `src/layout_api.rs` for arms is fine) for:
MUX-002 named sessions (rename; stable ids), MUX-006 focus directional/next/prev with wrap option, MUX-008 resize (cells or percentage) and balance,
MUX-009 move/swap/reorder panes preserving processes, MUX-013 move pane to another tab / tab to another workspace, MUX-015 tab navigation + reorder + rename,
MUX-017 workspace grouping (collapse flag; close needs explicit intent), MUX-018 detach vs close vs terminate semantics with confirm flag for active/last,
MUX-019 undo close (bounded retention: keep the session alive for N seconds, `pane.reopen`), MUX-020 close others, MUX-021 last-tab behavior setting,
MUX-030 titles (manual override/reset), MUX-034..041 layouts (BSP insertion schemes, split rotation, master-stack with ratio, scrolling columns,
free-float snap to halves/corners/restore previous topology, percentage resize presets honoring minimum sizes), MUX-043 named layout templates
(save/list/load/delete/export JSON reusing existing panes), MUX-044 workspace quick slots 1-9, MUX-047/048 multifocus membership + explicit broadcast
only to selected visible non-minimized panes. Normalized-rect math stays in core (clients just draw). Persist via the existing layout state file.
Settings keys you need go into settings.rs DEFS. Tests: unit tests in layout.rs + tests/layout_ops.rs via Runtime::call. Run cargo test --release,
clippy -D warnings, fmt. Update backlog CSV status ("Partial: ...") only for ids really tested. Commit small on branch core-mux. Final note <= 12 lines.
