# ADR-0008: Agent Client Protocol as Seyal's native agent driver

Status: accepted (reversible). Covers AGT-065, AGT-067; amends ADR-0003. The Core ACP driver and shared run/task integration are implemented on the development branch (#741). Per-provider capability qualification, live Bob Shell qualification and full scale/performance qualification remain open.

## Context
Orchestration and monitoring need exact turn boundaries, reply text, tool calls, permission
requests and cancel. Screen observation is inferred; hooks differ per agent and miss events (the
reference multiplexer keeps several agents on screen detection for that reason; IBM Bob's
documented hooks have no permission event). The Agent Client Protocol (JSON-RPC 2.0 over stdio,
Apache-2.0 schema, v1 latest; v2 preview as of 18 December 2026) is spoken natively by IBM Bob (`bob acp`, 2.1.0), by Gemini
CLI, and by Claude Code and Codex through published adapters. Its stable v1 schema includes
`session/new|prompt|cancel|load|resume|close`, `session/request_permission`, and updates
`agent_message_chunk`, `tool_call`, `tool_call_update`, `plan_update`, `subagent_update`,
`usage_update`, `current_mode_update`.

## Options
1. Vendor SDKs or one-shot JSON output per agent: per-agent code, one-shot only. Rejected.
2. Hooks + screen only (the reference multiplexer's model): no structured approval, no exact
   reply, no tool-call stream. Kept as the `pty` path, not sufficient alone.
3. **ACP client driver in Core, protocol types in the agent domain.** Chosen. Current modules and package placement follow [ADR-0005](0005-agents-crate.md).

## Decision
- A run has a driver: `pty` or `acp`. A profile declares `[drivers.acp] command` (e.g.
  `["bob","acp"]`) and optional `takeover` argv. One ACP implementation serves every kind.
- Seyal is the ACP **client**. It negotiates the protocol version (v1 first, pinned official schema and capability negotiation; v2 preview is not a release dependency), advertises no `fs`/`terminal` client capabilities, ignores unknown update kinds
  (counted, never fatal), and answers agent requests it does not implement with method-not-found.
- **Process model:** one agent process per run, spawned by the service with pipes (no PTY), an explicit qualified launch environment and scoped `SEYAL_*` credentials (not blanket inheritance); dedicated reader thread, newline-delimited JSON, 8 MiB message
  cap, bounded queues with chunk coalescing; stderr to a bounded redacted ring for diagnostics.
  Crash or protocol violation ends the run `adapter_error`, never the service.
- **Permissions:** `session/request_permission` becomes a Core-owned request (approve popover,
  any authorized client may answer, exact-once). Decisions are by a person, a user-authored policy
  rule, or a run holding an explicit, scoped approve grant; each is recorded with its source.
- **Auth, license, trust are the person's:** `auth_required`, license forms and untrusted
  workspaces surface as requests to a person; Seyal never passes `--accept-license`, `--trust` or
  `--auto-approve` unless a person selected that weakening preset with confirmation.
- **Persistence:** the agent's session id is stored on the run. Current `run.resume` requires the
  adapter to advertise `session/resume`. Although ACP defines optional `session/load`, Seyal refuses
  it until a retained, deduplicated provider replay log exists. Never silently start a new
  conversation. The current live-handoff implementation declines transfer when a live structured
  adapter is present (ADR-0004). ACP pipe transfer is not a claimed handoff capability.
- **Takeover:** `run.takeover` requests `session/close` when advertised, then always stops and
  confirms termination of the owning process group before opening the profile's `takeover` argv
  (e.g. `bob --resume {session}`) in a pane. This establishes one writer at a time. Grant-managed
  live ACP takeover is refused until owner recovery of a stopped source. Focused takeover checks
  passed for qualified provider paths recorded in [PR #741](https://github.com/seyal-org/seyal/pull/741).
  Qualification remains per kind; this is not blanket provider support.
- **Types:** a hand-written subset with serde, validated in tests against the vendored official
  JSON schema and its examples; no async runtime or SDK dependency.

## Consequences
- Headless children are first-class in the run tree and conversation view; visible TUI children
  remain the default when a person wants to watch (`driver: pty`).
- Kinds without ACP lose nothing: they use `pty` with hooks/screen at the qualified level.
- Protocol drift is contained in one module with schema tests.

## Protocol and trust clarification (18 December 2026)
Use the [ACP v1 session setup](https://agentclientprotocol.com/protocol/v1/session-setup), [prompt turn](https://agentclientprotocol.com/protocol/v1/prompt-turn), [subagents](https://agentclientprotocol.com/protocol/v1/subagents) and [security](https://agentclientprotocol.com/protocol/v1/security) contracts. `load`, `resume`, `close`, configuration/mode and optional updates are not universal; call only supported methods. Do not claim native `session/fork` as a universal v1 function; evaluate it per harness (#77/#90). Advertise client `subagents` only once child identity/attribution, update restrictions and permission handling are implemented; child cancel only with that child's current advertised `cancel`, never independent prompt/close/delete. Cancel is requested until the correlated terminal outcome; answer pending permission requests with cancelled and process late updates until completion. Distinguish live reconnect, restart/restore and provider-history replay; replay never runs effects or duplicates cost/events. Unsupported/unqualified features return explicit reasons; no automatic PTY fallback for an already started/uncertain operation. Unknown optional notifications are counted, malformed/bounded failures contain the run. No `fs`/`terminal` capability in initial slice; ACP does not sandbox agents and self-reported agent identity is not authority. Retain allowlists, scoped pane-less tokens and sanitized inert rendering (no active HTML or automatic remote resource fetching). Core implementation and stand-in integration are covered by #741. Qualification remains #278/#280/#91 and per-provider live evidence stays open; no new Foundation gate.


## Implementation handoff — capability boundary (2026-12-26)

The accepted v1-first decision is unchanged. Official [v1 prompt turn](https://agentclientprotocol.com/protocol/v1/prompt-turn), [session setup](https://agentclientprotocol.com/protocol/v1/session-setup) and [security](https://agentclientprotocol.com/protocol/v1/security) documentation confirm the request/notification distinction, correlated prompt terminal response, negotiated setup and process-level trust boundary. At O5 pickup pin the exact official schema revision and version; live provider support is not established by this document. Treat session title, plan, configuration/mode, authentication and optional capabilities as negotiated data, not a feature matrix guaranteed by v1. In particular session options and system prompts have separate capability contracts; neither is needed for the first driver slice, model routing or harness behavior. Do not expand scope to use them.

First prove initialization, session creation, prompt, bounded update/reply, exact-session permission and terminal cancellation, negative capability cases and adapter containment, using the same Core run/turn/approval reducer as PTY. Continue with qualified resume/load/close and takeover only after one-writer reconciliation. The transport does not enforce agent compliance with a denied permission; never advertise it as an OS sandbox. See [handoff O5a/O5b](../design/agent-orchestration-completion.md#10-implementation-handoff--small-pr-contracts). This is a delivery clarification, not a new requirement or release gate.

## Placement clarification (2026-12-26)
Under amended [ADR-0005](0005-agents-crate.md), ACP profile, codec, capability negotiation and pure event/turn handling belong with the existing agent domain; Core performs authorized process/I/O, permission and session effects, and Teamwork owns delegated coordination. A driver is not a second task engine nor a requirement for the plain terminal runtime. The PTY checkpoint does not wait for a separate crate or ACP. Use existing module/pack seams, not a new service or a mandatory orchestration dependency. Preserve capability and single-authority qualification requirements.
