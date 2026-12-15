# Regex Waits Over Unwrapped Output

## Problem

Build logs, test output, and streaming responses wrap at the terminal width, making it hard to match patterns that span lines. Current `agent.wait` only checks for settled states (idle/blocked/done), not output content.

Use case: "Wait for the build to show 'PASS' or 'FAILED'" across wrapped lines.

## Design

### 1. New Action: `agent.wait_regex`

Match a regex pattern against recent agent output (visible screen + bounded scrollback), with unwrapping:
- **Pattern**: regex string (untrusted; validate size/complexity)
- **Agent**: agent name
- **Scope**: "visible" (screen only) or "history" (screen + N lines of scrollback; default 100)
- **Unwrap**: if true, join wrapped lines before matching (default true)
- **Timeout_ms**: max time to wait
- **Until**: optional state check (wait for pattern AND state; default match pattern alone)

### 2. Unwrapping Logic

- Read screen via `agent.read(scope="visible")` or `agent.read(scope="history", lines=N)`
- Split into lines; detect wrapped lines (end with no newline in PTY, or logical continuation)
- Join wrapped lines back into logical lines
- Apply regex with bounded complexity and timeout

### 3. Bounded Regex

- Size: max 1 KB (prevent catastrophic backtracking)
- Timeout: regex engine runs with a time limit (use `regex` crate with bounded iteration or fallback to simple substring if pattern is too complex)
- Example: allow `PASS|FAIL`, block `(a+)+b` (catastrophic backtracking)

### 4. Redaction

- Do not expose internal session state
- Redact API keys, tokens, passwords before returning match position
- Return: match found (yes/no), match text (bounded), position

### 5. CLI/MCP Exposure

- `seyalctl agent wait-regex <agent> <pattern> [--scope visible|history] [--unwrap] [--timeout-ms N]`
- MCP: `seyal_agent_wait_regex` tool

## Acceptance Test

Scenario: Agent outputs wrapped build result:
```
Running tests...
PASS
ED
```
(wrapped line "PASSED" becomes "PASS" + "ED")

Regex wait for `PASS.*` matches and returns match position.

## Limits

- Unwrapping is heuristic; unusual wrap detection may fail
- Regex complexity bounded but not bulletproof
- Performance: regex matching on unbounded scrollback could be slow
