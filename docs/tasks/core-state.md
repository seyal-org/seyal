# Task: seyal-core persistence/lifecycle/security P0 gaps (M02/M11) — owner: claude, worktree worktrees/core-state, branch core-state
Read AGENTS.md, ADR-0002, docs/security.md, crates/seyal-core/src/{runtime,server,proto,client,session,jobs,settings,layout,remote_ext,script_ext}.rs, bin/*.
Close these open P0 requirements (acceptance in terminal_feature_backlog.csv; mark "Partial: ..." or "Done: ..." ONLY with test evidence in tests/state.rs etc.):
STATE-004 cold restart (restore layout, new shells, panes labelled "restored; original process ended", never claim PID continuity); STATE-008 resume safety
(never replay terminal-output commands; fail closed); STATE-010 server stop/restart (`core.stop {if_idle?, discard?}` with explicit destructive confirm; seyald --stop/--status);
STATE-011/012/014/015 audit jobs vs acceptance (env, exit code/signal preserved, timeout != failure, process-tree TERM->KILL escalation report survivors, detached log retrieval with timestamps+retention) and fix gaps;
STATE-018 per-host monotonic event seq, gap detection (`events.poll` returns `gap:true` + resync snapshot hint), idempotent duplicates; STATE-019 state schema version +
migration + backup + rollback test (old/new file formats); STATE-021 per-user socket discovery (reject group/world-writable dirs, legacy socket migration);
STATE-022 headless create defaults (TERM=xterm-256color, COLORTERM, geometry, no TTY needed; documented); STATE-023 layout revisions + serialized mutations (`expected_revision`
conflict error); SEC-004 `core.info`/docs state that raw PTY cannot enforce tool policy; SEC-006 no telemetry, redaction config for logs/receipts/exports, export+delete actions;
SEC-011 crash containment: a panicking connection/plugin/hook thread must not take down the daemon or other sessions (catch_unwind at boundaries, degraded status action `core.health`);
SEC-020 verb grants: finer scopes (read, input, task, admin, control, approve) with cross-pane/cross-host denied by default for restricted tokens — add `target` restriction to core.restrict;
REMOTE-009 revoke devices/grants (token store exists); REMOTE-019 control/input stays responsive during bulk output (test: flood session while calling actions, assert latency bound);
MUX-025 resize authority per session (`session.resize` takes client id; one owner, takeover action); MUX-027 stale/last-seen state for remote hosts; MUX-016 session picker data action
`session.search {query}` over sessions/tabs/panes/agents with identity; ACT-011 action context (origin/client id in events+audit); ACT-013 keybinding registry in core
(bind/unbind/reset/conflict detection as actions + settings persistence); AGT-001 test launching an arbitrary installed harness argv in PTY (no vendor assumptions);
CORE-022 clipboard policy (remote clipboard writes denied unless setting) + link validation action (`link.validate` http/https/file only); CORE-008 keyboard-mode: ensure
encode_key honors kitty/modifyOtherKeys modes the program negotiated and test with a program that enables them (e.g. printf escape sequences).
Run cd crates/seyal-core && sh scripts/with-zig.sh cargo test --release; clippy -D warnings; fmt. Commit small. Final note <= 12 lines.
