# Task: fix confirmed security review findings in seyal-core — owner: claude, worktree worktrees/core-sec, branch core-sec
Fix, with a regression test each (tests/security.rs), then cargo test/clippy -D warnings/fmt:
1. Target restrictions (server.rs gate): a restricted connection must not escape its targets by adding decoy params. Gate on a declared per-action TARGET SCHEMA (which param names are targets for each action, e.g. session/pane/agent/host/path),
   not on `params.contains("session")`. Actions that internally operate on other targets (job.start with pane, flow.run, compat.input, script.subscribe, agent.start with session, history.clear all:true) must either declare their targets
   or be denied for target-restricted connections. Default-deny for target-restricted connections on any action without a declared schema.
2. script.subscribe (and schedule.add, dispatch auto, flow/script.invoke) may only run actions of read/input/task scope that the *creator's connection* could run, and any `control` or sensitive action requires a stored approval request (existing request/approval mechanism)
   evaluated at creation AND bound to the exact action+params; never run `control` actions silently.
3. secret.job grants must bind to the resolved absolute executable path (and optionally hash), not the file name.
4. call_low must run inner actions with the CALLER's scopes+targets (intersection with the ceiling), not a fixed ceiling.
5. script.args (and any file-reading action: files.preview, attachments, context.pack, capture) must confine reads to authorized roots (settings: allowed roots; default the session cwd / repo / state dir), canonicalize and reject symlink escapes.
6. Fix panics in privacy::redact_text and util::scrub on non-ASCII (byte/char index mixups; lowercase length changes): use char-boundary-safe matching (e.g. case-insensitive via char iteration), and never hold a lock across code that can panic;
   make locks recover from poisoning (use a helper that takes the inner value) for redaction state. Add fuzz-ish tests with İ, ß, emoji, combining marks.
7. Bound script.invoke/schedule/flow concurrency: a global worker cap with queueing limit; all `*.wait` timeouts clamped to a max (e.g. 10 min) in one place; invocations cancel/abandon cleanly on timeout (no unbounded detached threads).
8. The scheduler thread must never run blocking actions inline: run each schedule firing on the bounded worker pool, with per-schedule overlap protection.
9. Design limit (document, do not pretend to fix): any same-user process can connect to the socket with full scopes. Mitigate: spawned sessions/jobs/hooks must NOT inherit SEYAL_SOCKET or socket-path env, and `core.info` reports `trust_boundary: same-user`. Update docs/security.md with this limit and that
   `execution isolation` (sandbox) is the mitigation, with its caveats. Add a test that a spawned process's environment lacks the socket path.
Commit small. Final note <= 12 lines.
