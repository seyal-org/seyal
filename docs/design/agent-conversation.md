# Reliable Two-Agent Conversations

## Problem

The current agent lifecycle (agent.start → agent.prompt(wait=true) → agent.close) has gaps that prevent reliable multi-agent conversations:

1. **Workflow discoverability**: MCP descriptions don't lead to agent.start; existing anchor/dir/focus/wait_ready/ready_timeout_ms options are undocumented.
2. **Startup readiness**: Sign-in screens, approval dialogs, or setup wizards are counted as "ready" for a prompt, causing the first prompt to be lost or misdirected.
3. **PTY queue atomicity**: Paste (bracketed when requested) and Enter are submitted separately, allowing interleaved human input between them.
4. **Prompt-wait correlation**: The wait after a prompt doesn't capture pre-submission evidence, doesn't require fresh post-submission evidence, and cannot distinguish actual process exit from "uncertain activity".

## Design

### 1. Workflow Discoverability
- MCP tool descriptions for agent-starting actions lead with "agent.start" (e.g., "Start a new Claude agent pane — use agent.start with these options").
- Expose all placement and readiness options in curated MCP schema: `anchor`, `dir`, `focus`, `wait_ready`, `ready_timeout_ms`.
- Document the expected flow in MCP tool descriptions: start → prompt(wait=true) → close.

### 2. Startup Readiness Lifecycle
- **Observation**: All lifecycle methods (start, get, prompt, wait) now share the same state-resolution logic via `resolve(report, observed_text, exited)`.
- **Evidence**: Distinguish "unknown" (no observation yet) from "idle" (observed idle state) from "working" (observed work).
- **Guard**: A prompt queued before the target session is ready (not exited, not observed idle/working) is queued but not sent until readiness is confirmed.
  - Reuse existing `wait_ready` and `ready_timeout_ms` options from agent.start placement; default to a brief observation window.
  - Bind the queued first prompt to the original session ID, so reusing an agent name cannot redirect it to a new session.
- **Sign-in screen**: An unanswered approval, login, or setup screen is not "working"; it remains "unknown" until dismissed or the prompt is forced.

### 3. PTY Queue Atomicity
- Modify `session.paste_automated()` to accept both text and an optional `submit_key` (default None).
  - If `submit_key` is set, append it to the same PTY write without yielding.
  - Existing bracketed-paste behavior is preserved; the Enter is part of the bracket sequence.
- Update `agent.prompt` to call `paste_automated(text, Some(Enter))` as a single operation.
- Keep guards: check human input activity and agent readiness before writing anything.

### 4. Prompt-and-Wait Correlation
- **Pre-submission capture**: Store the target session ID and a snapshot of its generation/state before queueing the prompt.
- **Evidence requirement**: After submission, require fresh evidence (new generation or screen change) before reporting outcome.
- **Outcome clarity**:
  - `"blocked"`: Agent is in Blocked state (approval/sign-in screen visible).
  - `"exited"`: Process genuinely exited (confirmed by fresh evidence after submission).
  - `"settled_after_activity"`: Activity observed, then settled to Idle.
  - `"stalled_working"`: Timeout while agent remained in Working state (no fresh evidence).
  - `"uncertain_no_activity_seen"`: No observable activity within START_WINDOW; no evidence of work.
  - `"pending"`: Submission queued but not yet written to PTY (startup readiness guard active).
- **Provider turn ID**: Only return if it belongs to this submission (not stale from a prior prompt).
- **Optional until**: Accept an optional `until` state filter in `agent.prompt(wait=true)` and `agent.wait`, allowing the caller to specify which states count as "done".

## Acceptance Scenario

A chat assistant opens separate Codex and Claude panes, greets both, follows up on each reply, and closes only the two panes it opened:

```
agent.start(name="codex", kind="codex", ...)  → opens pane A
agent.start(name="claude", kind="claude", ...) → opens pane B

agent.prompt(agent="codex", text="Hello", wait=true, until=["idle"])  → waits for Codex to settle
agent.prompt(agent="claude", text="Hi", wait=true, until=["idle"])     → waits for Claude to settle

(read replies from pane A and B)

agent.prompt(agent="codex", text="Follow-up...", wait=true)
agent.prompt(agent="claude", text="Follow-up...", wait=true)

agent.close(agent="codex")   → terminates pane A, leaves pane B
agent.close(agent="claude")  → terminates pane B
```

## Test Strategy

1. **Regression test**: Reproduce the original bug with a live PTY. Report done, submit a new prompt with wait=true, then verify the old report neither satisfies the new wait nor produces outcome="exited".
2. **Startup readiness**: Test sign-in screens, concurrent writers, stale turn IDs, and agent-name reuse.
3. **PTY atomicity**: Verify paste + Enter are one operation; interleaved human input does not split them.
4. **Hermetic two-pane test**: CLI and MCP variants that verify both prompts and follow-ups reach intended sessions, cleanup leaves unrelated panes intact.

## Fix7 verification follow-up

The real PTY reproduced a false settlement when input echo changed the screen generation while the previous turn's `done` report still applied. Quiet password, sign-in, and theme prompts also produced successful startup receipts. A fixed quiet interval can debounce screen updates, but cannot establish readiness or a new turn on its own.

Keep the existing observed/reported states and receipt fields. A prompt wait uses the submitted session's screen generation and prior observed state, ignores an exact appended echo, and considers only reports received after submission. A transition to observed work or a block, or a fresh working/blocked/done report, supplies evidence. Report updates stay tied to the session under the agent lock. Real process exit takes priority. Provider turn IDs appear only when they change during the call. A provider-supplied submission ID would correlate concurrent activity more precisely, but would require changes to the agent adapters. Terminal observation remains heuristic.

Startup waits for a quiet, observed idle screen, even if a hook also reports idle, and returns the blocked reason for a quiet setup or approval screen. Narrow broad setup keywords to phrases used by dialogs so normal help text, such as a command description mentioning configuration, can stay prompt-ready.

## Related Issues

- **AGT-033**: Docker wrapper classification failure (tracked separately).
- **AGT-003, AGT-007–010**: Test results and remaining limits recorded in the former `docs/status.md` (see `git log -p -- docs/status.md`).
