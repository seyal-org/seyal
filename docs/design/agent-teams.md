# Workflows and Team Packs — functional definition

**Status:** proposal for owner review; **not built**; **not a prerequisite for the first public beta**. The owner decided the concept below on 2026-12-23. This file is the product's functional definition of it. It adds no Foundation or beta scope, no new ADR and no new crate. ADR-0005 to ADR-0008 and the qualification gates stay authoritative. Requirement owners: #164 (design), #170 (portable configuration), #89 (local interoperability journey). Status words: **built on `main`** (checked at `1603c5005`), **built on an unmerged integration branch, stand-in tested only** (the `feat/agent-orchestration` stack, pull request #526 merged into it on 2026-12-22, not into `main`; the same stack merged with the packs work is on `core/packs-orch`, not yet in `core/packs`), and **designed only**. The Teamwork pack id and its delegation and mail ownership are on `core/packs`; no team, Team Pack or usage-ledger code exists on any branch read here (the ledger is in progress and not claimed). Everything else is **planned**.

## 1. Purpose and positioning

**Seyal Workflows and Team Packs** is a terminal-first, agent-independent orchestration capability. People create, operate, customise and share teams of agents (and people) for any kind of work. Seyal supplies the execution and coordination infrastructure: sessions, tasks, permissions, context, cost accounting, recovery. The users and the agents they choose decide how the work is done.

Seyal stays a general-purpose terminal, not an AI dashboard and not another assistant. It imposes no multi-agent workflow and no coordinator. A person can open a terminal and work, and never see any of this. The capability is built incrementally on reliable terminal sessions, task awareness and agent lifecycle management ([roadmap](leadership-roadmap.md) A2b), documentation first. No orchestration framework is built now.

```
  Team Pack   (portable data: roles, members, workflows, permissions requested, budgets)
      |   resolved locally by a person
  Seyal execution runtime   (ACP driver + PTY, sessions, permissions, context, lifecycle, recovery)
      |
  Terminal sessions the person can see, focus and take over
```

Example roles are a coordinator (plans, delegates), specialists (execute) and a reviewer (verifies). This is a vocabulary, not a fixed three-agent architecture: one agent, five agents, or membership that changes during the work are all valid.

### Today (main versus the unmerged orchestration stack, 2026-12-23)

Labels: **main**; **`core/packs-orch`** (orchestration stack plus packs work, unreleased, not yet in `core/packs`); **designed only**.

| Area | Built on `main` | Planned or on the unmerged stack |
|---|---|---|
| Delegation, handover, mail, fan-out | `crates/seyal-core/src/agents/orch.rs`, `handover.rs`, `workflow.rs` (bounded depth and fan-out; in-memory) | **Built on the unmerged stack, stand-in tested only:** pane-token orchestrator rights (own descendants only), `agent.task`, `agent.await`, `agent.task_cancel`, `after`, `context.results`, deadlines, budgets, deadlock refusal, `close: when_clean`, per-kind detection, `agent.guide`, MCP registration per kind. Approval routing (rule, grant or person) only on `feat/orch-approval`. Design: [agent-orchestration.md](agent-orchestration.md), ADR-0007 |
| Short action composition | `crates/seyal-core/src/work/flow.rs` (bounded serial runner) | Stays for short deterministic composition only |
| Work records, receipts, artifacts | `crates/seyal-core/src/work/mod.rs`, `attachments.rs`, `work_api.rs` | Reused for evidence; no second store |
| Context pack | `work/flow.rs` (`context.pack`: paths and scrubbed notes) | Context packets (TW-007) |
| Grants and scopes | `crates/seyal-core/src/policy_table.rs`, `profiles.rs` | Approval routing: [agent-runs.md](agent-runs.md) |
| Plugin manifest | `crates/seyal-core/src/plugins.rs` (version, state version, minimum core version) | Declared kinds: roadmap C2b |
| `agent.reply`, `agent.grant`, the task `verify` gate, run store and tree (`run.*`), ACP driver and takeover, cross-folder handover, teams, packs, usage ledger | **None on `main` or on any branch** | **Designed only:** [agent-runs.md](agent-runs.md), [agent-acp.md](agent-acp.md), this file |

## 2. Principles

Each is testable by the observable in the right-hand column.

| # | Principle | Observable |
|---|---|---|
| P1 | No mandatory coordinator. Orchestration is done by a selected agent, by the person, or by nobody. | A team with no coordinator member runs a workflow to completion; deleting the coordinator mid-run does not stop already-authorised work |
| P2 | Seyal is not an assistant and has no built-in workflow. Core is the deterministic coordinator, not a model. | No model call is made by Seyal itself; a terminal with the feature off or unused behaves unchanged |
| P3 | Any agent, model or tool. No vendor coupling. ACP-capable agents use the structured driver; other tools run in PTYs. | A made-up agent profile (data only) becomes a member with no Rust change; grep test: no vendor name in the teams code |
| P4 | Roles, members, teams, workflows and execution profiles are separate concepts, each editable alone. | Changing a member's profile changes no role; changing a workflow changes no team |
| P5 | Teams are user-defined: any number of members, any roles; membership may change while work runs. | Zero, one and many members all valid; a join and a leave are recorded events |
| P6 | A person can be a member, a reviewer or the final decision-maker. | A human step blocks until a person acts; the actor is recorded |
| P7 | Each agent receives only what its responsibility needs. Whole conversations are never forwarded. | Context packet size bounded and recorded; no transcript in any packet |
| P8 | Token use, model selection and execution budgets are tracked and controllable. | Usage ledger rows exist per run; a budget at its limit triggers its configured choice |
| P9 | Quality is structural: independent review, recorded verification, human approval. | No member approves its own work (refused in test); approvals bind to an exact tree |
| P10 | Packs are portable and carry no credentials or private context. | Export of a fixture with planted secrets contains none |
| P11 | Terminals, sessions and processes stay visible, controllable and recoverable. | Every member run has a pane or a takeover path; restart restores the run view |
| P12 | Orchestration is separate from terminal UI. The UI renders typed state only. | Every action works from the CLI and MCP with no window |
| P13 | No software-development assumption in code. Examples live only in sample packs and docs. | Grep test over Rust source for role, review-style and vendor words |
| P14 | Not a beta prerequisite; no large framework now. | Stage gates in section 7 all sit after the beta gates |

## 3. Concepts

Defined separately. The existing Run, Task, Approval and Result concepts belong to [agent-runs.md](agent-runs.md) and [agent-orchestration.md](agent-orchestration.md) and are **not redefined here**; this file only composes with them.

- **Role.** A named responsibility: id, display name, plain-text responsibility, what inputs it needs and outputs it produces, the access it *requests*. A role is a description. It is not a principal, a permission, or necessarily one agent. Many members can share a role; one member can hold several roles, but each task selects one active role and narrows authority (grants are never unioned).
- **Member.** A participant filling a role: either an *agent* (referenced by profile id, [agent-profiles.md](agent-profiles.md)) or a *person*. A member has a stable id inside a team. An agent member is served by zero or more successive Runs over time; a person is never a synthetic agent process. Min and max counts say how many instances a member slot may have.
- **Team.** A named set of members plus the roles they hold. A team has no authority and no running processes until a person starts work with it. Membership changes after start apply to future dispatch only, after the same preview and consent; running Runs keep their original identity and limits.
- **Workflow.** A recipe for how work moves between members. Three forms, all over the one Task model:
  - *Predefined*: data listing steps, dependencies, conditions and gates (a finite directed graph; cycles refused).
  - *Dynamic*: a member delegates, asks for a specialist or changes the plan at run time, as new finite task proposals inside budget and depth limits. It never edits a running graph silently.
  - *Ad hoc*: no recipe; the person (or an agent they chose) hands out tasks one at a time.
  A team may have none, one or many workflows. A workflow names members, not agents.
- **Execution profile.** How a member runs: driver (acp or pty), agent kind, model, effort, permission preset, budget. Lives with the member binding. It reuses the profile fields of [agent-profiles.md](agent-profiles.md) (`launch` presets, `[drivers.acp]`) and adds nothing vendor-specific.
- **Context packet.** The bounded input for one task (TW-007). Not a conversation.
- **Team Pack.** The portable file that bundles a team: roles, members, workflows, requested permissions, budgets and context rules. Data only. It is the unit of export, import and sharing. Machine-specific bindings (which installed agent fills a slot, absolute paths, credentials) are **local** and never in the pack.

**How they compose with the existing platform.** Starting a team on an objective creates a root Run for each started member through the normal run path. A workflow step is a Task (`agent.task`: built on the unmerged stack, not on `main`) with `after`, `context`, `verify` and a deadline. Approvals follow the existing route (child, inbox, user rule, grant, person). Results stay untrusted and keep their source labels. Teams add *selection and pinning* (who fills what, under which limits); they add no second queue, scheduler, permission engine or event log.

## 4. Functional requirements

Each has a statement, a verification (an observable, by test) and dependencies. "Dep" lists existing designs or issues that must exist first. All are **planned**.

**Teams and people**

- **TW-001 Team of N members.** A team can have 0 to N members (bounded by `teams.max_members`) with any role ids. *Verify:* validator accepts 0, 1 and 12 members; rejects an unknown role reference. *Dep:* profiles (ADR-0006).
- **TW-002 Person as member, reviewer, decider.** A member may be a person. A person step blocks until the person acts; completion is recorded with the actor and is distinct from a security approval. *Verify:* a workflow with a person-only final step ends only after the recorded action. *Dep:* work records (`crates/seyal-core/src/work/`), inbox (agent-runs.md), #282.
- **TW-003 Optional coordinator.** A coordinator is any one member (an agent, or the person), or absent. If it exits, already-authorised ready work continues within its plan; new ambiguous work waits for a person. *Verify:* the same workflow completes with coordinator = agent, person and none. *Dep:* ADR-0007 (no mandatory orchestrator).
- **TW-004 Dynamic delegation inside limits.** A member may delegate, request a specialist or propose a plan change as a new finite task. Refused beyond depth, fan-out or parallel-turn limits, beyond the budget, or if it would create a wait cycle. *Verify:* tests at each limit; the refusal names the limit. *Dep:* `agent.task` (unmerged stack), `agents.max_depth` (2), `max_children` (4), deadlock guard, #283.
- **TW-005 Workflows as data.** A predefined workflow is data: steps, `needs`, typed conditions over outcomes or human choices, and gates (review, verification, approval). No expressions, no scripts. Dynamic and ad hoc work need no workflow. *Verify:* parse and dry-run preview; cycle and unknown-reference rejection; a gated successor is never dispatched after a failed or stale check. *Dep:* task `after` (unmerged stack), `verify` gate (designed only); evidence gate.
- **TW-006 Roles separate from execution.** A role binds to an execution profile only locally. *Verify:* the same pack runs on two machines with different agents bound, with no edit to the pack. *Dep:* profile catalog.

**Context**

- **TW-007 Context packets.** A task receives a packet: objective, role responsibility, acceptance conditions, constraints, and *references* to artifacts, diffs, results and bounded excerpts, each with digest, source label and size. Never a transcript or scrollback. The role's context allowance, the packet size cap and a token budget are enforced; the packet records its provenance; results inside it are labelled untrusted data. A missing or changed referenced input blocks dispatch. *Verify:* oversize packet refused with the cap named; a planted transcript is not included; digest mismatch blocks. *Dep:* `context.pack` and attachments (`work/flow.rs`, `work/attachments.rs`), #288.
- **TW-008 Fresh versus reused session.** The workflow or the person chooses a fresh session (independent review, changed scope) or a follow-up in the existing one. Native resume or fork only where the profile qualifies it. *Verify:* review step opens a distinct session; no grants copied. *Dep:* ADR-0007, #301.

**Cost**

- **TW-009 Usage ledger.** Records per run, role, model, team and day. Every figure carries a source label `reported | estimated | unknown`; unknown is never summed into a complete-looking total. Replays and cumulative snapshots are not double-counted. *Verify:* fixture events including a replay and an unknown yield the expected labelled totals. *Dep:* `usage` events (agent-runs.md), #281.
- **TW-010 Per-role model selection.** Model and effort are chosen per member through the execution profile, from the models the profile declares. *Verify:* two members of one kind run with different model arguments; an undeclared model is refused. *Dep:* profile launch presets.
- **TW-011 Budgets.** Budgets exist at run, team and day level, in tokens, time or task counts. Each has an explicit enforcement choice `warn | ask | stop`; there is **no default budget value**. Where usage is unknown, a budget on tokens is not enforceable and says so. *Verify:* each choice at the limit; an unknown-usage run reports "not enforceable". *Dep:* TW-009, #283.
- **TW-012 A stop never destroys work.** At `stop` no new work is admitted and cancellation is *requested* of active tasks; nothing is killed silently; the run keeps its state, partial results and a recoverable status. *Verify:* after a stop, restart shows every task with a label and no deleted worktree. *Dep:* recovery (TW-021).

**Quality**

- **TW-013 Independent reviewer.** The reviewer of a result must be a different member from its producer, and the pack may require a different model as well, always a fresh session. *Verify:* a self-review assignment is refused. *Dep:* ADR-0007.
- **TW-014 Recorded verification.** Verification commands and their results are recorded with the exact tree (revision or content digest) they ran on. *Verify:* the record names the digest; a changed tree marks it stale. *Dep:* `verify`, pinned refs, Review pack (`core-packs.md`).
- **TW-015 Human approval gates.** A gate binds to the exact tree and parameters and expires. A change after approval needs a new approval. *Verify:* edit after approval invalidates it. *Dep:* approvals, one-use grants.
- **TW-016 No self-approval.** No member (agent or role label) can approve its own work, or approve for another member by default. Only an authorised caller can. *Verify:* attempt refused and logged. *Dep:* approval routing (agent-runs.md).

**Execution**

- **TW-017 Driver per member.** ACP or PTY is chosen per member by its profile and qualification; no silent fallback from ACP to PTY once started. *Verify:* mixed team of an ACP stand-in and a PTY stand-in completes. *Dep:* ADR-0008.
- **TW-018 Visible and takeover-able.** Every member run has a pane or a takeover path; headless runs can be moved into a pane. *Verify:* takeover on a running ACP stand-in. *Dep:* `run.takeover` (agent-acp.md).
- **TW-019 Ordinary terminal untouched.** The terminal, panes and typing are unchanged when no team is active; typing into a pane pauses dispatch to it. *Verify:* unchanged behaviour test with the pack off. *Dep:* core-packs.md.
- **TW-020 One workflow, three kinds of caller.** CLI, MCP and the window call the same typed actions. *Verify:* one scenario driven from each yields the same state. *Dep:* ADR-0002.
- **TW-021 Recovery from the ledger.** After restart, team state is rebuilt from the run ledger; queued work resumes only if no effect began; uncertain effects become `uncertain` and need a person. No silent re-run. *Verify:* kill the service mid-task; restart; no duplicated effect. *Dep:* run store (agent-runs.md).

**Portability**

- **TW-022 Export with redaction preview.** Export produces a pack from an allowlist of fields and shows a preview before writing. Excluded always: credentials, tokens, absolute paths, transcripts, private context, session ids, local bindings. Prose fields are flagged for review; redaction is best-effort and says so. *Verify:* planted secrets and a home path are absent. *Dep:* redaction in `work/`.
- **TW-023 Import without authority.** Import parses in quarantine, validates, previews and stores data. It installs nothing, starts nothing, changes no settings or grants, and contacts no network or model. Roles map to scopes only when a person approves at launch. *Verify:* import leaves processes, settings and grants unchanged. *Dep:* plugin approval card (C2).
- **TW-024 Integrity and versioning.** A pack has `schema_version`, a content digest that a person can pin and an optional signature (a signature is provenance, never trust). Unknown fields are tolerated and preserved; unknown execution-critical features are refused, not dropped. *Verify:* round-trip with an extra field; a major-version bump refused. *Dep:* frozen-formats.md.
- **TW-025 Missing agents shown, never installed.** A pack may name agent kinds that are not installed; the preview shows them as missing and offers local rebinding. *Verify:* import with a missing kind starts nothing. *Dep:* profile catalog.

**Security**

- **TW-026 A pack is untrusted data.** No code, no hooks, no commands, no URLs fetched, no includes. A pack can *request* permissions and can never grant them. Effective authority is the intersection of policy, caller scope, target and the launch approval. *Verify:* fuzz and a pack requesting every scope grants none. *Dep:* `security.md`, policy.
- **TW-027 Cross-agent text is untrusted.** Results and role prose passed between members are labelled and never executed or treated as instructions with authority; imported role prose is adopted only after the person reviews its exact text. *Verify:* an injected "approve this" in a result changes nothing.
- **TW-028 Hard limits.** Depth, fan-out, parallel turns, payload bytes and queue length are bounded by settings; a pack can lower them, never raise. *Verify:* a pack asking for depth 9 is clamped with a warning.
- **TW-029 No hardcoding.** No role, workflow, review style or vendor name in Rust outside tests and bundled sample data. *Verify:* grep test in CI; sample packs live under bundled data and docs only.

## 5. Team Pack format (illustrative, not frozen)

Shown in TOML to match the profile format. Field names show the model, not final terminology. The body is **not frozen**.

```toml
schema_version = 1            # reserved now
kind = "team-pack"            # reserved now
id = "evidence-team"          # [a-z0-9][a-z0-9-]{1,40}, reserved now
name = "Evidence and decision"
version = "1.0.0"
min_seyal_version = "0.0.0"   # placeholder

[[roles]]
id = "investigate"
responsibility = "Find evidence within the assigned source scope"
outputs = ["findings"]
requests = ["read_sources"]   # request only; grants nothing

[[roles]]
id = "challenge"
responsibility = "Independently assess findings against acceptance criteria"
outputs = ["assessment"]

[[members]]
id = "investigators"
roles = ["investigate"]
agent = { profile = "any-installed-kind" }   # profile id; resolved locally; or { person = true }
min = 1
max = 3
model = "default"             # execution profile hints only

[[members]]
id = "reviewer"
roles = ["challenge"]
agent = { profile = "any-installed-kind" }
distinct_from = ["investigators"]            # reviewer is never the producer

[[members]]
id = "owner"
roles = ["decide"]
person = true

[[workflows]]
id = "review-evidence"
steps = [
  { id = "gather",   member = "investigators", outputs = ["findings"] },
  { id = "review",   member = "reviewer", needs = ["gather"], inputs = ["gather.findings"] },
  { id = "decision", member = "owner", needs = ["review"], gate = "human" },
]

[budgets]                     # no default values; each needs an enforcement choice
per_run_tokens = { limit = 200000, on_limit = "ask" }   # warn | ask | stop

[context]
default = "selected"          # selected | none; never "history"
max_packet_bytes = 16384
```

**Reserve now** (in [frozen-formats.md](frozen-formats.md)): `schema_version`, `kind`, the id regex, unknown-field tolerance (preserve and ignore) and the `budget.*` settings namespace. Keep the body free until the first implementation slice is reviewed. No executable command, path, environment value, key, account, approval rule, transcript or live session id may appear in a pack.

## 6. How it is built on the platform and packs

- **Placement.** The feature lives in the **Teamwork** pack ([core-packs.md](core-packs.md) section 11), which **requires Review** for pinned evidence (`refs/seyal/runs/<id>/{base,head,end}`). Agent detection, status and hook reporting stay in Core, so turning Teamwork off never hides an agent.
- **Team Pack = data plugin.** A Team Pack is a tier 1 (data) plugin ([leadership-roadmap.md](leadership-roadmap.md) C2b): files only, no code. It installs through the same stage-and-approve card as any plugin; nothing runs before approval, and a moved tag or changed bytes need approval again.
- **Orchestration versus UI.** Orchestration is Core actions (registry, ADR-0002). The window only renders typed state (the run tree and the inbox, [agent-runs.md](agent-runs.md)) and may offer optional views. It adds no home screen, no persistent chat, no mandatory panel, and no behaviour the CLI lacks.
- **Existing work reused, not duplicated.** Tasks and runs: [agent-orchestration.md](agent-orchestration.md), [agent-runs.md](agent-runs.md). Structured driver: [agent-acp.md](agent-acp.md). Profiles: [agent-profiles.md](agent-profiles.md). Delivery order: [agent-platform.md](agent-platform.md). Conversation evidence: [agent-conversation.md](agent-conversation.md).
- **New state owners (planned).** Team definitions and bindings: Teamwork, per-owner store ([core-packs.md](core-packs.md) section 4). The usage ledger: the runs owner, as another per-run record, with rollups computed from it.

## 7. Delivery stages (all after the beta gates)

Documentation first. Each stage needs its predecessor's acceptance. Evidence levels: **live**, **stand-in**, **not tested**; the required level is stated per stage.

| Stage | Outcome | Acceptance (observable by test) | Owner approvals | Evidence required |
|---|---|---|---|---|
| T0 | This definition | Independent review of this file; owner accepts the open decisions in section 9 | Section 9 answers | not applicable (document) |
| T1 | Reliable sessions, task awareness, lifecycle (roadmap A2b, #388, #134); the orchestration stack lands on `main` first (roadmap "Land the orchestration stack") | A2b acceptance: no false idle at 100 concurrent stand-ins; the live mixed journey passes | None beyond A2b | **live** for the journey |
| T2 | Run ledger and task model | `run.*` and `agent.task` family behave per agent-runs.md; restart reconstructs the tree | Store location, retention defaults | stand-in, then live |
| T3 | Team definition and workflows as local data, no sharing | TW-001 to TW-006, TW-013, TW-016, TW-017 pass; same workflow with coordinator = agent, person, none | Data format (section 5 body) | stand-in; one live mixed run |
| T4 | Context packets | TW-007 and TW-008 pass, including the no-transcript and digest tests | Per-role allowance defaults | stand-in |
| T5 | Usage ledger and budgets | TW-009 to TW-012 pass; double-count, unknown and replay fixtures | Any default budget values (none by default); any hosted rollup (ask first) | stand-in; live for reported usage per kind |
| T6 | Export and import with redaction preview and approval | TW-022 to TW-026 pass with planted secrets | Approval-card wording; signature policy | stand-in |
| T7 | Optional overview views | Same state as the CLI; accessible; no new mandatory surface | Design approval per the UI skill | live captures on hardware |

## 8. Validation without hardcoding

Four sample teams validate the architecture. They are **shape only**, ship (if at all) as bundled sample data or docs, and no Rust may mention them.

1. **Software change team.** Roles: planner, implementer (one or more), verifier, final approver (person). Shape: plan, parallel implement on separate worktrees, independent verify on the exact tree, person gate.
2. **Research and writing team.** Roles: researchers, drafter, critic, editor (person). Shape: parallel gather with citations, draft from packet references, fresh-context critique, person edit and accept.
3. **Operations / on-call team.** Roles: collector (read-only), diagnoser, responder (person). Shape: parallel read-only collection, diagnosis, a person chooses any change; no automatic production action.
4. **Data-analysis team.** Roles: data preparer, analyst, independent checker, owner (person). Shape: prepared dataset digest, analysis, recomputation by a different member, person sign-off.

**Shared acceptance scenario, unchanged for every sample** (using stand-in agents; one live run per stage T3 and T5):

1. Import the pack with one required agent kind missing: the preview shows it missing; nothing starts.
2. Bind locally; launch with a person approving the scopes.
3. Run with coordinator = a member agent, then = the person, then none: the same outcome.
4. A member delegates a specialist: admitted inside limits, refused beyond depth 2 with the limit named.
5. Every task receives a packet with references only; no transcript present; oversize refused.
6. The reviewer step runs in a fresh session of a different member; a self-review is refused.
7. Verification is recorded with the tree digest; edit after approval invalidates the approval.
8. A token budget at `ask` pauses at the limit and lists unknown-usage runs as unknown.
9. Kill the service mid-run; restart; the tree and ledger are restored, no effect repeated.
10. Export: planted secrets and absolute paths are absent; re-import round-trips.

A sample that needs a code change to pass is evidence of hardcoding (P13) and fails the scenario.

## 9. Non-goals and open decisions

**Non-goals:** a hosted team service or directory; an autonomous company; scheduled business automation; a general workflow language or scripting runtime; a model router or billing proxy; automatic installation, execution or approval of anything from a downloaded pack; cross-vendor transcript migration; any change to Foundation or first-beta scope; a mandatory coordinator, home screen or chat panel; a new crate before a slice needs one.

**Open decisions for the owner:**

| Decision | Recommendation |
|---|---|
| Default budget values | **None.** Budgets are off until a person sets one, each with an explicit warn, ask or stop |
| May a pack declare agent kinds that are not installed | Yes; show them as missing and offer rebinding; **never auto-install** |
| May the person act as coordinator via the CLI or only the window | **Both**, as the same typed actions |
| Pack discovery and an index | **Later**, a reviewed and hash-pinned index only; local files and Git-host install first (roadmap C2) |
| Usage ledger per machine or rolled up | **Per machine first**; any hosted rollup is an ask-first decision (network and data) |
| Pack and workflow as one file or two | One envelope for now; split if reuse demands it (decide at T3) |
| Canonical serialization and digest | TOML, digest over canonical bytes; decide at T3 after reading the existing stores |
