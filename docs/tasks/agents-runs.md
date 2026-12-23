# Task A3: event pipeline, persistent runs, monitoring, evidence, audit, retention (AGT-055..059, 068, 071, 072, 076..078) — branch agents-runs
Depends on A1 (parallel with A2). Read ADR-0007, design/agent-platform.md, design/agent-runs.md. This is the backbone; A4/A5 build on it.
Owns: seyal-agents/{event,reduce,monitor,runs}.rs; Core new modules src/agents/pipeline.rs, src/agents/sources/{process,screen,hooks,git}.rs, src/runs_api.rs; hook points in agents/lifecycle.rs (start/close), discover.rs (detect/exit), activity.rs (subagents), agents_api.rs (prompt/wait read projections), vcs.rs (refs/seyal/runs/*), settings `runs.*`/`agents.stall_after_secs`, docs/config.md, config.example.toml, docs/security.md.
Steps:
1. `AgentEvent` + reducer with the precedence of agent-platform.md; property tests over interleavings; per-source sequence checks.
2. Pipeline: per-run serial apply (one lock or channel per run, no global lock on the hot path), publish `run.updated` coalesced ≤4/s, persist applied events. Launch every agent with `SEYAL_RUN`; reports carry it; foreign/stale refused.
3. Port today's state sources onto it: report channel and socket reports → hooks source; screen observation → screen source (manifest rules, raise-only block); process supervisor → process source. Replace ad hoc `resolve` callers with projections; agent.get/list/wait/prompt results unchanged.
4. Run store ($STATE/runs, 0700/0600, atomic, redaction at writer, quarantine corrupt, restart ends dead runs `service_stop`); run created on start/detect, ended on exit/close/detach; automatic baseline and lease for `agent.start {worktree}`.
5. Monitoring projections: now, stall, health, inbox, rollups; `run.now`, `run.tree`, `run.inbox`.
6. Evidence: pinned refs base/head/end, `run.changes`, `run.diff`; worktree discovery (list diff per repo shared per tick, Linux /proc cwd, hook `worktree_create`).
   6a. Multi-repo (AGT-077): `RepoLink` list; path → repo via `--git-common-dir` cache; sources hook cwd/file, tool target and `git -C`, descendant cwd, pane OSC 7; per-repo baseline, refs and `run.diff {repo}`; `runs.max_repos`.
   6b. Pushes (AGT-078): per-repo reflog read position for `refs/remotes/*` `update by push`; attribution by live window, upgraded by matching tool event; `--is-ancestor` check → `rewritten`, pin `pushed-over/<n>`; reported fallback; no hooks or config writes.
7. Timeline bounds and text policies; `run.timeline` paging; `run.export` json/markdown.
8. Retention, auto prune, `run.cleanup` plan/digest/apply; `run.pin`.
9. Restore after restart: offered on the startup card (`core.restore_card`), started only by an explicit `resume.run` (no automatic resume), pty resume through the profile `resume` argv in restored panes (STATE-005/008 rules, made profile-driven), `resumed_from` link; ACP resume hook for A5.
Tests: design/agent-runs.md "Tests" (stand-ins, temp repos, private state dir); perf: 50 live runs in 5 repos → one worktree list per repo per interval, event apply p99 < 1 ms, no regression in PTY throughput gates.
Final note <= 6 lines.
