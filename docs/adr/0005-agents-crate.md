# ADR-0005: Agent domain ownership and package boundaries

Status: accepted, amended 2026-12-26 (reversible). Covers AGT-052..079. The current delivery and dependency decision is in the final section; the earlier physical crate proposal below is historical/conditional, not an implementation prerequisite.

## Context
Agent support is ~6k lines across `agents/` (including `integ.rs`), `agent.rs`, `hooks.rs`,
`integrations.rs` and `activity.rs`, all methods on `Runtime`. Their state shares one in-memory
grab bag (`agents::Inner`: mail, tasks, fans, plans, manifest, subagents, comments). Vendor
knowledge is spread over five files with different agent lists. Nothing stops agent code from
reaching into PTY, layout or storage internals, and none of it can be tested without a runtime.
The planned work (profiles, run ledger, orchestration) roughly doubles this surface.

## Options
1. **Keep modules in seyal-core.** No new manifest. But the boundary is only a convention, and it has
   already eroded (Inner, duplicated installers).
2. **Separate orchestration service/client crate** that drives Core over the client protocol.
   Rejected: the safety guarantees (deliver only when the target is idle and nobody types, bind to
   the original session, pane-token spawn limits, approvals) must be enforced inside the server; a
   client cannot enforce them, and it adds a process to supervise.
3. **One crate per agent kind or plugin per kind.** Rejected: this is the shape that gave the
   reference multiplexer 17 near-identical installers (see design/agent-profiles.md).
4. **One pure domain crate, Core does the effects.** Chosen.

## Decision
The original pure-library extraction proposal below is historical. The accepted amendment at the
end of this record governs current ownership and package placement.

`crates/seyal-core/crates/seyal-agents` (library, `publish = false`, Apache-2.0), a path dependency of
seyal-core and a member of the root dev workspace. It moves with seyal-core when that becomes its
own repository. seyal-term never depends on it (Term uses the versioned client interface).

**In the crate (pure: data in, data or plans out; `std::fs` only for its own store and given paths):**
- `profile`: schema, loading, merge of built-in + user profiles, validation, bundled defaults.
- `detect`: screen rules → inferred state; process-name/alias matching.
- `launch`: argv from profile + preset (model, effort, permission, resume); weakening flags.
- `integrate`: per-*mechanism* install/uninstall *plans* (json-hooks, toml-block, command,
  plugin-file) and the hook payload field mapper.
- `event`: `AgentEvent`, the one normalized, sequenced, source-labelled fact type every source
  (process, protocol, hook, screen, git, Seyal actions) is turned into.
- `reduce`: per-run state reducer with the authority precedence (design/agent-platform.md).
- `monitor`: projections over events (now/activity, counters, plan, usage, stall, inbox).
- `acp`: Agent Client Protocol types, line codec and session state machine (ADR-0008).
- `policy`: user-authored approval rules, evaluated purely.
- `runs`: run record, timeline, retention policy evaluation, export, the on-disk store.
- `orch`: orchestration tasks, await graph (deadlock refusal), budgets, result-source precedence.

**Stays in Core:** action registry and schemas, PTY delivery, ACP child processes and their I/O
threads, process scans, git invocation (`gitsafe`, `vcs`), tokens/scopes/approvals, publishing
events, threads and timers, in new modules (`agents/pipeline.rs`, `agents/drivers/`,
`agents/sources/`, `runs_api.rs`, `orch_api.rs`, `acp_api.rs`), not as more `Runtime` methods.

**Dependencies:** only crates Core already uses (`serde`, `serde_json`, `toml`, `regex`, `sha2`).
No dependency on seyal-core, PTY, GPU or async runtime. A test asserts the dependency tree.

## Consequences
- `cargo test -p seyal-agents` covers profiles, detection fixtures, install plans, ledger and task
  transitions in milliseconds without a daemon.
- Core's agent modules shrink to action handlers that call the crate and perform effects.
- Moving code happens in a no-behaviour-change step first (task `docs/tasks/agents-crate.md`).
- Revisit only if a second consumer needs a different effect layer (e.g. a remote host agent).

## Delivery boundary (18 December 2026)
The accepted pure-domain boundary is the target after the Foundation gate. #388 owns only the existing PTY integration/lifecycle correction, with modules as the default and no prerequisite crate extraction. #86 records evidence and an independent architecture review of any physical extraction before the post-Foundation A1 work changes manifests/dependency checks. If evidence does not justify extraction, keep the same pure boundary as modules and revise this ADR explicitly. No separate service, additional agent-kind crates, or new Foundation work. #265–267 and #286 retain their full acceptance; reuse and credit the narrow slice delivered by #388.


## Accepted amendment — orchestration is a Teamwork domain, not an execution-kernel dependency (2026-12-26)

Owner decision: preserve a usable headless execution runtime independently of agent orchestration, without delaying the current orchestration completion work. Main `0ee69b1bb305293f75dce13a44de63e9feb864f9` already has the first-party [Core and packs](../design/core-packs.md) architecture. Teamwork owns delegated tasks, fan-out, mail, task records and dispatch; Core owns individual agent control and the effect/authorization boundary. This amendment supersedes the earlier mandatory `seyal-core` path dependency on a library containing orchestration and the no-behavior-change crate-move prerequisite. It preserves the pure domain boundary, not an unconditional crate split.

- **Execution kernel:** sessions, PTY/process supervision, layout, settings, events, persistence primitives, admission, tokens, managed input/draft protection, requests and approvals remain usable without Teamwork. The product's basic individual-agent detection, launch, control and attention still work with Teamwork off; keep their existing Core action ownership, qualified evidence and safety. Put agent-specific profile/evidence/reducer code in the existing agent domain, not provider branches in generic PTY/layout/kernel code. Core's role as the sole managed-effect authority is unchanged.
- **Teamwork:** first-party optional coordination domain (not an executable plugin) owns delegated task identity/state, scheduling/admission reservations within Core's authorized scope, dependency/reply/wake policy, retry/reconciliation and its task store. Use current `packs/teamwork.rs`, action owner table, `PackHooks`, `PackCtx`/ `PackRunCtx`, per-agent slots. Teamwork requests validated effects via existing checked paths, never authorizes itself or controls a process independently. Review owns work/evidence, Automation owns jobs/schedules, Remote owns SSH/Kubernetes management and Browser owns its managed browser. Compositions call the existing typed actions with caller/target scope and explicit unsupported/disabled results; no reverse mandatory dependency, implicit grant or second scheduler. Optional workflows are data plugins over these capabilities.
- **One executable/service, modules now.** Reuse existing user-controlled `packs.teamwork=off` and current consent/defaults, not a new Cargo feature, new service, duplicate pack, framework or immediate crate. At the current head the pack is compiled and registered with the runtime even off; this is functional independence, not standalone link-time separation. Off keeps existing PTYs/individual-agent control and protective approval paths, refuses new Teamwork work, and preserves historical/cleanup/authority hooks. Current in-flight driver behavior needs evidence; no assertion that switching already prevents every subsequent coordination effect. Stop new admission and prevent queued/late dispatch, fail closed on unresolved writes or in-flight effects, preserve underlying PTY and human control; require qualified reconciliation or refuse/defer disabling if it cannot be made safe. No silent retry on re-enable, no loss of records, no cancellation claim from timer stop.
- **Dependency direction:** generic Core execution must not require a live Teamwork task record, scheduler, or task-store success to launch, type into or close an ordinary terminal, or require the Teamwork pack to be on for Remote/Automation/basic agent operation. Preserve target-scoped access and approval checks even if Teamwork is unavailable; missing task-scope evidence refuses the managed action, not expands access. Existing named composition and explicit pack cleanup/read hooks do not make Teamwork an execution prerequisite. Do not infer success from import checks alone; `impl Runtime` references are a known blind spot.
- **Incremental implementation:** keep finite #388 PTY correction and required Foundation handoff as already agreed. When touching a seam, put pure transition/decision code with the corresponding domain and use narrowly typed existing effect calls; reduce raw Runtime access and direct cross-domain state reach without growing `ownership.txt`/architecture debt or exposing a general Runtime interface. O1–O4 do not wait for extraction. #86 owns the capability schema, dependency diagram, migration/evidence review and independent decision after Foundation; no new issue or manifest change in this plan.
- **Physical boundary later, evidence-gated:** Core's eventual standalone artifact must have no *required* dependency on the orchestration implementation if a physical split is pursued. A pure `seyal-agents` library containing orchestration is not a mandatory dependency of that artifact. Shared agent profile/turn types needed for basic control may be factored as genuinely lower-level pure data only if justified, not used to import scheduling. Teamwork composition belongs above Core (the existing conditional crate-architecture plan is an option, not an instruction to introduce a kernel/service/platform crate stack now). Choose extraction only when #86 demonstrates concrete compiler-boundary or measured test/build benefit outweighing churn and a safe migration of effects, ownership, protocol and independence checks. Otherwise keep tested modules. No new registry, public SDK, per-provider crates or per-pack compile flags.

Acceptance evidence and current coupling inventory: [completion plan, dependency audit](../design/agent-orchestration-completion.md#11-dependency-audit-and-core-independence). Do not claim the full #86 acceptance, runtime qualification, compiled-out orchestration or release readiness merely from this ADR. No change to release, roadmap, action schemas or existing pack defaults.

For the reviewed visual architecture and implementation dependencies, see [current package graph, logical authority boundary, and delegation sequence](../design/agent-orchestration-completion.md#architecture-diagrams--audited-packaging-and-intended-runtime-boundaries) and [ordered implementation PR contracts](../design/agent-orchestration-completion.md#10-implementation-handoff--small-pr-contracts). These diagrams do not alter the accepted domain decisions or existing prerequisite gates.
