# ADR-0005: Agent domain logic lives in one pure library crate, `seyal-agents`

Status: accepted (reversible). Covers AGT-052..079; amends the "modules over crates" rule for this one case.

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
