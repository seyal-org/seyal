# ADR-0006: Agent kinds are data profiles; code exists per integration mechanism, not per agent

Status: accepted (reversible). Covers AGT-052, AGT-053, AGT-054, AGT-066; refines [proposed ADR-06](proposed.md).

The profile format remains the accepted design for agent-kind data. Current desktop MCP
registration and `seyalctl setup` use the active runtime manifest projection
`agent.manifest {registration:true}` when the service is running. Offline dry-run is a separate
preview. Registration preserves the existing consent gate. See [PR #746](https://github.com/seyal-org/seyal/pull/746)
and [issue #474](https://github.com/seyal-org/seyal/issues/474) for the implemented routing and
registration paths.

## Context
Supporting another agent CLI (Cursor, Bob, Gemini, …) today means editing five places:
`agents/manifest.rs` (detection, presets: claude, codex), `agent.rs` (`command_for` for 8 kinds,
`resume_command` for 2, plus a hardcoded `observe()` pattern list), `hooks.rs` (hook events for 2),
`agents/integ.rs` (a second hook installer with a different Claude event table and report channel;
8 names), `integrations.rs` (MCP registration for 2). This breaks the AGENTS.md rule that such lists
are data, and the two hook installers disagree.

The reference multiplexer (studied read-only, see design/agent-profiles.md) keeps detection as one
versioned data file per agent but implements integrations as a closed enum with one install and
uninstall function and one hook script per agent (17 agents; ~12k lines of Rust, 5k of them tests, plus ~4.5k lines of hook scripts). Its changelog also shows
hook-reported *state* is trustworthy only per agent and version: several agents were moved back to
"hooks report session identity only, screen detection owns state" because their hooks miss
interrupts and permission cancellations.

## Decision
1. **One profile per agent kind** (TOML), covering detection, launch, presets, resume, integration
   (mechanism, config location, event map, payload field map), MCP registration and capabilities.
   Built-in profiles are embedded data files; users add or override kinds in
   `<config>/agents/<kind>.toml`; signed/pinned profile updates reuse AGT-016 provenance. No agent
   kind name appears in Rust code outside tests and the bundled data.
2. **Code per mechanism.** `json-hooks` (with entry shapes), `toml-block` (managed block),
   `command` (run the agent's own registration CLI), `plugin-file` (template per plugin runtime,
   deferred until a qualified agent needs it). A profile names its mechanism. A kind needing a new
   mechanism adds a mechanism, never a kind-specific branch.
3. **One hook entry point.** Installed hooks call `$SEYAL_CLI agent hook <kind> <event>`; it reads
   the agent's JSON payload on stdin and maps fields by the profile (session id, transcript path,
   reply text, cwd, file path, subagent id, worktree path) into one normalized report. No shell or
   script per agent. Both report transports (socket call, `SEYAL_AGENT_REPORT` lines) parse into the
   same `report::Event`.
4. **Authority is declared and qualified.** `integration.authority = "lifecycle"` lets hook state
   outrank screen detection; `"session"` (default) records hook state as a hint only. A capability is
   `qualified` only when a recorded fixture test (screens and hook payloads from the real tool,
   with its version) passes. Unqualified profiles still detect and launch.
5. **Drivers are declared too.** `[launch]` is the `pty` driver (default); optional `[drivers.acp]` (command,
   takeover argv, version notes); ADR-0008 implements ACP once for every kind that has it.
6. **Hook rules learnt from real tools.** Only *documented* hook events are mapped (IBM Bob 2.1.0
   ships undocumented event names in its bundle; they are not used until documented and
   qualified). The hook entry point never writes to stdout (Bob and Claude inject hook stdout into
   the model's context), exits 0 within 1 s, and is installed in the agent's *global* config by
   default (Bob skips workspace hooks in untrusted folders). Organization-wide installation through
   an agent's own policy mechanism (e.g. Bob `EnforcedHooks`) is documented, not performed.
7. **No per-agent UI.** Menus, pickers and labels list enabled profiles by their `display` value;
   no menu entry, palette item or UI string is written for a named agent. A built-in profile (Bob,
   Claude, Codex, …) is data like a user-added one.
8. **Compatibility.** Existing actions (`hooks.install`, `integration.hook_*`, `agent.presets`,
   `integration.inventory`, the JSON manifest) keep their names and results, backed by profiles;
   the JSON manifest v1 is accepted as an override source and documented as superseded.

## Consequences
- Adding Cursor or Bob is a profile file plus fixtures; a test adds a made-up kind end to end.
- Bob is the first new built-in (AGT-066): hooks for session/turn/reply/tool calls, screen for
  approvals in the TUI, ACP for headless work; facts in design/agent-profiles.md.
- Built-in profiles are written independently from recorded behaviour of the real tools; the
  reference product's rule files are not copied.
- Profiles are untrusted input: bounded sizes, validated regexes, no shell interpolation of fields,
  config paths confined to the user's home/config dirs, approve scope + confirm for writes.

## Capability and configuration boundaries (18 December 2026)
The catalog must distinguish declared, runtime-advertised, version-qualified, unsupported and unknown capabilities. Detection, display name and an agent's self-reported identity never confer permissions. Launch, workflow, restore, MCP and UI use one validated catalog. ACP and PTY capabilities are independently qualified; an unknown program remains a normal terminal. #388 brings forward only the existing PTY correction, not new adapters, ACP or expanded UI.

Native provider login remains the default; model selection and inference belong to the harness. Post-Foundation #93/#265 may evaluate named launch configurations for a harness's existing model/endpoint and credential references (not a second agent registry). No secrets in profile/export, argv, events, prompts or task artifacts; resolve narrowly for the qualified executable at launch using existing secret mechanisms and explicit consent. No implicit provider/account substitution or blanket environment inheritance. Remote inference is not remote execution; prefer HTTPS or explicit loopback SSH forwarding, reject URL credentials and insecure non-loopback endpoints in Seyal-managed config. Native external harness configuration is still usable. A first-class endpoint picker or integration is optional and requires demand and a capability/security proof, not a Foundation dependency; no inference engine or model router.

## Proposed refinement: portable team role and local binding (review only)

The [portable agent team design](../design/agent-teams.md) separates experience preferences, launch profiles, role instructions, team member slots and optional workflow recipes. A role is data, not an authorization principal or provider adapter. A member binding resolves an eligible, explicitly configured local launch profile and qualified capabilities; human participation uses the actual authorized user, not an invented agent or identity. Portable definition fields exclude machine roots, executable launch commands, credentials, grants and live state; arbitrary prose can still contain secrets or adversarial instructions. Import does not install or start anything. Explicitly adopt the exact reviewed instructions and resolved local binding before dispatch; pin effective configuration and authorize each invocation separately. Refuse a binding that cannot enforce a mandatory scope or containment requirement. Follow existing profile and secret boundaries; same-user native process scope is not OS isolation. #164/#170 review this proposed design after the current acceptance work; no new Foundation or alpha scope and no change to accepted provider-profile decisions.
