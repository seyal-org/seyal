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

A pane token may call `thread.get` (scope `read`) on its own agent and on its descendants, as it may
already call `agent.get` and `agent.read` there. One more case is open: a child may read its
**direct parent's last reported reply**, and only that: `thread.get {agent: <parent>, role: "reply",
limit: 1}`. The reply is one thread entry, masked and at most 8 KiB (`thread_push`), and it is a
claim by the parent's agent, labelled `reported`.

Lineage is decided by two records that must agree: the caller's agent record names the target as
its parent, and the spawn tree puts the caller's session directly under the target's session. A
child started without a spawn link, a detached one, or one whose parent was closed has no parent to
read; unknown lineage is denied. Delegation tasks and handovers give no read authority. Everything
else of the parent stays closed to the child: its screen (`agent.read`), its prompts, `agent.get`,
longer reads, other roles, grandparents, siblings and unrelated agents. `thread.get` stays a
read-scope, untargeted action; the rule lives in the spawn gate.

**Not in release 2026.12.16.** `thread.transcript` follows the same rule: an agent reads itself and its descendants, and a child reads its direct parent's newest message only (`limit` 1 or none); siblings, cousins and grandparents are denied. What it reads, and why that is safe, is in [reading an agent's transcript](agent-transcript-read.md).
