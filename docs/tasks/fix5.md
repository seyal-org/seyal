# Task (Claude): reliable two-agent conversations — branch fix5
(Owner's brief, verbatim.)

Implement reliable two-agent conversations in Seyal. Read AGENTS.md and
docs/design/agent-conversation.md first (write it first if it does not exist: design note before code). Use the existing Core action
registry and the agent.start → agent.prompt(wait=true) → agent.close flow.
Keep the implementation usable through both CLI and MCP.

The acceptance scenario is a chat assistant opening separate Codex and
Claude panes, greeting both, following up on each reply, and closing only
the two panes it opened.

1. Make the workflow discoverable. Update the curated MCP descriptions
   so requests for interactive coding-agent panes lead with agent.start.
   Expose the existing anchor, dir, focus, wait_ready, and ready_timeout_ms
   options. Document how to read a reply and close the exact agent.

2. Fix startup readiness. Reuse the same lifecycle observation across
   start, get, prompt, and wait. A quiet sign-in, setup, or approval screen
   must never count as ready for a prompt. Bind queued first prompts to
   the original session so reusing an agent name cannot redirect them.

3. Submit paste and encoded Enter as one PTY queue operation. Keep the
   existing bracketed-paste behavior and the guards for blocked agents,
   human typing, and held panes. Distinguish queue admission from
   observed agent activity.

4. Fix prompt-and-wait correlation. Capture the target session and its
   evidence before submission. Require fresh evidence before reporting
   that the new submission settled. Distinguish actual process exit,
   a blocked agent, no fresh activity, and a timeout while working.
   Return a provider turn ID only when it belongs to this submission.
   Add optional until to the existing prompt-and-wait action and expose
   it consistently through CLI and MCP.

Start with a regression test for the reproduced bug. With a live PTY,
report done, submit a new prompt with wait=true, then verify the old
report neither satisfies the new wait nor produces outcome="exited".
Add targeted coverage for sign-in screens, concurrent writers, blocked
input, stale turn IDs, and agent-name reuse. Add a hermetic two-pane
CLI/MCP test that verifies both prompts and follow-ups reach the intended
sessions and cleanup leaves an unrelated pane intact.

Keep the change focused on this workflow. Track the existing Docker
wrapper classification failure separately under AGT-033. Record the
test results and remaining limits in docs/status.md under AGT-003 and
AGT-007–010. Report the exact commands run and whether real authenticated
Codex and Claude conversations were verified.

## Rules
Read AGENTS.md. Private HOME/SEYAL_STATE_DIR/SEYAL_SOCKET for anything you start; never kill/stop a seyal process you did not start (owner is using a live app). CARGO_HOME/RUSTUP_HOME point at the real ones. fmt, clippy -D warnings, tests (core+term). Small commits, no push. Final note <= 10 lines: exact commands run, what you saw, and honestly whether real authenticated Codex/Claude conversations were verified (never claim it without running them).

## Addendum — comparison with another product TUI 0.9.5 (owner supplied; evidence-based)
Findings to act on, in priority order:
1. (Items 1–4 above) prompt-wait correctness, startup readiness, MCP discoverability. another product's documented contract is the bar: `agent prompt --wait --until` with a fresh-activity check when prompting a settled agent (a wait can still match an already-running turn — avoid that in ours via captured evidence). Both products reported Codex "ready" on a sign-in screen; Claude timed out at a theme chooser: startup classification must treat sign-in/setup/theme/approval screens as NOT ready (use observed screen content as data-driven patterns, not hardcoded per-product strings in code paths).
2. NEXT after the above: regex waits over recent *unwrapped* output (for build logs) — extend the existing visible-substring wait (keep the newer-screen-generation baseline); expose via action, CLI and MCP.
3. NEXT: long-reply recovery for coding sessions: bounded scrollback reads with unwrapping/redaction already exist; add a way to get the last agent reply in full (full-screen agents: recover older text and restore the viewport) — design note first; record limits honestly.
Not in this task (record as backlog only, no code): per-client completion badges (MUX-026), broader harness list, SSH profiles, plugin marketplace.
Keep the earlier rules: focused change, real evidence, no claim of authenticated Codex/Claude verification without running it.
