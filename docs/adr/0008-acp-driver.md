# ADR-0008: Agent Client Protocol as Seyal's native agent driver

Status: accepted (reversible). Covers AGT-065, AGT-067; amends ADR-0003 ("Native agent protocols":
ACP evaluated, not implemented) and closes the adapter half of AGT-020.

## Context
Orchestration and monitoring need exact turn boundaries, reply text, tool calls, permission
requests and cancel. Screen observation is inferred; hooks differ per agent and miss events (the
reference multiplexer keeps several agents on screen detection for that reason; IBM Bob's
documented hooks have no permission event). The Agent Client Protocol (JSON-RPC 2.0 over stdio,
Apache-2.0 schema, stable v1 and v2) is spoken natively by IBM Bob (`bob acp`, 2.1.0), by Gemini
CLI, and by Claude Code and Codex through published adapters. Its stable v1 schema includes
`session/new|prompt|cancel|load|resume|close`, `session/request_permission`, and updates
`agent_message_chunk`, `tool_call`, `tool_call_update`, `plan_update`, `subagent_update`,
`usage_update`, `current_mode_update`.

## Options
1. Vendor SDKs or one-shot JSON output per agent: per-agent code, one-shot only. Rejected.
2. Hooks + screen only (the reference multiplexer's model): no structured approval, no exact
   reply, no tool-call stream. Kept as the `pty` path, not sufficient alone.
3. **ACP client driver in Core, protocol types in `seyal-agents`.** Chosen.

## Decision
- A run has a driver: `pty` or `acp`. A profile declares `[drivers.acp] command` (e.g.
  `["bob","acp"]`) and optional `takeover` argv. One ACP implementation serves every kind.
- Seyal is the ACP **client**. It negotiates the protocol version (v1 first; v2 added when a kind
  requires it), advertises no `fs`/`terminal` client capabilities, ignores unknown update kinds
  (counted, never fatal), and answers agent requests it does not implement with method-not-found.
- **Process model:** one agent process per run, spawned by the service with pipes (no PTY), user
  login environment + `SEYAL_*`; dedicated reader thread, newline-delimited JSON, 8 MiB message
  cap, bounded queues with chunk coalescing; stderr to a bounded redacted ring for diagnostics.
  Crash or protocol violation ends the run `adapter_error`, never the service.
- **Permissions:** `session/request_permission` becomes a Core-owned request (approve popover,
  any authorized client may answer, exact-once). Decisions are by a person, a user-authored policy
  rule, or a run holding an explicit, scoped approve grant; each is recorded with its source.
- **Auth, license, trust are the person's:** `auth_required`, license forms and untrusted
  workspaces surface as requests to a person; Seyal never passes `--accept-license`, `--trust` or
  `--auto-approve` unless a person selected that weakening preset with confirmation.
- **Persistence:** the agent's session id is stored on the run; after a cold restart a run can be
  resumed with `session/resume` when the agent advertises it. Live handoff transfers ACP pipes only
  for runs idle between turns; otherwise handoff declines, as it does for running jobs (ADR-0004).
- **Takeover:** `run.takeover` closes the ACP session and opens the profile's `takeover` argv
  (e.g. `bob --resume {session}`) in a pane, so one writer drives the agent at a time. Qualified per
  kind by a fixture test.
- **Types:** a hand-written subset with serde, validated in tests against the vendored official
  JSON schema and its examples; no async runtime or SDK dependency.

## Consequences
- Headless children are first-class in the run tree and conversation view; visible TUI children
  remain the default when a person wants to watch (`driver: pty`).
- Kinds without ACP lose nothing: they use `pty` with hooks/screen at the qualified level.
- Protocol drift is contained in one module with schema tests.
