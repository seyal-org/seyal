# Agent runs: record, event log, monitoring, changes, worktrees, audit, retention
(AGT-055..059, AGT-068, AGT-071, AGT-072, ADR-0007; overview: agent-platform.md)

**Development build.** The [action registry](../../crates/seyal-core/src/runtime/specs/runs.rs) exposes `run.list`, `run.get`, `run.timeline`, `run.scan`, `run.changes`, `run.export`, `run.pin`, `run.prune`, `run.resume` and `run.takeover`. The [operator guide](../../website/src/content/docs/agents/coordination.md#inspect-a-run-after-its-pane-closes) covers retention, evidence and cleanup. Other names and record sketches below describe proposals. Release 2026.12.16 predates these actions.

**Goal.** For any agent, during and after the work: which worktree and branch it used, what it
changed and committed, what its subagents and child agents did, and a timeline, kept for a bounded
time and cleaned up safely.

## Existing pieces reused
`changes.begin/get` (baseline + file kinds), `attribution.lease`/`attribution.changes` (AGT-031),
checkpoints via temporary index and `refs/seyal/cp` (AGT-048/049), `worktree.*` safe remove
(AGT-029), subagent claims (`agent.subagent`), handover/delegate tasks, work records, redaction.

## Run record (`seyal-agents::runs`)
```
Run { id: "r-<base36 ms>-<4 rand>", kind, profile_version, driver: pty|acp, names: [(name, since)], host,
      parent: Option<RunId>, root: RunId, started_by: Person | Run(id) | Fan(id) | Task(id),
      session, pane (while live), provider_session, transcript_path,
      cwd, repos: [RepoLink], worktrees: [WorktreeLink],
      subagents: [{id, kind, start, stop, cwd}], tasks: [TaskId],
      started_ms, ended: Option<{ms, reason: exit|closed|detached|service_stop}>,
      end: Option<[{repo, head, snapshot_ref, files: [FileChange], commits: [CommitRef]}]>,
      pushes: [Push],
      resumed_from: Option<RunId>, pinned: bool, bytes }
RepoLink { root (common git dir identity), first_seen_ms, how: start|hook|tool|process|pane,
           baseline: {head, dirty_fingerprint}, before_first_seen: bool }
WorktreeLink { path, repo, branch, how: leased|reported|observed|candidate, first_seen_ms, removed_ms }
Push { repo, remote, branch, old, new, ms, how: reflog|reported, rewritten: bool }
```
Created on `agent.start` and on auto-detection; ended on process exit, `agent.close`, pane/tab
close or detach. `agent.start {worktree}` stores the link as `leased` and takes the attribution
lease; every run in a git repo calls the `changes.begin` path automatically.

## Event log (the timeline) (AGT-072)
The run's `AgentEvent`s, append-only JSON lines: `{seq, ms, source: process|protocol|hook|screen|
git|seyal, source_seq, kind, data}`. The reducer (seyal-agents `reduce`) derives state from them;
the store persists exactly what the reducer applied.
Kinds: `started`, `state{state, authority}`, `turn_start`, `turn_end{stop_reason, reply?}`,
`prompt{text per runs.prompt_text, by}`, `tool{id, kind, title, status, target}`, `plan`, `usage`,
`mode`, `compaction`, `permission_request`, `permission_decision{decider, option}`,
`subagent{id, kind, status}`, `task_out`, `task_in`, `result{source}`, `worktree_seen/removed`,
`checkpoint`, `commit_seen`, `repo_seen{root, how}`,
`pushed{repo, remote, branch, old, new, rewritten, how}`, `ship`, `stall/stall_cleared`, `adapter_error`, `driver_change`, `ended`.
Bounds: `runs.max_events` (5000) and `runs.max_event_bytes` (2 MiB) per run; tool events coalesce
(start+end → one), message chunks coalesce per turn; on overflow the oldest non-pinned kinds
(tool, state) drop first with a `truncated{count}` marker; `permission_*`, `task_*`, `result`,
`ended` are never dropped. Text policies: `runs.prompt_text` and `runs.reply_text`
(`summary` default: first 2 KiB redacted | `none` | `full` up to 64 KiB), `runs.thought_text`
(`none` default). No scrollback, no transcript content (pointers only).

## Monitoring (AGT-068)
Projections (seyal-agents `monitor`), updated per event, served by `run.now` / `run.tree` and the
`run.updated` event (coalesced to ≤ 4/s per run for clients):
- **now**: state + source + since, current activity (last open tool: kind + target, e.g.
  `edit src/auth.rs`), turn count and current turn age, tool calls (total, failed), files touched,
  usage/cost when reported (never estimated), plan `done/total`, mode, subagents, blocked reason.
- **stall**: working, no event and no screen change for `agents.stall_after_secs` (300) → `stall`
  event and an attention item (not a state change; clears on any activity).
- **health**: adapter errors, unknown ACP updates, hook reports rejected as stale, profile not
  qualified for the claimed authority.
- **inbox** (`run.inbox`): every blocked run and pending permission across all roots, oldest
  first, with the exact request to answer.
- **rollups**: per root: counts by state, total usage, files, commits (feeds AGT-024 views).

## Changes and pinned evidence
- Live: `run.changes` = `changes.get` per linked worktree since the run's baseline, plus
  `git rev-list base..HEAD` commits (subject, sha, files).
- At end: write `refs/seyal/runs/<id>/base` and `/head`; with `runs.snapshot_on_end` (default on)
  snapshot uncommitted tracked + eligible untracked files to `/end` through the checkpoint path
  (HEAD/index untouched, exclusions disclosed). Store the file list + stats in the record.
- `run.diff {run, from: base|head|end, to}` works after the worktree or branch is gone.

## Worktree discovery (vendor-neutral)
1. At run start, record `git worktree list --porcelain` for the repo.
2. Re-list on the run's turn ends, at run end and at most every `runs.scan_interval_ms` (30 s)
   while the run is working; one list per repo per tick shared by all runs.
3. A new worktree is linked: `reported` if the hook sent `worktree_create`; `observed` if a
   descendant process of the run has its cwd inside it (where the platform exposes cwd);
   otherwise `candidate` on every run that was live in that repo (ambiguity shown, not resolved).
4. Removal is recorded, never acted on.

## Repositories a run touches (AGT-077)
An agent can `cd` into another repository mid-run, run `git -C other …`, or edit files anywhere.
A run therefore links every repository it is seen working in, not only the one it started in.
- **Sources of a path** (each normalised to its repository with `git rev-parse --git-common-dir`,
  cached per directory; one repository = one common git dir, so its worktrees group under it):
  the start cwd (`how: start`); a hook report's `cwd` or `file` (`hook`); a tool event's target
  path or a `git -C`/`--git-dir` argument in an execute tool's command (`tool`); the cwd of any
  descendant process of the run, sampled on the scan tick where the platform exposes it
  (`process`); the pane's reported cwd (OSC 7) while the agent runs in it (`pane`).
- **On first sight** a repository gets a `repo_seen` event, its own baseline (head and dirty
  fingerprint) and joins the scan set (worktree list, reflog, commits). Changes already present at
  first sight are not attributed: the link carries `before_first_seen: true` when the run had been
  live for more than one scan interval before the sighting, and the view says "changes before
  <time> not tracked".
- **At end** every linked repository gets its own `refs/seyal/runs/<id>/{base,head,end}` and its
  own entry in `end`; `run.changes` and `run.diff` take an optional `repo` and default to all.
- **Outside any repository**: paths reported by hooks or tool events are listed as `reported`
  with no diff and no content.
- **Processes that are not runs**: an agent's background child (not a pane, not started through
  Seyal) belongs to the run whose process tree contains it; its cwd feeds the sources above and its
  changes count toward that run, labelled `process`. A process started through `$SEYAL_CLI` or the
  API becomes its own run with `parent` set, as today.
- Limits: `runs.max_repos` (16) per run; past it a `truncated` marker, never a silent drop.
- Never: walk the filesystem, watch arbitrary directories, or read files a source did not name.

**Current authority boundary.** Hook, ACP-location, and pane-reported paths are retained as
bounded, run/session/generation-correlated reported receipts. They do not trigger repository reads
or create baselines. Process cwd comes from a live descendant in the exact terminal session and
is rechecked against process lifetime; it may identify a repository for a later owner-authorized
scan. Only an explicit owner `run.scan` may attach a newly observed repository, after the existing
local-checkout and caller authorization checks. Background and final scans only refresh already
anchored links. Arbitrary terminal commands are not parsed or executed to discover paths.

## Pushes and rewritten history (AGT-078)
Commits are local evidence; a push is the moment work leaves the machine, so it is recorded.
- **Reflog source.** `git push` to a named remote updates the remote-tracking ref and writes an
  `update by push` reflog entry with old and new sha (verified, including forced pushes). On each
  scan tick and at run end, for every linked repository, read new entries of
  `git reflog --date=unix refs/remotes/*` since the last read position (per repository, shared by
  all runs in it) whose message is `update by push`.
- **Attribution.** A push whose time falls inside exactly one live run's window in that repository
  goes to that run; if several runs were live, it goes to each as `candidate` (as for worktrees);
  a hook or tool event with a matching `git push` command in that window upgrades it to the run
  that issued it.
- **Rewritten history.** If `old` is not an ancestor of `new` (`git merge-base --is-ancestor`),
  the push is `rewritten: true`, the old sha is pinned as `refs/seyal/runs/<id>/pushed-over/<n>`
  so the replaced commits stay viewable, and the run gets an attention item.
- **What the reflog cannot show**: pushes to a URL instead of a named remote, remotes without a
  fetch refspec, repositories with `core.logAllRefUpdates=false`, and changes made through a
  hosting service's API. These can only be reported from explicit structured hook or ACP event
  fields; command text and remote URLs are not parsed or retained.
- Explicit structured hook or ACP push claims are retained as `push_reported` with bounded remote,
  branch, old and new names, and are labelled reported. They do not pin refs. Missing or ambiguous
  claims are omitted; command text and remote URLs are never parsed or stored.
- Never: install git hooks, change `core.hooksPath`, set git config, or contact a remote.

## Retention and cleanup
Settings: `runs.enabled` (true), `runs.retain_days` (30), `runs.max_runs` (1000),
`runs.max_bytes` (256 MiB), `runs.auto_prune` (true), `runs.snapshot_on_end` (true),
`runs.prompt_text` (`summary` | `none` | `full`), `runs.scan_interval_ms` (30000), `runs.max_repos` (16).
- Auto prune (idle, at most hourly): ended, unpinned runs over the limits, oldest first; removes the
  record directory and `refs/seyal/runs/<id>/*` only.
- `run.cleanup {dry_run: true}` → plan with digest: prunable runs; orphan `refs/seyal/runs/*`;
  worktrees whose runs all ended and that `worktree.remove` would allow (clean, merged) →
  `removable`; dirty/unmerged → `kept: reason`; not created by Seyal → `foreign` (only with
  per-item `include`). `run.cleanup {digest, include?}` applies exactly that plan (approve scope).
- Never deletes branches. Never touches a worktree with a live run.

## Restore after restart (AGT-076)
After a cold restart (or a machine reboot) the layout is restored (existing) and each run that was
live is offered for resume on the startup card (`core.restore_card`, on by default) and resumes only
through an explicit `resume.run` (nothing resumes on its own). Once accepted, a `pty`
run reopens in its restored pane with the profile's `resume` argv and its provider session id
(STATE-005/008 rules: only restored panes, caller-visible argv, origin recorded); an `acp` run uses
`session/resume`. The resumed process is a new run linked by `resumed_from`, so the history stays
one chain; open tasks of the old run continue on the new one or end `orphaned` when resume is
declined. Nothing is reported as continuous without evidence.

## Storage
`$STATE/runs/index.json` (id, kind, root, started, ended, bytes, pinned) and
`$STATE/runs/<id>/{run.json, timeline.jsonl}`; dirs 0700, files 0600, atomic writes, redaction at
the writer, corrupt files quarantined, never fatal. Service restart: live runs whose process is
gone end with `service_stop`.

## Audit export (AGT-071)
`run.export {root|run, format: json|markdown, include: [timeline, changes, diffs?, approvals]}` →
a file in the state dir (or returned bounded): run tree, profile versions, drivers, prompts and
replies per the text policies, tool calls, every approval with decider, tasks and results with
sources, worktrees and link kinds, commits and pinned refs, retention status. Redacted; diffs only
on request and bounded. Same data the UI shows; nothing extra is collected for export.

## Actions (registry; CLI, MCP, Term derive)
`run.list {root?, kind?, live?, repo?, since?}`, `run.get`, `run.now`, `run.tree {root}` (runs +
subagents + tasks), `run.timeline {run, after_seq?, kinds?}` (paged), `run.inbox`, `run.changes`,
`run.diff`, `run.diagnostics` (ACP stderr ring, rejected reports), `run.export`, `run.pin`,
`run.cleanup`, `run.resume` (ACP session resume), `run.takeover` (agent-acp.md).
Events: `run.started`, `run.updated`, `run.ended`, `run.worktree`, `run.stall`. Scope: read for
views, approve for cleanup. Pane tokens read their own subtree only.

## Limits (state in UI and docs)
Shared worktrees cannot attribute files to one writer (AGT-031); the same holds for a repository
several runs touch at once and for pushes inside overlapping windows (shown as `candidate`). Subagents inside one process
share its cwd; per-subagent files only when hooks report `file_edit` with a subagent id, labelled
`reported`. Process cwd is not available on every platform.

## Tests
Hermetic temp repo: run with leased worktree → files/commits/pinned refs survive worktree removal;
a stand-in agent that creates its own worktree → `candidate`, then `reported` with a hook payload;
two live runs in one repo → candidate on both;
a stand-in that cds into a second temp repo and commits there → `repo_seen{how: process|tool}`,
per-repo pinned refs, `run.diff {repo}`; `git -C` in a reported command links the repo; a push to
a local bare remote → `pushed{how: reflog}`; a forced push → `rewritten`, old sha pinned and
viewable after the branch moves; a URL push → only `reported`; no git config or hook files change; retention prunes oldest unpinned and their refs;
cleanup plan digest mismatch refused; dirty and foreign worktrees kept; restart ends dead runs.
Reducer: property tests that any interleaving of sources yields the precedence result; stale
source_seq rejected; a report with another run's `SEYAL_RUN` refused. Monitoring: stall raised and
cleared; inbox lists ACP and screen blocks; `run.updated` coalesced. Export: JSON matches a schema,
Markdown golden file, redaction applied, nothing outside the stored events appears.

## Ownership and replay clarification
ADR-0007/0008 govern: stable run identity is distinct from provider session ID, connection and turn epoch; native subagent rows belong to the owning harness and are not independent Core processes. Record child session ancestry and current capability/event source, never infer grants from identity. Live conversation chunks are bounded and sanitized, persisted only according to existing prompt/reply policy; archived partial content visibly truncated. Deduplicate replayed history and never re-execute effects; fork ancestry must not count copied usage twice. Report unavailable cost/usage as unknown, never zero. Native provider fork and fresh selected-context handoff are distinct; neither inherits credentials or approval grants.
