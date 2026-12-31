# ACP driver (AGT-065, AGT-067, ADR-0008)

**Development build.** `run.resume` and `run.takeover` are owner actions. The selected profile must support the requested continuation. Takeover also requires a confirmed stop of the earlier writer. The optional `takeover` argument vector in `[drivers.acp]` must include exactly one standalone `{session}` argument. See [the configured adapter workflow](../../website/src/content/docs/agents/integrations.md#use-an-acp-adapter-from-a-profile) and [qualification evidence](agent-recording.md). Release 2026.12.16 predates this driver.

**Goal.** Run any ACP-speaking agent headless under Seyal with exact lifecycle, replies, tool calls,
plans, usage and structured approvals; let a person take it over in its real TUI.

The implementation pins [ACP v1.39.1](../../crates/seyal-core/src/agents/acp/SCHEMA.md). The client advertises an empty capability object. A structured resume creates a linked run. Terminal takeover preserves the original ID. Limits, optional protocol extensions and capability examples below describe the original design unless backed by the [recorded checks](agent-recording.md).

## Protocol and adapter notes (Dec 2026)
- ACP schema (`@agentclientprotocol/sdk` 2.15.0, Apache-2.0): v1 latest, v2 preview, plus extensions; pin the official v1 schema/revision and verify advertised capabilities. v1 stable methods: `initialize`, `authenticate`, `session/new|prompt|cancel|load|
  resume|close|list|set_mode|set_config_option|set_title`, agent→client `session/request_permission`,
  `session/update`, optional client `fs/*`, `terminal/*`. v1 stable updates include
  `agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update`, `plan_update`,
  `subagent_update`, `usage_update`, `current_mode_update`, `session_info_update`.
- IBM Bob 2.1.0 (`bob acp`): session resume/load, inline diffs, plan updates, permission options
  (allow once / always allow / reject), modes via `_meta["bob/mode"]` on `session/new`, no
  `session/set_model`, task export/import extension (`_bob/task/*`), tasks shared with the Bob TUI.
  Workspace trust gate; SSO token reused; one harness (with its MCP servers) per session.
- Gemini CLI 0.73.0: `--acp`. Claude Code and Codex: published adapters
  (`@zed-industries/claude-code-acp` 0.16.2, `@zed-industries/codex-acp` 0.16.0), installed by the
  user and named in the profile; nothing is bundled or installed by Seyal.

## Lifecycle
```
spawn(profile.drivers.acp.command, cwd, env + SEYAL_RUN/SEYAL_CLI/pane-less token)
→ initialize {protocolVersion: highest supported, clientCapabilities: {fs: false, terminal: false},
              clientInfo: {name: "seyal", version}}
→ auth_required? → Core request to a person (methods listed; browser opens only by person action)
→ session/new {cwd, mcpServers: [seyal MCP if the profile opts in], _meta per profile (mode)}
   or session/resume {sessionId,cwd,mcpServers} if advertised; session/load if supported (deduplicate replay)
→ session/prompt (one turn at a time; queued tasks wait) … updates … response {stopReason}
→ session/cancel on agent.task_cancel / run cancel
→ session/close if advertised + confirmed process end on run close; SIGTERM, then SIGKILL after 5 s
```
Turn boundaries are exact: prompt request = `turn_start`, prompt response = `turn_end
{stop_reason}`. Reply = concatenated `agent_message_chunk` text of that turn (bounded 64 KiB,
redacted); it is the top-precedence task result source.

## Update → AgentEvent mapping
| ACP | AgentEvent | Projection |
|---|---|---|
| prompt sent / response | `turn_start` / `turn_end{stop_reason, reply}` | state working / settled (reason-specific, not necessarily task success), turns |
| `tool_call`, `tool_call_update` | `tool{id, kind, title, status, locations}` | current activity, tool counts, files touched |
| `plan_update` (`plan`) | `plan{entries}` | plan progress |
| `usage_update` | `usage{…as reported}` | usage/cost (never estimated) |
| `subagent_update` | `subagent{parent_session, child_session, state, capabilities}` | subagent rows |
| `current_mode_update` | `mode{id}` | mode |
| `session/request_permission` | `permission_request{tool, options}` | blocked + inbox item |
| `agent_thought_chunk` | not stored by default (`runs.thought_text = none`) | — |
| unknown update kind | `unknown{kind}` counter | adapter health |

## Permissions
Each request becomes a Core request (`approve` kind) with the agent's options mapped to
`allow_once | allow_always | reject_once | reject_always` and the tool title/locations shown as
untrusted text. Resolution order: matching user policy rule → explicit approve grant held by an
ancestor run → a person. The response goes back exactly once; expiry or run end answers
`cancelled`. Every decision is a timeline event with its decider.

## Process and I/O
Pipes, no PTY. Reader thread per run: newline-delimited JSON, 8 MiB per message, invalid JSON or
oversize → `adapter_error`, process ended. Writer serialized per run. Message chunks coalesce into
the timeline at most every 250 ms. The live agent view exposes a redacted stderr tail capped at 4 KiB in `diagnostics`. Request
ids are per run; pending requests fail with the run. No async runtime.

## Takeover (AGT-067)
`run.takeover {run_id, agent?}`: only between turns; `session/close` if supported, end and confirm termination of the owning process, then start
`drivers.acp.takeover` with `{session}` in a pane as a `pty` continuation of the same run (driver
change recorded). Offered only when the kind's fixture proves the session resumes in the TUI.

## Tests
A stand-in ACP agent (test binary speaking recorded JSON-RPC transcripts) for: negotiation (v1,
unknown future version), auth_required → request, turn + reply, tool/plan/usage/subagent events,
permission paths (policy, grant, person, expiry), cancel mid-turn, crash and oversize → adapter
error, resume after service restart, takeover handoff, unknown update kinds counted. Schema tests
validate every message the stand-in and Seyal emit against the vendored official schema (with its
license notice). Live: `bob acp`, `gemini --acp` when installed and signed in; blocker recorded
otherwise.

## Capability and negative cases
ADR-0008 is controlling. `session/load` replays history; `session/resume` does not; both require their advertised flags. Do not claim universal fork or auto-switch drivers after an uncertain effect. Advertise subagents only after implementing child/session attribution and restricted operations; a native child has no independent prompt/close/delete, cancel only while advertised. Parent reply excludes child messages; unknown/missing child evidence and out-of-order child announcements fail safely. On cancel respond cancelled to pending permissions, accept correlated late updates until the terminal response, distinguish requested and confirmed outcomes. Test absent optional capabilities, invalid/stale session IDs, replay without duplicate effects/usage, denied/expired requests, missing close, failed takeover, disconnect during turn, and untrusted rendered text/URIs. ACP is not sandboxing. Use only scoped approved launch environment, no broad root token or credential inheritance. Native fork stays an optional harness-specific feasibility item in #77/#90.
