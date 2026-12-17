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
