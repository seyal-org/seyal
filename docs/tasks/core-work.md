# Task: seyal-core work records, tasks board, inbox (M07/M09) — owner: claude, worktree worktrees/core-work, branch core-work
Read AGENTS.md, docs/adr/0002-agent-native-api.md, docs/security.md, and crates/seyal-core/src/{runtime,requests,jobs,vcs_api}.rs for the action pattern.
Implement as NEW files (src/work.rs state+logic with unit tests, src/work_api.rs actions) plus minimal registration lines in runtime.rs
(ACTIONS specs + one dispatch arm). Every capability is an action with scope; persist under the state dir (JSON, atomic write, bounded).
Requirements (see terminal_feature_backlog.csv ids; satisfy each acceptance column): WORK-001/002 work records (objective, owner, links to
sessions/agents/worktrees, close/archive); WORK-003 execution receipts (actor, target, start/end, redacted inputs, exit/uncertain outcome);
WORK-018 uncertain outcome states; WORK-016 artifact registry (path, hash, media type) with WORK-028 content-addressed attachment store with quotas;
WORK-020..022 tasks (todo, plan, doing, verify, review, shipped, done; blocking), atomic claim arbitration (only holder finishes/releases, claim expiry);
WORK-024 independent verification command (human-configured, runs on the task worktree via the existing job runner, timeout, captured result);
WORK-029 task/board events through the existing event log; WORK-004/031 activity inbox grouping blocked/failed/working/done/unknown with dismiss/snooze
(never snooze approvals/blocked); WORK-017 simple search over records/tasks/receipts. Do NOT build dispatch automation (WORK-025..027) beyond a
manual `task.next` that only offers an eligible task. Redact secrets in receipts (keys named token/secret/password/authorization).
Tests: unit tests + tests in crates/seyal-core/tests/work.rs through Runtime::call. Run `cd crates/seyal-core && sh scripts/with-zig.sh cargo test --release`
and cargo clippy -D warnings, cargo fmt. Update the backlog CSV status column ("Partial: ...") only for ids you really tested.
Commit small on branch core-work. Final note <= 12 lines.
