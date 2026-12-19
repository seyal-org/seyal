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
