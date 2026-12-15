# Task: seyal-core remote, scripting, capture (M08/M09, core side) — owner: claude, worktree worktrees/core-remote, branch core-remote
Read AGENTS.md, ADR-0002, docs/security.md, crates/seyal-core/src/{remote,runtime,plugins,jobs,session,settings,server,client,proto}.rs and agents_ext/.
New files + minimal registration in runtime.rs. Satisfy acceptance columns of these backlog ids (mark "Partial: ..." only for what you test; some need
a live ssh server — if `ssh localhost` is unavailable, test argv/state logic and say so, never claim live verification):
REMOTE-001/002/005/006/022 saved host profiles (validated, persisted), independent connections, ssh ControlMaster reuse + keepalive, auth-failure
classification (no prompt loops), host setup check; REMOTE-004/008 ssh bridge to a remote seyald via forwarded unix socket (client side connecting through
`ssh -L`/`-W`); REMOTE-011/012/013 port discovery (parse ss/lsof output) and local/reverse forwards with cleanup on disconnect; REMOTE-014 agent
forwarding off by default, per-host opt-in; REMOTE-020 protocol version negotiation in `core.info`/hello with clear incompatibility errors;
REMOTE-023 resumable verified file copy (checksum, atomic rename, resume offset); REMOTE-028 scoped tokens for devices/agents (random, hashed at rest,
scope-narrowed, expiring, revocable; used by an optional token-authenticated TCP/TLS transport is OUT of scope — just the token store + `core.restrict`
binding via `core.auth {token}` on the existing socket). SCRIPT-001/002/005/006 CLI discoverability (`seyalctl help <action>`, `--json`), headless
lifecycle (`seyald --status/--stop`), explicit resource targeting, run-vs-send-input distinction (`session.run` appends newline and waits for
completion marker using shell integration marks when available); SCRIPT-012 config file validation with line/field errors + reload action;
SCRIPT-014/015/018/019 plugin install/link/unlink from a directory manifest, plugin actions exposed in the registry namespaced `plugin.<name>.<action>`
(executed via argv, no shell, bounded), per-plugin state dir, bounded logs; SCRIPT-022/023 tape: simple declarative workflow file (type/send/wait/sleep/assert)
run through actions + recording from the event log; SCRIPT-024/025 capture: pane text snapshot (plain + ansi) and bounded log capture to file;
CORE-029 capture formats, CORE-021 bell events (`session.bell` event, rate-limited), CORE-011 paste warning policy for multiline/control chars (`session.paste` returns
`needs_confirm` when unsafe), CORE-036 shared paste buffers (named, bounded), CORE-024 clear vs reset actions, CORE-027/028 copy-mode as actions
(cursor move/select/yank over the screen model).
Run cd crates/seyal-core && sh scripts/with-zig.sh cargo test --release, clippy -D warnings, fmt. Commit small. Final note <= 12 lines.
