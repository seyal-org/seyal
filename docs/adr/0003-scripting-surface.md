# ADR-0003: Scripting surface is JSON plugin actions and tape, not an embedded interpreter

Status: accepted (reversible). Covers SCRIPT-008..011, 016, 021.

## Context
SCRIPT-008 asks to evaluate Lua against other hosts for custom actions. Core is agent-native
(ADR-0002): every capability is a typed action with a scope, and the people and programs that
extend it already speak JSON over the same socket.

## Decision
No interpreter is embedded. Extension is:
- **Plugin actions** (`plugin.<name>.<action>`): argv with an absolute executable, params as JSON
  on stdin, bounded output and timeout, approval before activation, user privileges (not a
  sandbox; see security.md). The schema is the manifest entry (name, scope, description).
- **Plugin panes**: a manifest `panes` entry opens its TUI through `plugin.pane` in a real PTY
  beside a chosen pane; closing the pane ends the process.
- **Tape** record/replay for key sequences, and `flow.run` for explicit dependency graphs.
- **`script.*` helpers** for what a script needs from the host: `invoke` (typed result, explicit
  origin, depth limit 4, timeout, read/input/task actions only), `args` (key=value, `:=json`,
  json, file, stdin; duplicates are errors; no interpolation), `exec` (bounded job on an explicit
  host), `after`/`every` (schedule engine, stop on max runs, ttl or repeated failure) and
  `subscribe` (event kinds; stops on max fires, ttl or 3 handler errors; handlers receive the
  event kind and seq, never its text).

## Why not Lua
A new runtime means a new dependency, a second permission model to keep consistent with scopes,
memory and time limits to enforce, and an API to freeze before anyone has used it. Plugins in any
language already get the same actions through `seyalctl`. Embedding stays an option if a
latency-sensitive in-process callback appears; it would be a separate, optional crate.

## Not decided here
- **Block plugins (SCRIPT-021)**: no verified block-creator interface exists to build against;
  deferred, no compatibility claimed.
- **Native agent protocols (AGT-020)**: ACP and vendor APIs were considered; the report channel
  (`SEYAL_AGENT_REPORT`, JSON lines) plus `adapter.negotiate` is what is implemented. A native
  adapter would sit beside it and must negotiate prompt, events, turn ids, cancel and approvals.
  Superseded for ACP by ADR-0008 (ACP client driver); the report channel stays for `pty` runs.
