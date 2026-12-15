# Long-Reply Recovery for Coding Agents

## Problem

Coding agents (Claude, Codex) may output long responses that exceed visible screen lines. If the person scrolls or the agent continues output, the full reply scrolls into history. Currently, there's no way to recover and read the last complete agent message.

Use case: "Show me the full response Claude gave, with unwrapped lines, so I can read the complete code suggestion."

## Design

### 1. New Action: `agent.read_reply`

Read the most recent complete agent reply from scrollback, with unwrapping and optional redaction:
- **Agent**: agent name
- **Max_lines**: bounded scrollback scan (default 500, max 1000)
- **Unwrap**: if true, join wrapped lines (default true)
- **Redact**: if true, mask API keys, tokens, passwords (default true)
- **Restore_viewport**: if true, return viewport position to restore after reading

### 2. Reply Boundary Detection

- Recent response begins after the most recent "standin-ready" or "> " (shell prompt)
- Ends at the first occurrence of a new prompt ("> ", "$ ", "# ", etc.)
- Or ends at EOF if no new prompt yet

### 3. Bounded Reads

- Max 1000 lines of scrollback (configurable)
- Max 1 MB text (truncate if larger)
- Redact common secret patterns before returning

### 4. Viewport Preservation

- Capture current viewport position
- Read scrollback
- Restore position (optional, default restore)

## Acceptance Test

Scenario: Agent outputs code across 50 wrapped lines. Person scrolls to see output. Call `agent.read_reply` to get full unwrapped reply.

Result: Full code returned, viewport restored to original position.

## Limits

- Boundary detection is heuristic; may fail with custom prompts
- Redaction is pattern-based; custom secret formats may not be caught
- Performance: reading 1000 lines may be slow on slow terminals
