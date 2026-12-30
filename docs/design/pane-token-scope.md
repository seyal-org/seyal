# Pane-token spawning

A command running in a pane should be able to open a pane or tab, split its own pane,
run a command, read its descendants' output, and start agents subject to the existing
spawn limits. Granting `control` would expose unrelated layout and runtime actions.
Use the existing `spawn` capability with an explicit action allowlist, server-selected
placement, and ownership derived from the authenticated pane. Queued prompts,
task results, and wait operations bind to the original session ID so they
cannot transfer to a different session that later uses the same agent name. Use the existing
children and depth settings and an exact, one-use approval when a limit is exceeded.
Layout membership and focus can change independently of ownership.

Treat plain panes, detached sessions, and agent sessions as one spawn tree for quota
purposes. A detached child receives a read/input credential for its own session.
A scoped child only starts after Core can issue its credential. Ordinary read
and input authorization stays target-scoped. Explicit child
operations never resolve through the active pane. Approval discovery and decisions
stay with the owner.

## Verification

Run a private service with a real shell pane and invoke the curated MCP endpoint from
Claude Code in that pane. Compare the tool result with and without the change.

Baseline (Claude Code 2.1.332, Haiku, scoped MCP from a real shell pane; IDs
redacted):

    seyal_pane_new → denied: pane.new needs scope control

Both MCP tools compose the existing Core actions. The stdio adapter already preserves
`spawn`, so the authorization change belongs in Core.

After the fix, under the same setup:

    seyal_pane_new {"argv":["/bin/sh","-c","echo hi"]} → {"pane":"<pane>","session":"<session>"}
    session.read {"session":"<session>"} → hi

The baseline client also sent `argv` as JSON encoded in a string. The curated
adapter accepts that form only when it decodes to an array of strings. A PTY
integration test exercises it and also checks `seyal_run_command` output and
exit status. Core tests cover independent focus, mixed spawn quotas, depth,
exact one-use approvals, scope narrowing, and unrelated targets.

## Lineage reads (#388)

**Not in release 2026.12.16.** A pane token may call `thread.get` (scope `read`) on its own agent and descendants, as it may call `agent.get` and `agent.read` there. The live pane spawn tree determines descendants. The spawn gate denies reads of ancestors, siblings and unrelated agents. Delegation tasks and handovers grant no additional read authority. The handler decides the rule again for the agent record whose thread it returns. A thread and the reported context belong to that record: they move with a rename and end when the record closes. A name moved or reused between the gate and the read cannot expose another agent's data; such a read fails with `agent_replaced` and can be retried.

**Not in release 2026.12.16.** `thread.transcript` uses the same lineage rule. See [reading an agent's transcript](agent-transcript-read.md).

## Orchestrating from a pane

A pane token is an orchestrator for the panes and agents it started, found by spawn lineage, and for nothing else.

- `agent.list`, `session.list` and `layout.get` work with `read`, and answer for the pane itself and its descendants only (`layout.get` returns that view, not the full model). A saved host is not reachable this way.
- `agent.close`, `pane.terminate` and `pane.close` end a descendant pane. The caller's own pane and every other pane are refused.
- `pane.split` and `agent.start` may anchor on the caller's own pane or a pane it started.
- `agent.result` is the receiver's report of a handed-over task. To read what a started agent answered, use `agent.read`, `thread.get` or `agent.prompt` with `wait`.
- A pane token never answers a child's approval prompt, grants others the right to, or changes `agents.approval_rules` (all need `approve`); see the approval routing section of [agent-orchestration](agent-orchestration.md).
- A denial names the identity that was checked (the pane's agent and session).

Core tests: `tests/orch_pane_token.rs`.
- `pane.new` and `session.create` from a pane token must say what to run (a non-empty `argv`; for `pane.new` a non-empty `text` also counts; `dir`, `tab` and `title` only place or name the pane). An empty request is refused instead of opening a login shell. `pane.split` is exempt: it names its pane and direction. The person, the app and the CLI keep the old default. `pane.new` now reports `placed`, `runs` and `focused`.


## Local service routing

The desktop background service and the headless daemon bind their socket and atomically
publish an owner-only descriptor in their own state directory. A local session, including a
resumed one, inherits the descriptor location through `SEYAL_PANE_ROUTE`. Tools
check the socket identity and peer process against the descriptor before presenting any
credential. A route adds no permissions and a bad route never tries the default service or
starts another one. Live handoff updates the same descriptor to the successor's socket.
The raw socket path stays out of pane environments and remote panes do not receive the route
hint. A client started from an older pane without the route uses its usual discovery rules.
The in-process `--local` and `--snapshot` diagnostic modes are outside this routing contract.
Use an isolated environment and their explicit socket when exercising IPC from those modes.
