# Agent platform architecture (AGT-052..079; ADR-0005..0008)

## Current placement clarification (2026-12-26)

**Status:** the diagrams and module map below are the earlier proposed target, not the current Cargo package graph. #741 delivered the local orchestration/task integration using existing modules and packs. ADR-0005 governs current ownership and keeps physical crate extraction conditional on #86 evidence. Use the current package graph and dependency audit linked at the end of this note.
The [ADR-0005 amendment](../adr/0005-agents-crate.md) and [source-pinned dependency audit](agent-orchestration-completion.md#11-dependency-audit-and-core-independence) supersede the earlier unconditional module/crate allocation below. Teamwork is the existing coordination pack; Core owns basic individual-agent control and authorized execution, not a mandatory task scheduler. Agent-domain pure logic and Teamwork state remain in their existing modules for the current completion queue; #86 evaluates physical extraction separately after Foundation. No new pack, daemon, mandatory crate or per-pack Cargo feature.

> **Delivery reconciliation (2026-12-26):** [Local orchestration implementation handoff](agent-orchestration-completion.md#10-implementation-handoff--small-pr-contracts) governs the proposed incremental delivery sequence under existing gates. The A1–A6 sequence below describes complete platform requirements, not a reason to delay finite PTY correctness until ACP. A partial PTY checkpoint after Foundation acceptance is not closure of A3/A4/A5 or the original AGT dependencies. Module names below were proposed; use actual Core ownership, no new crate without separate review.

Seyal's product claim: run many agents of any kind, see exactly what each is doing, let any of them
orchestrate others, and keep an audit-grade record of what happened. This note is the map; the
linked notes hold the contracts.

## Concepts
| Concept | Meaning | Defined in |
|---|---|---|
| **Kind** | an agent CLI described by a data profile (detect, launch, drivers, hooks, capabilities) | [agent-profiles](agent-profiles.md) |
| **Driver** | how Seyal hosts one agent process: `pty` (its real TUI in a pane) or `acp` (headless JSON-RPC over stdio) | [agent-acp](agent-acp.md) |
| **Source** | where evidence comes from: `process`, `protocol`, `hook`, `screen`, `git`, `seyal` | below |
| **Run** | one agent session occupancy, stable id, parent/root, driver, worktrees, baseline | [agent-runs](agent-runs.md) |
| **Event** | one normalized, sequenced, source-labelled fact about a run | below |
| **Task** | work sent from one run (or person/client) to another, awaited for a result | [agent-orchestration](agent-orchestration.md) |

## Data flow (one pipeline for monitoring, logs and orchestration)
```
 drivers & sources                     seyal-agents (pure)                  Core (effects)
 ─────────────────                     ───────────────────                  ──────────────
 process supervisor ─┐
 ACP session updates ─┤  normalize    ┌──────────┐  apply   ┌───────────┐   persist  run store (timeline,
 agent hook reports ──┼────────────▶  │ AgentEvent│───────▶  │  reducer  │─────────▶  projections, tasks)
 screen detection ────┤  (seq, src,   └──────────┘  per run │ authority │   publish  client events (Term, CLI, MCP)
 git/worktree scan ───┤   run id)                   serial  │ precedence│   resolve  task awaiters, wake
 Seyal actions ───────┘                                     └───────────┘   raise     approval requests, notifications
```
- **One writer per run.** Events for a run are applied in order by one reducer; projections (state,
  activity, counters, plan, usage) are pure functions of the event log, so the UI, CLI, MCP,
  awaiters and the persisted record never disagree.
- **Binding.** Seyal launches every agent with `SEYAL_RUN=<run id>` (plus a scoped pane or pane-less token, never a root grant); hook
  reports and ACP traffic carry the run id, so a report from a replaced process cannot touch the
  new run. Detected agents (not launched by Seyal) bind by session + generation.
- **Stale/out-of-order** source sequence numbers are rejected per source; a fresh session id or a
  proven process exit re-anchors (lesson from the reference multiplexer's hook history).

## State authority (highest first)
1. `process`: exit or suspension is final evidence of process lifecycle, not task success.
2. `protocol`: ACP updates for an `acp`-driven run (turn start/end, permission request, cancel).
3. `hook` with profile `authority = "lifecycle"`, qualified by fixtures.
4. `screen`: profile rules, labelled `inferred`.
5. `hook` with `authority = "session"`: recorded as hints only.

Safety override: a `blocked` signal from any source can raise a block but only the authority that
raised it (or a person) clears it. Every derived state carries `{source, since, evidence_seq}`.

## What each layer gives (per kind, declared in its profile)
| Layer | Works for | State | Reply text | Tool calls / plan / usage | Approval | Human takeover |
|---|---|---|---|---|---|---|
| screen (always) | any TUI | inferred | screen extraction | no | answer keys | it *is* the TUI |
| hooks | kinds with hook systems | authority per profile | turn-end field if sent | tool calls if hooked | no (screen) | yes |
| acp driver | kinds that speak ACP | authoritative | exact | when advertised/qualified (`tool_call`, `plan_update`, `usage_update`, `subagent_update`) | structured, native popover | via profile `takeover` (resume in a pane) |

## Monitoring (what a person sees)
Projections over the event log, live and after the fact: run tree (root → children → subagents),
per-run *now* (state + source, current activity e.g. `edit src/auth.rs`, elapsed, turns, tool
calls, files touched, usage/cost when reported, plan progress), **stall** (working with no event
and no screen change for `agents.stall_after_secs`), adapter health, and one inbox of everything
blocked across all agents. Specified in [agent-runs](agent-runs.md#monitoring-agt-068).

## Logs and audit
Timeline per run (bounded, redacted, source-labelled) incl. tool calls, approvals with who/what
decided, tasks, results, worktrees and commits; pinned git evidence; `run.export` (JSON or
Markdown) of a run tree for review or audit. Retention and confirmed cleanup.

## Orchestration
Any run (Claude, Codex, Bob, any profiled kind), a person, or an external MCP client sends tasks
to new or existing agents, chooses driver (`pty` visible, `acp` headless, `auto`), awaits results,
follows up in the same thread, cancels a subtree, and is protected by depth/concurrency/deadline
budgets, deadlock refusal and approval routing. Specified in [agent-orchestration](agent-orchestration.md).

## Module map (ADR-0005)
`seyal-agents` (pure): `profile`, `detect`, `launch`, `integrate`, `event`, `reduce`, `monitor`,
`acp` (types, codec, session state machine), `policy` (approval rules), `runs` (record, store,
retention), `orch` (tasks, await graph, budgets).
Core (effects, new modules, no growth of `Runtime` god-methods): `agents/pipeline.rs` (per-run
serial apply, publish), `agents/drivers/{pty,acp}.rs`, `agents/sources/{hooks,screen,process,git}.rs`,
`runs_api.rs`, `orch_api.rs`, `acp_api.rs`. Term: run tree, run detail (now, timeline, changes,
conversation, approvals), inbox; via actions only.

## Delivery order
After #388 (narrow existing PTY correction) and Foundation acceptance: A1 domain boundary (physical crate extraction subject to #86 review) → A3 pipeline + runs ∥ remaining A2 profiles → A5 ACP driver → A4 orchestration → A6 Bob
qualification (needs a real Bob install) → T-runs. Briefs in `docs/tasks/agents-*.md`.

## Not now (reasons)
- `exec` driver (`bob run --format stream-json`, `claude -p` …): one-shot only; for Bob it needs an
  API key (SSO is not reused). ACP covers multi-turn work. Revisit when a kind offers neither ACP nor hooks.
- ACP client capabilities `fs`/`terminal`: not advertised; agents use their own tools, so Seyal is
  not a file-write proxy. Revisit with a sandbox story.
- Remote-host agents: drivers keep transport abstract (stdio over a local process or an SSH
  channel); qualification follows REMOTE work.

Managed child runs and native subagents are distinct identities and authority domains (ADR-0007/0008); missing evidence remains unknown, not ready. [Portable agent teams and optional workflows](agent-teams.md) is a proposed post-Foundation design refinement over these same actions, not another runtime: configurable local teams, arbitrary roles and member bindings, optional recipes, bounded ad hoc orchestration. No profession or lead is required; no changed acceptance or delivery order.

The [architecture diagrams](agent-orchestration-completion.md#architecture-diagrams--audited-packaging-and-intended-runtime-boundaries) visualize the **actual current five-crate graph**, the intended logical domain/authority boundary inside today's single runtime, and the delegation sequence. The [implementation dependency diagram and PR contracts](agent-orchestration-completion.md#10-implementation-handoff--small-pr-contracts) are the handoff for the existing acceptance work; no new physical architecture prerequisite.
