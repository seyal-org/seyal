# Startup Readiness Classification

## Problem

When an agent starts (Codex, Claude, etc.), it may display:
- Authentication dialogs (login screens, 2FA, API key prompts)
- Theme selection menus
- Configuration wizards
- Approval dialogs
- Welcome screens

These are "not ready for a prompt" states, but current observation treats them as idle (ready). If a first prompt is queued before the agent dismisses these screens, the prompt can be lost or misdirected.

Evidence from another product TUI 0.9.5: both products reported Codex "ready" on a sign-in screen; Claude timed out at a theme chooser.

## Design

### 1. Enhanced Screen Observation

Extend `observe()` in agent.rs to recognize common patterns that indicate the agent is NOT ready:
- **Auth screens**: "password", "login", "authenticate", "api key", "api_key", "token", "2fa", "code required"
- **Config screens**: "choose theme", "select theme", "color scheme", "font size", "language", "preferences", "settings"
- **Prompts**: "next", "skip", "done" (when alone on a line, not part of regular output)
- **Empty/loading**: blank screen for the first time (use generation tracking to distinguish startup from idle)

Heuristic: if the first screen (generation 1) is empty or matches auth/config patterns, classify as `Blocked` (not ready).

### 2. Queued First Prompt Binding

The `agent.start` optional `prompt` parameter queues a first prompt once the agent is ready. Currently:
- The prompt is queued by name, so if another agent is started with the same name before readiness, the prompt could be redirected

Fix:
- Capture the session ID at start time
- Bind queued prompts to the specific session ID, not the agent name
- If the session ID changes (agent restarted with the same name), drop the queued prompt

### 3. Wait Readiness

The `wait_ready` option in `agent.start` waits for the agent to be ready before returning. Currently:
- It waits for a stable screen (no changes for 500ms)
- But doesn't verify the screen is actually an idle/command-ready state

Fix:
- After waiting for stability, verify the state is NOT Blocked (blocked = auth/setup/approval)
- If blocked, wait a bit more (up to timeout) for dismissal
- Return with state information so the caller can decide whether to proceed

### 4. Test Strategy

- **Startup patterns**: mock screens with auth/config markers; verify they are classified as Blocked
- **Empty startup**: verify generation 1 blank screens are not treated as idle
- **Queued prompt binding**: verify renaming/restarting an agent doesn't redirect the prompt
- **Real products**: test with actual Codex/Claude if available (documented as "not attempted" if not)

## Related Issues

- **AGT-033**: Docker wrapper classification failure (separate).
- **AGT-015**: Real agent screens need authenticated model sessions.

## Limits

This design classifies screens conservatively: common patterns prevent false positives. Unusual auth/setup UIs from new products may not be caught. If a product's screen doesn't match known patterns and appears idle, the first prompt may still be lost. Future work: telemetry to log misclassifications and expand patterns.
