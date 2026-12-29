# ADR-0007: Event-sourced agent runs, monitoring, audit and orchestration

Status: accepted (reversible). Covers AGT-055..064, AGT-068..079; builds on proposed [ADR-05 and ADR-07](proposed.md),
ADR-11 and ADR-14. Overview: design/agent-platform.md.

## Context
Agent records live in memory, are keyed by a reusable name, and vanish when the pane closes. State
comes from several places (reports, screen, process) merged ad hoc in `resolve`. The worktree an
agent was started in becomes a plain cwd; `changes.begin` and leases are manual; worktrees an agent
creates itself are invisible. Orchestration tasks are in memory, an orchestrator polls mail, the
reply depends on the child obeying an instruction, and nothing bounds a runaway tree. Monitoring
and logs, the product's selling point, have no single source of truth.

## Decision
1. **Run** = one agent session occupancy, stable never-reused id, parent/root (the orchestration
   tree), driver (`pty`/`acp`), starter, provider session id, cwd, repo, linked worktrees (with link
   kind `leased`/`reported`/`observed`/`candidate`), git baseline. Persisted owner-only; outlives
   panes and service restarts. Names are display aliases.
2. **Event-sourced.** Every source (process, ACP, hooks, screen, git, Seyal's own actions) becomes
   an `AgentEvent {run, source, source_seq, ms, kind, data}`. One serial reducer per run applies the
   authority precedence (process > protocol > lifecycle hooks > screen > session-hook hints; any
   source may raise a block). State, activity, counters, plan, usage and stall are projections of
   the log, so UI, CLI, MCP, awaiters and the stored record agree. Agents are launched with
   `SEYAL_RUN` so reports bind to the exact run; stale sequences are rejected.
3. **Monitoring is a product surface, not a side effect:** live run tree, per-run *now* (state +
   source, current tool and target, elapsed, turns, tool calls, files, usage/cost when reported,
   plan progress), stall detection, adapter health, one cross-agent inbox for everything blocked.
4. **Logs are audit-grade:** bounded timeline with tool calls, prompts/replies per policy,
   approvals with who decided and how (person via which client, policy rule id, granted run),
   tasks, results, worktrees, commits, checkpoints; redaction at the writer; `run.export` (JSON,
   Markdown) of a run tree. Seyal never copies scrollback or the agent's own transcript; it keeps
   pointers (provider session id, transcript path).
5. **Git evidence is pinned** under `refs/seyal/runs/<run>/{base,head,end}` (end = snapshot of
   uncommitted work via the temporary-index checkpoint path), so diffs survive worktree removal and
   branch moves. AGT-031 attribution rules apply unchanged. A run follows its agent across
   repositories (cd, `git -C`, descendant processes): each repository it is seen in gets its own
   baseline and pinned refs, and earlier changes are labelled untracked, not guessed (AGT-077).
   Pushes are read from the remote-tracking reflog; a forced push pins the replaced sha; pushes
   the reflog cannot show are `reported` from tool events. Seyal never installs git hooks or
   changes git config to observe this (AGT-078).
6. **Retention is policy; cleanup is a confirmed plan.** Prune by age/count/bytes unless pinned;
   pruning removes records and private refs, never worktrees or branches. Worktree cleanup is a
   preview applied only by its digest; dirty, unmerged, live or foreign worktrees need a per-item
   explicit choice.
7. **Hand-off across folders is a new session, never wider access** (AGT-079). An agent limited
   to its folder is not given more reach; a person can hand work to a new agent in another folder
   (any kind), and an agent's request to do so always needs a person's confirmation. Only selected,
   bounded content crosses; `agents.cross_workspace = off` refuses it. No refusal-text detection.
8. **One orchestration task model.** `agent.task` (to existing or new agent, any kind, driver
   `pty|acp|auto`, `thread` for follow-ups), `agent.await` (any/all, bounded, chunked),
   `agent.task_cancel` (optionally the whole subtree). Children are visible `pty` panes by default;
   headless `acp` only when asked. Tasks may wait on others (`after`) and carry their results,
   may be verified by a command bound to the child's tree, and are fixed by follow-ups on the same
   child. Every profiled kind can orchestrate: MCP or `$SEYAL_CLI`, plus the version-matched skill
   placed per profile. Persisted with the run tree;
   `agent.delegate`/`agent.handover` remain aliases. Results carry a labelled source, in
   precedence: ACP turn reply > explicit `agent.result` > hook reply field > transcript selector >
   screen extraction (`inferred`). Results are untrusted data.
9. **Orchestration safety:** depth, concurrency and per-task deadline budgets per root; an await
   that would close a wait-for cycle is refused (`would_deadlock`); cancellation propagates
   children-first and is recorded; no automatic retries (agents mutate files).
10. **Approval routing:** a child's permission request (ACP request or screen-detected block) goes to
   the cross-agent inbox as a Core request. It is decided by a person, by a user-authored policy rule
   (e.g. allow ACP tool kinds `read`/`search` under a root), or by a run holding an explicit, scoped,
   expiring approve grant from a person. Never by an orchestrator by default.

## Consequences
- New on-disk state with documented location, permissions, redaction and `runs.*`/`agents.*`
  settings; `runs.enabled=false` keeps in-memory behaviour.
- Orchestration actions live under `agent.*`; work-board `task.*` stays a separate concept.
- Every feature reads projections; nothing re-derives agent state on its own (removes today's
  ad hoc `resolve` callers over time).

## Ownership, evidence and recovery clarification (18 December 2026)
- Distinguish Core-managed child runs (own process, run ID and scoped authority) from harness-native subagents (parent-owned protocol session or reported claim). Native children have no implicit independent process, filesystem grant, prompt/resume/close/delete or approval delegation; expose control only when explicitly negotiated and qualified. Attribute child updates and permissions to their actual session; do not mix child replies with parent replies. Process exit, turn settlement, and verified objective completion are distinct. Identity binds to Core-controlled launch/occupancy, connection/session and request/turn epoch; stale tokens, sequences and cancellations cannot apply to replacements.
- Core is the sole authority for scoped API/approval decisions, including pane-less ACP jobs. Child scopes intersect the root, caller, target, repository and explicit grants; no implicit inheritance of approval grants or credentials. A detected PTY block can raise attention, never prove a specific permission or authorize an automated keystroke. Only explicitly verified pending request/option and authorized caller can answer; uncertain decisions go to a person. ACP permission mediation is not OS sandboxing.
- Live reattach, cold restore, native provider resume and native fork have distinct outcomes. Never replay tasks/side effects on reconnect; interrupted work remains orphaned/uncertain until reconciled. Native fork requires qualified support and a new identity, no copied grants/credentials; selected-context handoff is a new session, never a native fork (#301/#77/#76).
- Live conversation rendering may stream bounded sanitized messages; archived history reflects actual retention settings and explicit truncation. No hidden transcript collection. Usage is reported-only, unknown if absent; a future local ledger/estimate must distinguish measured usage, estimated API price and actual subscription expenditure, deduplicate replay/fork ancestry and remain optional under #281.

## Proposed post-Foundation team experiment (not an accepted implementation commitment)

See [portable agent teams and optional workflows](../design/agent-teams.md), refining the optional experiment from #389. #164 (design), #170 (portable configuration feasibility), #89 (existing lead/worker journey and optional later experiment) own the review. A portable team definition assigns arbitrary roles to bounded member slots with local bindings; a person or eligible agent can coordinate ad hoc work without a recipe or a mandatory lead. Optional finite recipes use the same task/dependency/result/evidence model (#273/#288/#289); they are data, not new authority or a second scheduler. Core is sole authority for task identity, managed-action scope/approval, budget, durable intent, cancellation and reconciliation; team invocation may link existing run/task/work records but not duplicate their ownership. For this proposal, caller-bound retry-safe admission and reservations precede any effect, one shared invocation ceiling intersects root limits, and gated dependencies require accepted current evidence in addition to settled `done`. Imported definitions cannot launch, alter grants or install integrations; their schema excludes secrets/session state, and locally adopted instructions retain all trust limits. Human roles, qualified PTY/ACP, native subagents and independent managed runs remain distinct. Compare single-agent vs purposefully scoped independent contexts before implementation go/no-go; professions are examples only. No new alpha/Foundation acceptance and no change to the accepted decisions above.

## Local orchestration completion clarification (2026-12-26)

See [local orchestration and task-aware execution completion plan](../design/agent-orchestration-completion.md) for an exact-base source audit, dependencies and acceptance evidence. This is a proposed delivery clarification under existing requirement owners (#89, #388, #134, #467); it does not replace the accepted run/task/ACP decisions or waive existing Foundation, release or security gates.

- Distinguish an explicitly assigned objective (context), a Review work item (acceptance), a Teamwork task (delegated assignment), a run (agent occupancy), and a correlated turn. Link existing records; do not introduce a second task board, duplicated lifecycle, or model-based inference. Manual context and normal shell workflows work without AI. Managed descendants inherit only evidenced links; ambiguous links stay ambiguous.
- For single-shot managed tasks, use task identity plus run/session and submission generation; a follow-up has a new task identity and a link. Evaluate a separate attempt identity only if explicit same-task retries become a requirement. A process, pane, agent alias or provider ID is not task authority. Keep delivery, turn settlement, task result and verified acceptance separate; early replies, child completion, elapsed time and quiet/unknown state do not prove completion or cessation. Durable effects require scoped admission, truthful recovery and no silent replay; only qualified cancellation or exit confirms stop.
- Keep PTY as the first useful local journey; structured ACP is the next qualified driver using the same ownership, not a new harness. Existing lifecycle and safety prerequisites remain; full run history/ACP and remote/mobile are not prerequisites for proving this narrower journey. No mobile extension in this work. Browser feedback reuses the existing [browser dev mode](../design/browser-dev-mode.md) design.
- Optional workflow/Team Pack definitions belong in the planned data-plugin contribution model ([plugin kinds](../design/plugin-kinds.md), [agent teams](../design/agent-teams.md)); only existing typed authorities execute effects. No mandatory coordinator, additional scheduler, model router or coding harness. Autonomous teammate use cases are a later, bounded feasibility evaluation after reliable local orchestration, not an implementation or release commitment. Any change to approved defaults, trust, storage format or roadmap needs its existing owner decision.

The [implementation handoff](../design/agent-orchestration-completion.md#10-implementation-handoff--small-pr-contracts) maps the finite existing PTY repairs, partial local checkpoint and full platform requirements to current issue owners, source seams, negative tests and live evidence. It preserves historical requirement dependencies and does not require full ACP or the complete run archive to correct present PTY defects. A partial checkpoint does not close dependent AGT requirements. Privacy defaults and cancellation during a pending approval require the owner/qualification decisions identified there; fail closed rather than silently assume approval. No new authority, store or scheduler is approved by this clarification.

## Domain ownership clarification (2026-12-26)
The amended [ADR-0005](0005-agents-crate.md) is authoritative for placement: Teamwork owns coordination, delegated task state, dependencies, reservations and receipts; the existing agent domain owns basic agent profiles/turn facts and run projections according to their record ownership; Review owns acceptance evidence. Core owns managed-effect, authorization, process and session authority, and exposes the single action/projection contract. The word Core in earlier decisions describes that authority or the current physical runtime, not ownership of every task algorithm. Use existing Teamwork pack boundaries, no mandatory Core dependency on orchestration, no new pack/service or physical extraction gate. Core/basic-agent/SSH/Kubernetes paths remain usable with Teamwork off, with protective and reconciliation hooks preserved. See [dependency audit](../design/agent-orchestration-completion.md#11-dependency-audit-and-core-independence) and #86. Existing run/turn/task and verification requirements stay intact.

## Run history and recovery on the development branch (2026-12-28)

The agent domain keeps the run projection and its bounded event tail together in a versioned, atomically replaced file. A durable write cannot pair one revision’s projection with another revision’s log. An abrupt exit can lose observations since the last flush. An unconfirmed outcome remains orphaned on cold restore. A tentative live successor neither settles nor rewrites the previous owner’s records before the handoff commits. Malformed, linked, unreadable and future records are counted and left alone.

The history lock is a leaf. File commits use the same state-directory writer fence as the existing task and approval stores. Those stores retain their own authorities and recovery contracts. A run carries only a bounded display copy of relevant receipts. Archived paths, names, session handles and reported messages confer no permission. Text excerpts and Git object retention are separate opt-ins. The operator reviews an exact cleanup digest before any removal.

Private Git refs use a bounded transaction journal in the same atomic run record. Before refs
change, `pending_git` records the proposed bounded link set while the worktree projection remains
the original state. On committed owner restore, recovery verifies each repository identity and
either observes the original refs or compare-and-swaps exactly the proposal back to the original.
Missing or displaced refs leave the marker and a visible problem; cleanup, scans, pinning and
resume/takeover claims remain blocked. This is process-crash recovery using the local filesystem's
reported durability; it does not claim recovery from arbitrary hardware or filesystem failure.
Tentative handoff does no journal recovery writes. A
successful ref update is published by atomically replacing the row with the proposed projection.
Prune writes the same marker before removing private refs, so an interrupted prune restores its
original pins instead of guessing whether cleanup completed.
