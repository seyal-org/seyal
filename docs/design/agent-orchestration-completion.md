# Local agent orchestration and task-aware execution — completion plan

**Current status:** O0–O6 implementation merged in #741. This document retains the earlier audit, acceptance planning and qualification evidence. Read it alongside accepted [ADR-0007](../adr/0007-agent-runs-and-orchestration.md) and [ADR-0005](../adr/0005-agents-crate.md). Remaining limits, including live Bob Shell and full scale qualification, remain open as recorded below.

The initial audit examined source, issues and pull requests on main `0ee69b1bb305293f75dce13a44de63e9feb864f9` (2026-12-26). The [implementation evidence](#candidate-evidence-2026-12-28) below covers subsequent development builds. Release acceptance remains separate. Requirement owners: #89 (integrated local journey), #388 (P0 lifecycle contract), #134 (scale/liveness), #467 (objective context), existing AGT requirements below. ADR-0005 (amended), ADR-0007 and ADR-0008 govern domain ownership and authority; [agent architecture](agent-architecture.md) supplies the approved reducer and recorder build order; [agent orchestration](agent-orchestration.md) supplies the action contract. This plan integrates those documents instead of restarting their design. For a quick implementation handoff see [section 10 — dependency diagram and PR contracts](#10-implementation-handoff--small-pr-contracts); the [architecture diagrams](#architecture-diagrams--audited-packaging-and-intended-runtime-boundaries) distinguish the present Cargo graph, logical runtime boundary and delegation sequence.

## 1. Product outcome and non-goals

A person opens any qualified coding agent, assigns an objective and authorizes bounded delegation. That agent (or the person or another authorized client) can discover capabilities, request independent workers in existing or new terminals/worktrees, send work, wait without blocking unrelated clients, see evidence and questions, follow up, and synthesize the result. Multiple unrelated objectives remain distinguishable even when identical agent executables, paths or tab titles appear. No coordinator is required; ordinary shell, SSH, Kubernetes and existing agent CLI usage remain unchanged. The human can inspect and take over real PTYs.

Seyal is the execution and coordination substrate, not a coding harness, IDE, model router, model provider, or autonomous planner. No separate task scheduler, second store of work, mandatory chat interface, remote/mobile client, cloud provisioning, provider account switching, or new crate for this slice. Do not make release signing or notarization a dependency of coding-agent behavior; release acceptance and Foundation remain tracked separately in #2/#3 and their existing gates are not waived. #89 explicitly requires Foundation acceptance before implementation expansion. Resolve relevant gates/owners first; an owner reprioritization is required if that dependency order is to change. Design review, fixture preparation, and reproducing existing defects can proceed without claiming gate closure.

## 2. Audit: what to finish, not rebuild

State labels: **implemented** = source present, not qualified; **partial** = source exists but required behavior/evidence is missing; **designed** = not implemented in this snapshot. PRs #526 and #602 were integration-branch merges, not evidence by themselves of main qualification; subsequent integrations (#612, #606) and current source establish the relevant paths. #615 is merged recorder/replay and fault-proof work with synthetic fixtures, not a delivered unified reducer. #677 is merged agent-row presentation, not objective ownership. #672 is open at audit time and overlaps orchestration correctness; inspect its actual diff and integrated head before coding a fix. Keep existing symptom tracking #374/#671, not duplicate tickets.

| Area | Audit of main | Required closure / owner |
|---|---|---|
| Profile registry, CLI/MCP discovery and launch | Implemented profiles, curated actions and guide; versioned live identity, capability and startup qualification incomplete | #388, #88, #287, #92; reproduce #374/#671 |
| Delegate, handover, task, await, cancel, dependencies, wake | Implemented paths in `agents/task.rs`, `handover.rs`, `orch.rs`, `task_watch.rs`; aliases/semantics still differ; PTY only | #273–#276, #283, #288, #89 |
| Turn authority | Submission generation, scoped reports and readiness logic exist; one authoritative reducer and real recorder replay are not yet established | #388, #286, #134; #615 build order |
| Durable ownership | `agents/task_store.rs` persists task snapshots to `runs/tasks.jsonl`; cold restore marks unfinished work orphaned. Stable run record, reliable durable admission, complete correlation and recovery remain partial | #268, #273, #286; #147/#301 for restore |
| Evidence and result | Task watcher can collect labelled hook/transcript/screen inference; explicit result path and verification exist, but settlement and exact content-bound verification require qualification | #275, #289, #270 |
| Permission and budget controls | Core approval gate, per-root limits and scoped decisions present; source/turn binding, every input route, pane-vs-root limits, cancellation and unknown effects require tests | #282, #283, #27, #91 |
| Task context | Agent row now carries task-like display/title and location; no proof that this is a stable user-assigned objective shared by independent tabs, panes and jobs | #467, #561, #277, #281 |
| Run timeline and Git evidence | Design exists; worktree provenance/checkpoints and review actions present. Persistent run identity, accurate association and full pinned history still open | #268–#272, #269, #285, #290–#292 |
| ACP | ADR accepted; `agent.task` rejects explicit ACP in main, auto reports PTY fallback. No qualified ACP driver today | #278, #279, #280, #90, #91 |
| Workflow/team packs | Teamwork owns task/delegation/mail; Review owns work records; existing plugin and automation packs separate. Generic data-plugin packaging and Team Packs are proposed | #164, #170, #635, [agent teams](agent-teams.md) |

The design notes differ in age and granularity. In particular the older architecture note describes recovery receipts in work.json, whereas main has separate Teamwork task persistence and Review work records. Use existing owners, not a third record system. Do not silently change legacy API or historical release statements; reconcile them as slices ship. The earlier proposed safety and privacy behaviors remain requirements to verify, not claims of implementation.

## 3. Identity and lifecycle: one execution fact, several meanings

Retain the owned domains and registry (ADR-0002). A human-assigned objective is **context**, not necessarily a scheduling task. A Review work item owns acceptance/business outcome; a Teamwork task owns one delegated assignment and its result. Link them optionally, rather than mirroring their lifecycle. An objective can attach to a plain shell, human-launched agent, managed task, or multiple resources. Do not turn every pane/tab into a task record. Manual context remains authoritative; ordinary commands, process names, directory changes or terminal titles cannot invent a new objective.

| Identity | Meaning / invariant |
|---|---|
| Objective/context | User-provided name/brief, optional existing work/task reference; stable when panes move or titles change |
| Run | One agent occupancy with Core-owned stable identity, parent/root, driver, provider reference (not authority); pane/session and process incarnation are links, not the run ID |
| Turn | A single prompt admission and correlated lifecycle; source sequence and generation protect against old reports |
| Task | Single assignment to a run, exact turn on delivery; a follow-up is another task linked by existing thread/task parent, not replay |
| Attempt | Use existing task ID + run/session + submission generation for the single-shot contract. Only add a distinct attempt ID if an explicit same-task retry/relaunch is later justified. Never recycle identity or silently retry. |
| Resource links | Session, pane, job, worktree, repo and evidence refs carry provenance and authority; observed/candidate is not exclusive ownership |

Three state axes must be visible and separately queryable from one authoritative domain projection exposed through Core:

- **Delivery**: queued, waiting for readiness/person, delivered, refused/undelivered, uncertain. Receipt of prompt bytes does not prove provider accepted the task.
- **Execution/turn**: ready, running, approval/input blocked, background wait, settling, settled, failed/interrupted, unknown. Parent waits do not become idle when workers are active; a native subagent is a parent-owned report, not another independent managed writer.
- **Task/evidence**: pending, result reported/inferred, result unavailable, failed/deadline/cancel requested or confirmed/stopped unknown, orphaned, verified or unverified. Preserve compatibility fields and existing status names; add precise dimensions rather than breaking callers. A settled turn or reported result is not acceptance, and a green check on a different revision is not verification. Review owners decide work completion.

A root turn settles only on its own qualified evidence, not a child's stop, elapsed time, quiet screen, or a received result alone. Correlate process/session, source sequence, run/turn and task. Follow the accepted rules in agent-architecture.md: retain early result until settlement; a continuation before settling withdraws provisional end; after final settlement record a new continuation and notify once rather than rewriting accepted history. If the integration cannot prove a turn, return explicit uncertainty. No repeated polling loop in the agent prompt: bounded await or metadata-only wake; notification receipt is not proof of human attention. No model calls by Seyal for state inference.

## 4. Minimum reliable orchestration path

Use existing `agent.start`, `agent.task`, `agent.await`, `agent.task_cancel`, `agent.result`, scope gates and action projections. Make handover/delegate compatibility paths share semantics where applicable, without removing legacy verbs. The existing `agent.guide` and curated CLI/MCP descriptions should teach ordinary coding first, provider-native subagents for appropriate same-harness subtasks, and managed tasks only for separately scoped work, independent review, another provider, separate working copy or an explicitly requested worker. No mandatory lead algorithm or automatic model selection. Discover capabilities before launch; precise unavailable reasons. Auto-driver selection is only before effects; no fallback following uncertain delivery.

`agent.guide {workers:true}` provides an owner or eligible live lead a bounded, data-only view of enabled kinds, launch availability and declared PTY/ACP support. Configured, installed, negotiated and qualified remain separate states; discovery does not run an adapter, spend approval or create a request. The default guide and `agent.presets` keep their existing owner authorization.

### Admission and workspaces

1. Resolve caller, selected provider/profile/version and permitted target, worktree and explicit requested base before any effect. Show proposed worker, directory/base and requested write scope when an additional user decision is required. Use existing worktree/consent actions, no new worktree engine.
2. Reserve bounded root depth, workers, parallel turns and writer slots atomically, including queued work. Read-only is an intent, not a filesystem sandbox. Unlabelled tasks count as writers; preserve the approved writer choice in agent-architecture.md (lead counts, first writing child may share with warning, second requires explicit choice). Independent writers should be offered separate worktrees; reviews may use shared state when permitted or an exact reachable commit/snapshot. Never forward credentials or widen roots.
3. Persist bounded, redacted intent/identity under existing Teamwork ownership before effects for any operation advertised as durable/retry-safe. If persistence unavailable, report it explicitly; block operations that require durable guarantees rather than claiming them. Preserve user privacy: metadata-only history by default; optional bounded redacted request retention under explicit setting, no copied full provider transcript or automatic remote resources. Existing reply-retention compatibility and migration require owner decision; make privacy deletion and retention cover actual store. Never replay an intent with possibly performed effects.
4. Launch only after admission; place in requested tab/pane/worktree, no focus stealing. New agent readiness requires positive qualified evidence. Preserve human drafts; startup trust/auth questions are not working. If launch partially succeeded return an identifiable effect/receipt so the operator can reconcile, not a second automatic agent.
5. Send once into the intended run/session/turn using current guarded delivery. Unknown delivery remains unknown; no automatic resend. Queue withdrawals do not send. A caller may explicitly launch a new attempt with a fresh task identity after reconciliation.

### Completion, safety and evidence

- Agent replies may report findings but cannot grant permissions or prove the verification check. Mark source, bound and redact results. ACP structured reply when qualified; explicit result, correlated hook, qualified transcript selector, screen inference in accepted precedence. Missing/ambiguous replies result in an explicit unavailable/uncertain outcome; no fabricated success.
- Use approved `after` and context results for dependency order: ordinary ungated predecessor completion is distinct from acceptance. A gated successor must have current evidence for the exact task attempt/input/target, otherwise remain blocked. No change to ordinary legacy semantics without decision; no implicit authorization from a predecessor's result.
- Verification uses an existing Review evidence/checkpoint mechanism or equivalently content-bound immutable tree identity; HEAD plus working-tree status labels are not sufficient. Include relevant tracked/untracked contents and scope, bind checks to exact task/candidate, and report invalidation on mutation, missing identity or inconclusive verification. For a strong pass run checks in the validated immutable candidate or establish exclusive/fenced read scope and detect mutation; before/after equality alone cannot prove absence of intermediate edits. Declare unsupported scope (for example dirty submodule internals or ignored/build inputs) and avoid claiming verification of unexamined material. Report command, bounded result, exact scope and check outcome; tests that were skipped, cancelled or uncertain must never be presented as passed. Verification runs only with a valid grant, at approved target. Failed verification returns to the lead/human for explicit follow-up, not automatic retry.
- Central Core request/approval remains authoritative; scoped agents can cancel owned work only by a qualified cancellation/refusal method; unrecognized dialogs need a person. Never equate arbitrary key injection, process-id reuse, elapsed time or non-working state with confirmed cancellation. Cancellation children-first; distinguish request, confirmed stop and uncertain stop; don't release an uncertain writer's slot as safe for another writer. Grants expire/revoke, including queued work. A detected block never authorizes automatic input.
- Use existing per-root limits and deadlock refusal, ensure every entry point and alias counts reservations; permit explicit deadline, retain approved notice-first policy rather than silently inventing a new default. Wait timeout is not work cancellation. Disabling a pack or loss of authorization reconciles effects and does not fabricate success.
- Live service handoff: transfer only when authorized and all critical state can be transferred/owned, otherwise refuse safely or give the human explicit known loss/unknown outcomes. Only one runtime may send; preserve credentials, target identity, guarded paste, pending request, writer slots and queued intent until ownership transfers. A failed swap leaves old authority intact. Cold restart restores metadata as history and unresolved tasks as orphaned/uncertain; provider resume only by explicit action, qualified capability and reconciliation. A window close is not a daemon restart.
- Worktree cleanup remains separate, previewed, protected against live/dirty/unmerged/foreign work; never auto-delete branches when closing an agent. Record evidence before permitted cleanup; report provenance, ambiguity and stale revisions.

## 5. Task awareness — fastest useful surface

Do not design a new dashboard or replace navigation. Keep existing approved native UI (workspace/tab/pane, agent rows, Activity, Changes, Jump, hover details). The smallest customer-visible increment is manual or explicit assigned objective plus stable context link. Person pins/edits/replaces/clears explicit context; manual text overrides inherited display; moved pane retains context; diagnostic restore note is not a user objective. Title-only default, bounded retained original text only on opt-in; cold restore marks manual context historical unless the same authorized run survives. Managed descendants and jobs inherit linkage only via Core-known parent/launch or explicit association; unknown external relationships are labelled, never guessed. Preserve independent agent runs, manually launched normal shells and multiple worktrees in one tab.

Use #467 as owner, #561 for agent/worktree Changes selection and #277/#281 for run/attention projection. Reuse current row layout and typed action path; stable source/scope in labels and accessible descriptions. A selection cannot show another worktree's stale diff; async response must correlate the selected identity and revision; show explicit unknown/ambiguous context. Task descriptions/results are sensitive and retention follows settings. Existing Jump/search must enforce target scope including result counts and snippets; no leaks through exports/shared templates/remote projections. Clear/delete and retention affect stored context. No automatic model summaries. Do not assume a tab has one directory or objective if it contains heterogeneous panes.

Prospective acceptance: five independent objectives with same executable name, multiple worktrees, one lead with two managed children, background job, manual shell, one pending question and one unknown. Switch tabs/workspaces/panes via keyboard and pointer; focus and Changes follow explicit selection without stealing focus, and objective/attention remain readable in narrow, light/dark, 1x/2x views. Preserve #89's lead-first responsive arrangement: lead stays readable, workers tile or overflow without stealing focus, completed/hidden workers remain inspectable, cleanup is explicit. Test stale async diff, closed/replaced run, renamed/moved pane, restore notes, hidden sidebar, accessible labels and bounded refresh. No native screenshots were available during this documentation audit; implementation requires matched native captures and performance gate per UI design skill, no material visual departure without owner approval.

## 6. Ordered work packages and exit criteria

This is a dependency-driven completion queue under existing issues, not new issue IDs, dates, milestone assignments or a substitute for #3. Implement thin vertical slices, with one owner per shared path; check issue prerequisites and open PRs at pickup. No concurrent rewrites of the same reducer/task store. Parallelize only recorder evidence, task-context UX contract/fixtures, and independent tests or reviews while the authority path is owned. The full original issues remain open until their actual acceptance is met. The finite #388 gate excludes full #286 event-store/run expansion, ACP, new features and benchmark expansion: reuse its existing conformance and live evidence gates, not the later O4 expanded validation. O3 preparation only until required owner handoff.

| Work package | Existing owners / constraints | Exit evidence |
|---|---|---|
| O0: exact-head intake and reproduce | #388, #134, #89, #374/#671, #88; inspect #615, #672, all relevant merged/active PRs | Matrix of implemented / partial / qualified at candidate; real recorder capture where accounts available; synthetic fixtures labelled; reproduce known faults or mark unable; no gate silently waived |
| O1: finite PTY prerequisite + existing live evidence | #388, #134, #88/#89, #27/#91; use #286 only for the minimum current lifecycle contract, not the persistent run platform; agent-architecture build order 1–4 | Stable correlated start/end, no stale/cross-run/replaced provider settlement; readiness fail closed; guarded input, approval, drafts and cancel; nonblocking awaits; matched recorder replay; old state path removed only after parity/failure tests. Reuse existing authenticated lead/two-worker journey with different lead when available (Bob Shell lead/worker or explicit blocker), selected finding handover, human draft/approval, independent cancellation, same-connection quick calls, window reopen and attention. Submit exact-head evidence and obtain required owner Foundation handoff before expansion. |
| O2: reliable PTY task path | #273–276, #283, #287–289, #268 (minimum linked record), #270/#147; depends on O1 and existing Foundation acceptance | Task admission/correlation, result and verify, bounded durable history and honest restart/handoff, worker isolation, exact evidence, one shared typed authority; old aliases compatible; no replays or double outcomes |
| O3: objective + operator experience | #467, #561, #277/#281, #271; context contract can be prepared in parallel; integrate O1/O2 projection | Five independent tasks/works, child/job/source links, attention and correct Changes, normal shell unaffected, no inference or dashboard. CLI/MCP/UI share projection; native evidence |
| O4: local live qualification | #89/#134/#88/#91, existing gate rules | One lead + two workers, independent worktree write + review, follow-up, observed result, verified outcome, explicit blocked/cancel/recovery cases. Reuse existing approved agent-architecture repeat journey and #89 evidence; ten repetitions are the design's qualification target, not a new Foundation gate. Record exact versions and failures. Full existing #134/#418 scale gate separately, no claim beyond measured capacity |
| O5: structured local execution | #278/#279/#280/#90/#91, #286; ADR-0008 pinned contract | ACP driver on same run/turn/task path, version/capability negotiation, bounded I/O, requests, cancellation and unsupported methods; authenticated provider matrix; qualified takeover only when one writer assured |
| O6: richer run management | #268–272, #277/#281/#285, #290–292 | Complete persistent run projection, timeline, pinned git baselines and evidence after removal, privacy/retention, qualified multi-repo attribution and export. Extend review to line-anchored feedback within existing #317/#319 review owners only after scope review; use revision and target evidence |

**First usable checkpoint:** O0–O4 must prove the local visible PTY journey within supported scopes. This is a narrower checkpoint, not complete #273/#275 or full #89/#134 acceptance where those require further scope or scale. Do not block useful local work on remote clients, an editor, workflows, or a full ACP conversation UI. **Complete local orchestration** requires O5/O6 and all applicable AGT/parent acceptance, including real Bob/other provider qualification if supported/claimed. Unavailable provider/account means blocked/unqualified, not passed. If evidence cannot support an advertised capability, limit the claim, not the test.

### Candidate evidence, 2026-12-28

These results describe local development builds. Each row names the revision where a journey ran. The recording guide contains the [provider evidence](agent-recording.md#scoped-mixed-provider-pty-delegation-on-2026-12-28). The [scale report](../performance.md#status-of-134-and-388) covers deterministic stand-ins separately.

| Package | Implemented behavior and evidence |
|---|---|
| O0 | Reconciled the merged plan, issue criteria, overlap with #672 and the existing tests. The initial 16-binary sweep and `make check` passed at `e0b7ebba`. One shell and two opt-in cases were unavailable. |
| O1 | At `dfd9a3b9`, 226 focused checks passed with four opt-in skips. Six live handoff checks covered continuity, bracketed paste, busy refusal and rollback. The recorder verified two-turn PTY and hook intake for two profiles. The qualified reply path binds submission, run, session and turn. |
| O2 | At `146a4c15`, each live lead submitted and awaited two tasks, then selected a worker result for a follow-up on the same run. At `e4893fea`, the ACP task check exercised duplicate admission, dependencies, immutable verification, isolated edits and cancellation. Core-only and default pack contracts passed at `390177f2`. |
| O3 | At `f6fd7b78`, an offscreen Metal fixture switched between five independent tasks in tabs and splits. Each edit stayed in its own worktree. Changes followed the selected worker and Jump returned to the pane with the matching objective. At `cb8f4dee`, a 40-pane Metal scene included 39 agents, two children, one shell and a background job. The pending approval opened the exact worker pane. |
| O4 | At `146a4c15`, both leads discovered eligible worker profiles through a real scoped MCP connection. A separate Claude-led trial read back the changed file and a fresh marker. A read-only Codex lead declined the write journey. At `cb8f4dee`, nine of ten alternating lead trials passed on the first attempt. The tenth passed on a fresh attempt. All five stand-in sizes passed through 240 workers. |
| O5 | The Codex adapter passed task execution, rejection and restart at `e4893fea`. At `f6ba39d5` the previous writer stopped before a visible PTY took over the same run. At `8865bbb7` OpenCode passed task, rejection and restart checks, including delegation from a terminal lead. PTY takeover remains qualified only for the tested continuation command. |
| O6 | The run registry retains bounded, source-labelled events. Owner actions expose list, detail, timeline, export, pin and cleanup. Git evidence is opt-in. The 16 run tests passed at `8f14cf60` with snapshot-bound export paging and run-linked checkpoint and ship support. |

At `b725e342`, ordinary tab and pane selection visited all five task checkouts and an unrelated shell. Changes cleared for the shell, input stayed in it and returning to the first pane restored its task. At `a3a97462`, the selected worker’s run panel identified its driver, timeline, receipts and checkout. At `a8df76b8`, four workers handled 112 distinct tasks. The parent retained IDs 49–112 across a restart, signalled truncation and returned the original task IDs on retry without new deliveries.

For #730, the synthetic permission card at `3c2a5025` showed escaped separators ahead of the command. At `2d21be40`, the same Metal fixture kept the command readable. Dark, light, 2× and 14-row cases passed. Opening the pane left the request pending and sent no terminal input. Y and N had no effect. Choosing **Don't allow** sent one denial. At `f527e9e5`, 128 concurrent list and focus calls across two Teamwork settings produced no jump to a replacement agent.

At `8696f50c`, the local Git probe created two independent worker checkouts. Checkpoint and ship preview rejected the sibling’s run ID and the wrong checkout. A checkpoint, commit and push to a private disposable bare repository appeared on the right run and survived restart. Both actions rejected the closed run. JSON and Markdown exports each traversed eight pages and rejected a changed format, tree selection or out-of-range cursor. A subsequent probe found that a non-string ship preview run ID and a conflicting checkpoint agent could still be accepted.

At `03a572e5`, malformed run IDs and a different agent’s identity were refused before a checkpoint, even with `force`. A second probe linked a descendant’s authorized checkout, excluded an unauthorized third repository and preserved the separate diffs across restart. Pinning invalidated the prior cleanup plan. Fresh cleanup removed private refs in both repositories and preserved the branches and dirty files.

At `cc685a6f`, a local owner assigned two structured tasks for a PTY lead. Both children retained the lead’s root and parent IDs. The lead retrieved a 64 KiB escaped reply through CLI and MCP, a repeated admission sent no duplicate prompt, and a sibling could neither await nor read it. A separate socket trial validated 38 synthetic messages in both directions against ACP schema 1.39.1 and rejected three malformed controls. At `930ad487` with Teamwork off, the full two-minute start queue wrote once to the worker that became ready and left four other panes untouched. At `f3314cbf` the native task form showed the waiting notice.

At `b1a89ea8`, switching off Teamwork refused eight coordination actions. A shell and an individual agent still received separate input. A manual pane objective stayed out of broad exports and the saved task returned on reenable. A disposable local Git remote also showed one rewrite event after two scans. The run’s private ref retained the previous commit across restart.

At `1175295d`, all 65 Linux task checks passed. The child-close and immediate erase case passed 20 consecutive restarts after failing 10 of 10 on the earlier build. The saved receipt kept the original task ID and prevented replay.

At `9bca919d`, the local ACP fixture moved one owner-managed run to a PTY. A live run owned by a pane grant refused takeover before any close or new process. Cold owner recovery passed after explicit worker closure and separately after the granting pane closed. Each case preserved the run ID and recorded the stopped writer before claiming takeover. One prompt reached the adapter and a second takeover was refused.

At `fe25f023`, ten batches of 16 rapid PTY handovers settled with every claim attached to the original turn. At `00f51578`, 16 structured replies with quotes and multibyte text fit in a single `agent.await` response as ordered previews. The owner could still read each full reply. At `ad866847`, all 256 handovers appeared in a 41,365-byte list and each retained claim could be retrieved by ID.

At `5178d116`, the 257th handover evicted an unrelated record while a local owner waited for the oldest and newest selected IDs. An orphaned worker ended the wait early in either task order. Its running sibling remained pending. A separate 125-turn ACP fixture checked the order of every retained completion, the 256-event limit and opt-in text retention before and after restart.

At `26846c43`, 160 local ACP adapters each accepted one prompt and closed their input. The next prompt was refused on every run. Each run had one stop receipt after explicit close. At `06e5adfb`, the handover CLI sent a boolean recap, a quoted boolean was refused and both empty and whitespace-only delegation prompts started a worker without typing into it.

At `eaf00ea3`, six local ACP checks covered clean and dirty checkouts, replacement before and during Git reads, a replaced subdirectory and a replaced parent. The four replacement cases kept the worker and returned no change count. Four PTY checks covered an actual directory change with missing, accurate and misleading terminal reports. The service used the operating system’s directory. Sixteen verified tasks sharing a checkout used one status call in each batch. Delayed reads returned the full set of counts in 0.52 seconds or less.

At `3334f3c0`, the native Activity panel kept the fifth receipt selected when the sixth arrived while another pane had focus. After 100 local ACP turns, 85 retained turn records spanned four pages. With text retention off, Left showed turn 99 as unavailable and Right returned to the live reply for turn 100. At `d5bda594`, the selection stayed on turn 1 while eight new replies arrived. Two presses of Right reached turn 3. Reopening the latest view followed new replies to turn 12.

Two separate 256-handover trials at `43991934` exercised capacity. The first retained every receipt after 22 refused calls. The next accepted handover received `t257`. The second continued `t1`, depended on `t2` and passed the result from `t3`. All three survived cleanup and repeating the request produced one delivery.

At `b81b5cc6`, an authenticated Codex lead delegated to a Codex PTY worker and an OpenCode ACP worker. Both returned the expected markers, the follow-up completed on the original worker run, and the lead synthesized both findings. Separate direct-task probes rejected a self-target, an unknown target and a thread owned by another agent. They retained all 2 and 256 existing receipts respectively. The next accepted handovers received `t3` and `t257`.

At `1835a2ec`, a delayed third ACP turn appeared in Activity while an earlier reply remained selected. If its adapter disconnected, the same navigation reached turn 3 and showed the reply as unavailable, with an Unknown worker state. The 29 panel tests included a stale history response after reopening the same run. Linux passed all 89 task and audit tests at `06a70b05`.

The approved golden scenes remain unchanged. At `e51f3d0c` and `8696f50c`, all 17 native scene images matched the corresponding renders from `572296c9` pixel for pixel. The comparison between `a8df76b8` and `fa2c6f8d` also matched on all 17 scenes. At `4e8d31d1`, all 17 scenes also matched the current main build `e719cf80` pixel for pixel on Metal. Fourteen scenes exceeded the older reference tolerance in each build. The normal suite stops at the first discrepancy in each of three groups.

At `23572517`, OpenCode returned both expected markers through the guarded terminal path. Four more checks distinguished the empty composer from typed and pasted drafts, including copies of its displayed hint.

Bob Shell was unavailable. The [third client](agent-recording.md#opencode-acp-and-mixed-drivers) used an existing OpenAI connection. No account or subscription was provisioned. With an isolated session limit, 300 PTYs passed without tabs. The visible-tab variant reached the separate terminal token limit. Raw session and screenshot evidence stays local.

## 7. Reproducible acceptance matrix

No new test framework. Use repository's recorder/replay, PTY fixtures, exact-head integration suites and engineering gates. Every row records candidate SHA, provider/profile/driver version, setup, expected/observed outcome and pass/fail/skip. Record human approval and test credentials only in isolated authorized state, never in tracked files.

| Journey | Required assertions | Existing suites / commands |
|---|---|---|
| Identity and stale reports | old turn, old session, mixed providers and reused name cannot settle newer task; native child stop doesn't end root | agent_replay, agent_turns, agent_identity, agent_lifecycle |
| Dispatch & input | concurrent independent launches, positive readiness, explicit scope/base, draft preservation, exactly one prompt; queued withdraw, failed start receipt | agent_orchestration, agent_launch, agent_wait, agent_draft, agent_handover_path |
| Attention and cancel | trust/auth, usage cap, approval/input/background, unknown; correct reason; no unauthorized input; request vs confirmed stop; deadlock, budgets, revoked grant | agent_approval, agent_task_budget, agent_faults_live (known faults become regressions), agent_settle |
| Results and verification | result early, correlated end, missing result, untrusted context, content change without status change invalidates prior evidence, timeout and failed check, explicit follow-up; gated successor doesn't run on wrong evidence | agent_orchestration, agent_transcript, agent_orch_findings, existing Review/worktree tests |
| Recovery | interrupted persistence, reload, failed/live handoff, stale result, privacy deletion/retention, no duplicated send or unsafe writer release | agent_replay, agent_faults_live, agent_handover_path, recovery and persistence suites |
| Context and review | five identical agents in separate worktrees, two subagents, background job, plain shell; correct selection, move/rename, stale response, accessibility and no extra render blocking | existing sidebar tests, worktree_flow_tests, native scene/live checks |
| Protocol and scale | independently readable state while await outstanding; slow/disconnected client; bounded resource use, cancellation and churn | agent_scale_smoke, agent_wait; existing perf gate, compare qualified baseline |

Run focused binaries via `scripts/test.sh --release --locked -p seyal-core --test <binary>`, then applicable `make check`, `make test`, `make test-full`, independence and `make docs-check` on candidate. Existing performance scale command and cap in [performance.md](../performance.md#agent-scale-gate-134) govern: measure N=100 and only further supported measured loads; 300 sessions is not currently qualified and expanding caps needs resource evidence. As a proposed focused regression (not a new gate), reuse agent-architecture's 1,000 task-lifetime scenario and bounded retained history, no artificial 257th-task refusal; record CPU, incremental RAM, thread/fd counts, await p95 and unrelated request latency. Follow existing #134/#418 thresholds and scope. Use matched baseline, no claim of GPU or live provider capability from fixture tests. On macOS use appropriate native gate and authenticated runs with permission; adapt user docs under website/ for each released behavior. No user data or real agent transcript copied into git. Independent review of exact candidate and re-test after fixes.

## 8. Extension decisions, not part of the completion queue

**Browser:** [agent browser](agent-browser.md) already selects a Core-owned system Chromium engine; [browser dev mode](browser-dev-mode.md) already specifies element selection, bounded context, person-authored annotations and explicit send. #325/#326 and existing browser owners cover browser tools/pane; verify live/headed capabilities. No new browser engine, unrelated UI or mobile extension. Browser feedback may attach to existing task context via the same permissions and evidence boundary, not block local orchestration.

**Workflows as plugins:** allow optional, declarative Team Pack/workflow definitions as proposed Tier 1 data contributions, after native primitives and #635 packaging/adoption are qualified. Composition may describe roles, input/output contracts, dependencies, limits, and requested approvals/evidence. It invokes existing Teamwork tasks, Review evidence, and Automation schedules via typed actions, with owner-resolved local bindings and scoped explicit adoption. No code at import, no implicit grants, no second scheduler, no hardwired occupation or coordinator. Executable plugins retain existing Tier 2 consent and OS-user limitations; a pack is not a sandbox. See [plugin kinds](plugin-kinds.md) and [agent teams](agent-teams.md). Reject importing a recipe that requests unqualified or unavailable capabilities; show why before launch. Compare single-agent vs meaningful independent review/staged execution on same objective, model and budget before shipping a recipe.

**Autonomous teammate feasibility (later, explicit owner decision):** possible useful solution to recurring engineering investigation, QA and review, but not a new harness or mandatory employee platform. Start with a locally configured, user-triggered read-only investigation team; then an opt-in existing automation schedule and scoped connector/event input only when proven needed. A controlled pilot must demonstrate durable task identity, de-duplicated triggers, bounded frequency/concurrency/cost where reported, isolated credentials and data, time-limited grants, no automatic external write/publish/production change, previewed plans/approval, kill switch, audit, retention and safe recovery. No auto-renewed authority, unattended high-impact effects or claims of real cost when provider usage is absent. Measure actual benefit over a single agent, time, interventions, resource/usage overhead and failures. Treat scheduled/connector integration as a separate subsequent decision; defer marketplace, employee identities/memory service and mobile. Existing Teamwork, Automation and Plugins are candidates, not proof that such a platform exists. Revisit after O0–O6 and roadmap discussion; no new issues in this documentation proposal.

## 9. Proceed / pause

First pick #388 / #134 / #89 evidence; preflight #622 before managed-worker launch and resolve active work before assigning the reducer. Recheck #672 and exact integrated head; source-level audit is not a replacement for actual real-model recordings. Make the next implementation PR cover one failing-to-passing behavior within a named existing requirement, with a visible result for the user. Run O3 context design/fixtures without blocking O1, but integrate the state contract rather than inventing one. Maintain an exact-head evidence table in existing issues and only update product status after verified behavior changes. Review architectural deltas in ADR-0007; no roadmap reorganization or release gate edits in this plan.


## 10. Implementation handoff — small PR contracts

The following is the proposed execution breakdown of O0–O6, not additional requirements or a commitment to change existing milestone dates. Pick up one row at a time; the parent issue remains open until all its acceptance is evidenced. Paths below are existing files/directories on the audited base unless explicitly called proposed. Use `git log`, open PR diffs and the actual integrated candidate to avoid fixing a finding twice. A related PR is not evidence of acceptance.

### Delivery dependency and parallel-work diagram

This is the **integration order**, not a new roadmap, calendar or requirement closure order. Solid arrows indicate minimum integration dependencies. Dashed lines mean preparation can occur without expanding implementation before the gate. O1a–e may be split into more focused existing-issue PRs; this is the safe default merge order, not artificial serialization. Independent installer-only or fixture fixes may run in parallel if exact changed paths and contracts are disjoint; shared reducer, guard and task-store changes must have a single writer. All finite acceptance evidence converges at O1f. O5/O6 full AGT dependencies remain in the existing issues; prerequisite minimum run identity/reducer work belongs in the earlier slices that consume it and full dependency acceptance precedes closing dependent issues.

```mermaid
flowchart TD
    O0["O0 Reconcile exact main, open PRs and failing evidence"]
    A["O1a Safe launch and occupancy"]
    B["O1b One turn reducer and recorder replay"]
    C["O1c Input authority and handoff"]
    D["O1d Fan admission, settlement and history"]
    E["O1e Profile parity and installer safety"]
    F["O1f Finite #388 evidence"]
    G{"Required Foundation owner handoff"}
    P["Context design / fixture preparation only"]
    Q["O2a Scoped task admission, durability and correlation"]
    R["O2b Results, dependencies and verification"]
    S["O3a Manual context independent of Teamwork"]
    T["O3b Task projection, attention and correct Changes"]
    U["O4 Qualified local PTY journey"]
    V["O5a ACP protocol seam"]
    W["O5b Provider qualification and takeover"]
    X["O6 Complete run/evidence acceptance"]
    Z["#86 Physical boundary evaluation — separate, evidence-gated"]
    O0 --> A --> B --> C --> D --> E --> F --> G
    O0 -. "prepare only" .-> P
    G --> Q --> R --> T
    G --> S --> T
    P -. "reuse after handoff" .-> S
    T --> U --> V --> W --> X
    G -. "separate decision, never a prerequisite" .-> Z
```

**Parallelization:** after O0, start isolated fixture/recording work and context UX preparation while one owner handles the shared lifecycle/authority path. An independently owned installer-only O1e repair can run alongside that path if it does not touch shared prompt/profile/reducer behavior. Do not parallelize overlapping edits to agent records/reducer/task driver or stores. After the required owner handoff, O3a (manual layout/context) can work independently of O2a/b if the paths and action contracts do not overlap; integration of O3b waits for both. O5/O6 evidence and schema preparation can proceed only within allowed scope, but no earlier checkpoint requires full ACP/run-archive delivery. Do not create new tickets, milestones or a packaging refactor lane to implement this graph.

### Implementation execution checklist (first and subsequent PRs)

1. **Ready to pick:** choose the earliest incomplete allowed row below, verify exact current main and existing PRs/issue comments, identify one accountable source owner and one independent reviewer, select one failing observable behavior and its negative test. O1a preflights #622 before any automatic worker launch; if an existing PR owns the fix, review/retest instead of duplicating it.
2. **Ready to code in a later authorized session:** state the owned state/effect seam, write the deterministic regression first, preserve public action schema and default behavior; identify any owner decision or prerequisite still blocking that slice. No changes to running user sessions or account state.
3. **Ready for independent review:** targeted tests on the exact candidate, pack-off and normal-path invariants, failure/uncertainty and security checks where affected; record observed evidence, touched website/customer docs when behavior changes, and applicable engineering gates. Fix findings and re-review the final SHA; no inferred PASS.
4. **Ready to integrate:** only maintainer-approved PR after checks; recompute dependencies on latest main before the next row. A merged partial PR is not acceptance of an entire issue. The existing requirement issue remains the source of truth; record exact SHA, evidence and residuals there. No automatic roadmap/release change.
5. **Ready for O4 checkpoint:** demonstrate one human/lead + two independently scoped workers, one failed/blocked/cancelled case and successful evidence-qualified follow-up, with independent unrelated work, manual context, correct Changes and reconnect. Repeat the real local acceptance journey and report user experience and measured resource impact; retain existing scale/provider gate obligations. No unsupported capability claim when an account/hardware is unavailable.

No implementation is authorized by this documentation update. Exact pickup assignments, branch names and estimates should be checked against current source and concurrent activity rather than invented now. The existing rows are the implementation contracts.

**Start-of-session card (O0):** record main SHA, issue IDs and dependency state, active overlapping PRs/owners, reproduction command and observed result; identify the first smallest failing scenario. Attach the evidence to the existing owning issue. Inspect #672 before touching a shared task/verification path; do not cherry-pick or duplicate its work. Re-run previously fixed guards, including closed #470; do not reopen unless regression reproduced. If an owner or prerequisite is missing, report it and select independent fixture/review work instead.

| Slice / merge order | Existing issue ownership | Code seam and smallest change | Failing-to-passing check |
|---|---|---|---|
| O1a — safe launch and occupancy | #622, #471, #388/#417 | `agents/lifecycle.rs`, `agents/launch.rs`, `agents/discover.rs`, `agents/identify.rs`, `pane_spawn.rs`, `runtime/sessions.rs`, `agents_api.rs`: resolve requested cwd/placement before launch, atomically publish one occupancy/identity before reports can attach; preserve explicit argv and ordinary shell | `agent_start_cwd`, `agent_identity`, `agent_launch`, `agent_conformance`: add a real private-socket daemon/CLI or Client regression (the existing in-process cwd test alone misses #622); fresh isolated service in a temp repo, discovery racing start, replaced session, fictional profile end-to-end; refuse unexpected target rather than launch elsewhere |
| O1b — recording and turn reducer | #388/#417/#424, #134, minimum #286; #374/#671 | `agent.rs`, `agents_api/{prompt,state_evidence}.rs`, `agents/{lifecycle,dispatch,task_watch}.rs`, `agents/profiles/`, Term `app/agent_events.rs`: reproduce real recordings, extract one pure turn transition module in the existing agent domain, normalize source identity/sequence, migrate projection readers in narrow steps; retain compatibility while migrating, remove competing decision path only after parity | `agent_replay`, `agent_turns`, `agent_lifecycle`, `agent_screens`, `agent_settle`: no stale end, startup trust/rate limit with/without hooks, native child vs root, unmatched evidence, provisional end + continuation, early result; real hooks must be qualified separately |
| O1c — input authority and handoff | #388/#424, #27/#91, #147/#301 | `agents_api/blocked_input.rs`, `agents/approval/`, `pane_env.rs`, `persistence/live.rs`, `runtime/mod.rs`: cover every injection path, keep unresolved approval protected without relying on expiry, preserve scoped credentials/agent identity/paste and one live authority across service update; if transfer cannot be safe, refuse | `agent_faults_live` (F-A/F-B), library `blocked_input_faults_tests` (F-D3b and existing guards; remove known-fault wrapper only when fixed), `agent_draft`, `agent_approval`; failed handoff leaves old authority, no input reaches pending approval, no duplicate delivery |
| O1d — completion, fan admission and history | #469/#472/#475, #388/#134; #470 regression | `agents/{workflow,team,orch,handover,task_watch,task_budget,task_limits,task_table,integ,mod}.rs`, `agents_api/prompt.rs`: settle persistent worker turn independent of process exit, reserve before launch, record prompt before reply, preserve ordering and unrelated reads/cancel while waiting | `agent_orchestration`, `agent_turns`, `agent_orch_findings`, `teamwork_findings`, `agent_task_budget`, `agent_wait`: concurrent fan consumes exactly one slot, next worker advances, prompt precedes result, same-connection short request completes and cancel works during wait |
| O1e — profile parity and installer safety | #417/#474/#473/#416, #388/#88/#287; #424 carryover | `agents/{manifest,profile_store,mcp_registration,integ,ops}.rs`, `integrations.rs`, `agents/profiles/`: desktop and CLI active manifest parity, repair interrupted owner record and preserve user bytes; use existing installer ownership, no new vendor-specific orchestration | `agent_profiles`, `agent_hooks_profile`, `agent_conformance`, `agents_ext`, `mcp_registration`: custom name/override without Rust change, install/uninstall/retry fault, preserve unrelated settings; inspect actual desktop registration entry point |
| O1f — evidence gate | #388/#89/#134/#88; #418 full scale separately | No new platform feature; integrate O1a–e guards and record what remains; compare #424 findings against actual candidate rather than trusting old branch review | Existing finite #388 conformance and authenticated lead/worker acceptance, same-connection reads, native PTY, window reopen, exact-head independent review. Foundation owner handoff required before expansion. |
| O2a — admission, persistence and correlation | #273/#283/#268 minimum identity, #288, #286 minimum projection | `agents/{task,task_ready,task_shape,task_budget,task_limits,task_table,task_store}.rs`: validate/debit before effect, save intent where durable advertised, correlate task-to-run/turn, single outstanding delivery, reconcile partial effects, compatible aliases and explicit cancellation disposition | `agent_task_budget`, `agent_orchestration`, `agent_handover_path`, `agent_faults_live`: simultaneous requests, queue withdrawal, disk failure before/after send, crash/restart, stale report, unknown writer occupied, no blind retry |
| O2b — result, dependency and verification | #275/#276/#288/#289/#282, #270 and Review owners | `agents/{task,task_watch,transcript,handover}.rs`, `agents/approval/`, existing Review checkpoint/command gate; preserve source labels, enforce settlement and evidence-bound gating; reject stale candidate, wake once with metadata | `agent_orch_findings`, `agent_transcript`, `agent_orchestration`, Review/worktree regressions: early/missing reply, failed/void check, dirty-content mutation, stale verification, dependency refusal, explicit follow-up |
| O3a — manual task context | #467, #413/#144/#85/#141/#129 (reuse) | `layout/mod.rs`, `layout_api.rs`, `runtime/specs/layout.rs`, `workspace/mux.rs`, persistence; optional bounded manual context on stable pane, explicitly authorized read/edit/clear and Jump. Do not change title/restore note semantics or bookmark engine | Existing title, persistence, search/authorization tests; multiple identical agents and plain shells, eviction, clear/delete, move, restart historical, unauthorized snippets/counts; preserve shortcuts and no permanent UI |
| O3b — task-backed context and attention | #467/#561/#277/#281/#143 | `runtime/specs/agents.rs`, `agents/task_table.rs`, `layout_api.rs` and versioned client; Term `panels/{activity,agent_changes,sidebar_layout}.rs`, `panel_ctl/agent_changes.rs`, existing hover/Jump: project eligible task/context; correlate selected worktree/revision with async response; distinguish background wait, blocked, unknown; no model inference | `sidebar_agent_tests`, `sidebar_tests`, `worktree_flow_tests`, native capture/interaction plan below; no stale diff even if worktree paths or process names repeat; manual override, child lineage, ordinary pane unaffected |
| O4 — one real user workflow | #89/#134/#88/#91, #418 | No broad refactor; qualify O1–O3 together and fix defects under original issue owners | Live matrix below; reproduce a complete lead + two-worker journey repeatedly; retain separate full-scale gates and unmet requirements |
| O5a — ACP protocol seam | #278/#286, #268, #90/#91 | Add minimal agent-domain modules for driver/codec and tested normalized events; Core retains process and permission effects after identity/authority prerequisites; use existing `profiles/`, `task.rs`, `runtime/specs/agents.rs`; no new crate unless separately approved. Pin official schema; version handshake, fresh session, prompt/update/terminal reply, bounded input, permission cancellation into existing gate | Protocol fixture from pinned schema, malformed/oversize/unknown requests, no implicit fs/terminal capability, wrong session, cancel response, unsolicited update, adapter death and pre-effect-only fallback |
| O5b — structured provider and takeover | #279/#280/#278/#90/#91 | Real adapter/profile and verified takeover while old owner is stopped. Optional capabilities acquired by negotiation; no blanket provider support claim | Authenticated fresh session, two turns, permission, cancel, unsupported capability, explicit session load/resume where advertised without effect replay, qualified takeover one writer |
| O6 — full run/evidence acceptance | #268–272/#277/#281/#285/#286/#290–292 | Extend existing agent-domain run projection and Review evidence/retention, implement durable run event/pinned ref gaps with one owner per store; no additional authority. Minimum run identity needed by O2/O5 is delivered earlier, not deferred here | Immutable candidate and timeline after pane/worktree close, bounded event history, replay without effects, owner-only export, pruning, per-repo attribution, push ambiguity, explicit cross-folder handover; retain all requirement dependencies |

**Dependency check:** historic A3/A5/A4 briefs describe complete AGT delivery, including ACP result precedence and persistent runs. O1 is finite correction of existing PTY behavior. O2–O4 after the required handoff form a *partial*, visible PTY checkpoint; do not declare A4 or #273/#275 complete while their #268/#286/#278 dependencies remain unmet. O5/O6 may be split further when prerequisite run identity/reducer or evidence is needed earlier. Complete upstream prerequisite acceptance before closing dependent requirements, even if a partial vertical slice is delivered first. No cycle is resolved by removing a requirement or marking a partial result done.

**Action contract boundary:** update existing action specs (`runtime/specs/{agents,layout,work}.rs`) and dispatch/authorization in Core, use versioned protocol and both embedded and service clients, then consume the same projections in CLI, MCP and Term. For any added optional field, old callers preserve semantics and unknown values are represented explicitly; reject unsupported required behavior before effects. Test both adapters and old payload compatibility. Avoid duplicating commands in the terminal client or reading Core state files. For #467, choose action names and schema in the implementation PR after reviewing existing menu/palette/action naming; no new action names are pre-approved by this plan. Ordinary PTY behavior is unchanged.

**Durability decision test:** a fault before effects gives a refusal; a fault after potentially performed effects gives an identifiable uncertain outcome and reconciliation (not a retry). Keep Teamwork task receipts separate from Review work acceptance and the eventual run timeline. A run timeline may refer to a task receipt; it must not independently dispatch or overwrite its outcome. Verify same-owner atomic writes, permissions, partial record handling, explicit deletion, retention/pinning and live handoff. Do not promise exact-once provider execution; the guarantee is no blind replay and honest uncertainty.

**Cross-surface test walkthrough:** in an isolated workspace, create a lead with two independently scoped workers, one writing a disposable worktree and one reviewing an exact candidate. The lead proposes tasks via the same typed action used by a person; the gate records each decision, the run/task/turn projection shows dispatch and blocked reason, the worker reports a bounded result, the reducer settles it, the check binds to evidence, and only then a gated successor is eligible. Ask a follow-up with a fresh task ID in the same worker; withdraw an unsent task and cancel a different active one without affecting another objective. Disconnect/reopen the client, then test live service handoff and cold restart separately. Confirm that the lead can read scoped results, never grants itself permission, and a failed or missing check is not a pass. Keep the fixture repo and all accounts separate from actual user work.

### Qualification and UX execution cards

- **Provider evidence matrix:** first reproduce already supported PTY paths with two installed/signed-in distinct profiles and an existing eligible lead; qualify the full #89 lead/worker matrix, including Bob Shell when available. Try Claude Code, Codex, Bob Shell, Copilot and other declared profiles only when installed, authorized and supported; a GUI agent is not automatically a compatible CLI. For each path record installed version/profile revision, authority source, fresh start, two turns, prompt/readiness correlation, grant/refusal, cancellation, result, wake, explicit resume if supported, and a real blocked/unknown case. Observe native subagent or background work only if evidenced. No paid subscription provisioning, secret collection or broad support claim. Use fictional profile and replay tests as cheap deterministic coverage, not a substitute for real evidence. If no signed-in account is available mark NOT RUN with reason.
- **UI evidence:** preserve native navigation and compact chrome. Default/unconfigured: existing title and metadata. Selected/focused: same focus ring/keyboard path, explicit context in permitted details. Hover: bounded context and source; no secret by default. Busy/blocked: actionable reason, not just color; unknown/stale: honest label, no inferred completion. Disabled/denied: no action or leaked counts/snippets. Narrow/overflow: details on demand and accessible labels. Capture actual existing and changed surfaces in matching 1x/2x dimensions, palettes and dense navigation; use isolated scenes and native window capture described in `docs/screens/README.md`; validate keyboard, screenshot comparison, accessibility and performance per UI skill. Original reference images/native hardware were not available for this documentation audit.
- **Customer docs:** at implementation update `website/src/content/docs/agents/{coordination,agent-guide,side-by-side,usage,configuration,integrations}.md` as applicable and `website/src/content/docs/terminal/{workflows,test-in-a-worktree}.md` for context/worktree behavior; `docs/config.md`, config example, security and protocol docs for any newly introduced settings/fields; only update `docs/status.md` after actual product acceptance. Distinguish manual vs reported/inferred, supported vs unavailable capabilities, retention and what recovery cannot prove. No claims from this plan.
- **Repeatable evidence template (existing issue/PR):** candidate SHA / requirement and slice / prerequisite and overlapping PR review / exact command / version and fixture / expected / observed / PASS, FAIL or NOT RUN / baseline comparison and failure injection / user-visible docs / independent review SHA and unresolved blockers. For native, record platform, renderer, scale, palette and capture provenance. For #418 capture same-connection latency, waiter CPU/threads/fds and actual supported capacity rather than inventing thresholds.

### Decision register — owner alignment before coding affected behavior

Already accepted: agent-independent profile-based execution; real visible PTY default; Core sole managed-action/approval authority; no automatic retry; unlabelled tasks are writers; lead counts toward writer awareness; second writer requires an explicit choice; notice-first quiet detection; no model inference; workflows optional; no new mobile extension, IDE, coding harness or model routing. The 60-second await default is not a task deadline. An explicit task deadline is supported subject to existing scope; this does not introduce a silent default deadline.

| Unresolved or qualification-dependent decision | Recommended safe boundary / what can proceed |
|---|---|
| Saved request text and current reply retention/migration (architecture decisions still needed) | Default to metadata and user-chosen title only for *new* retained request text; opt-in bounded redacted prefix up to 500 characters subject to owner approval. Do not silently delete/change existing reply-history behavior; inspect actual settings, migration and deletion, then get owner choice before changing persistence defaults. Reducer work need not wait. |
| Lead cancellation while a child is awaiting approval | Allow only a separately authorized, integration-qualified refusal/cancel path with proven disposition; never automated arbitrary Escape or approval. Pending unknown goes to the person. Test per supported adapter before enabling; retain existing human controls. |
| Notice vs default task deadline | Keep accepted notice-first (quiet notice 15 minutes) and explicit deadline; a blanket 60-minute cancellation default would change approved policy and needs owner decision. Distinguish timeout of await from task deadline. |
| Writer conflict and evidence confidence | Preserve existing explicit-choice policy, provide separate worktree option; intent is not an OS sandbox. Verification for mutable/unsupported scope is inconclusive unless proven; no automatic permission, retry or cleanup. |
| Foundation handoff and release coordination | O1 finite existing gate, not a new milestone. No O2+ expansion before existing acceptance/owner handoff. Beta publication/signing and broader roadmap are independent decisions; no change to old release gates or issue milestone assignments from this plan. |
| Autonomous workflow platform | No implementation commitment; evaluate after core primitives qualify and a controlled read-only pilot proves recurring user value. |

The preparatory research and design are sufficient to start O0 and the already-authorized prerequisite work once assigned. Full runtime readiness requires actual reproduction, qualification, independent review and owner decisions at the relevant gates. Do not use a single giant feature PR as the execution plan.


## 11. Dependency audit and Core independence

**Owner-approved design refinement; static audit of main `0ee69b1bb305293f75dce13a44de63e9feb864f9`.** See amended [ADR-0005](../adr/0005-agents-crate.md), #86 and the existing [Core and packs](core-packs.md) and [crate architecture](crate-architecture.md). This is not a new refactor milestone. O0–O6 remain the delivery plan; implement through current modules and fix the touched ownership seams, not the entire codebase.

### What exists today

The workspace has five packages: `seyal-protocol`, `seyal-client`, `seyal-browser`, `seyal-core`, `seyal-term`. No `seyal-agents`, Teamwork crate or separate orchestration service exists. `seyal-core/runtime` (default) includes runtime modules and optional browser dependency, not a Teamwork-specific feature; disabling default features is a client slice, NOT a terminal runtime without orchestration. Term's service-only build already links only client/protocol of Seyal; the default embedded adapter links Core. A physical crate dependency does not prove a logical ownership boundary.

| Audited seam (main) | Verified source relationship | Consequence / narrow action |
|---|---|---|
| Workspace `Cargo.toml`, Core and Term manifests, `src/lib.rs` | Agent implementation is compiled in Core runtime; browser engine separately linked, Term internal runtime optional | Do not claim binary removal; no manifest or Cargo-feature changes to deliver this plan |
| `packs/mod.rs`, `packs/owners.rs`, `packs/gate.rs`, `runtime/call.rs` | Six first-party packs; Teamwork owns orchestration actions including `agent.task/await/task_cancel/delegate/handover/result`, fan/dispatch/mail/usage; Core owns normal session, basic agent and authorization actions. Registry dispatch and pack gate already unified | Reuse these gates, owner mapping, settings and all client adapters; no new pack or action namespace. Existing `task.*` work-store routing is not a reason to duplicate the Review store |
| `packs/teamwork.rs`, `agents/team.rs`, `agents/task_store.rs`, `packs/slots.rs` | Teamwork owns `TeamState`, leaf lock, task records `runs/tasks.jsonl`, dispatch policy, per-agent slots and usage; `x_team` reaches concrete pack state | Keep task transitions and coordination in Teamwork; ordinary Core operations consume only bounded facts/cleanup hooks. Do not add orchestration fields to Runtime/Agent or another store |
| `packs/hooks.rs`, `packs/ctx.rs`, `packs/teamwork.rs` | `packs::hooks::builtin` constructs all packs including concrete Teamwork; wrapper retains raw Runtime escape hatches (three counted usages in teamwork) and task handlers are inherent `impl Runtime` | Not yet link-independent. Extract pure functions over existing owned state in touched modules; use existing context/gated call semantics. Do not increase escape count or invent a whole new effect API |
| `runtime/mod.rs`, `runtime/sessions.rs`, `pane_env.rs`, `workspace/mux.rs`, `activity.rs` | Runtime holds agent records/Ext/detection map and runs agent tracking, approval routing and detection, sessions build environment/reap/close through agent hooks; pane token and Jump/activity projections use agent identity | These are **basic agent control and Core safety**, not delegated coordination. Preserve plain PTY paths and existing basic agent action contract even if Teamwork is off; move profile-specific decoding/reduction to agent domain as O1 touches it. Generic session lifecycle must not require an orchestration record |
| `access.rs`, `pane_spawn.rs`, `agents/spawn.rs`, `agents_api/blocked_input.rs`, `agents/approval/`, `runtime/call.rs` | Core checks caller/target/ownership, guarded input, spawn policy and approval independently of task results; some managed checks read agent lineage or pack facts | Keep effect gates inside Core; use existing narrow facts hooks (missing scope is refusal). Teamwork may request, reserve its own task budgets and correlate evidence, never grant input/spawn permission. Do not remove pending-approval protection when disabling Teamwork |
| `agents/task.rs::spawn_task_driver`, `packs/teamwork.rs`, `packs/gate.rs` | Task driver loops on service life at 250ms; no explicit Teamwork switch check in that loop, and pack has no custom shutdown override. Gate refuses later actions; automatic-dispatch tick is pack-owned | Static risk to reproduce, not a confirmed live defect. Test disable/race with queued and active work and all managed effect entry routes. Make continued effects fail closed (safely refuse transition if unresolved, or reconcile), stop new delivery, retain human-controlled PTY and evidence; no false stopped state, automatic replay or writer release. Address within O2a existing #273/#283 / #86, not new Foundation scope |
| `agents/mod.rs::ext_prompt`, `agents_api.rs` report intake, `agents/integ.rs::thread_push` | Core agent conversation history still gets prompt/reply writes even though `thread.*` is Teamwork-owned | Off is not proof of no history collection. Preserve current reply retention pending owner decision; isolate minimum turn correlation evidence from optional history when touching O1/O2, never copy transcripts or silently change retention. |
| `ownership.txt`, `tests/architecture.rs`, `tests/architecture/pack_state.rs`, `scripts/check-boundaries.py`, `scripts/check-independence.sh` | Existing per-file owner/debt, Runtime state ratchet, pack-context escape ratchet and crate/service-only import gates. Static scanner cannot see cross-domain calls through inherent Runtime methods; independence script checks sibling allowlist and GUI/client separation, not absent Teamwork | Keep and tighten existing checks per touched seam; add functional regression for the missing behavior, not a second lint system. Do not update allowlists to hide new coupling |

### Architecture diagrams — audited packaging and intended runtime boundaries

**A. Current physical dependency graph (main at audit base).** Arrows point from a Cargo package to a dependency. This is the actual package layout, not a proposal for new packages. The default Core runtime compiles the pack/agent modules; switching Teamwork off does not remove that code from the binary. The service-only terminal build omits the embedded Core dependency. The CLI, MCP server and daemon entry points are built from the existing Core runtime, not separate domain services.

```mermaid
flowchart TD
    TERM["seyal-term<br/>Native GPU terminal"]
    CLIENT["seyal-client<br/>Typed client"]
    PROTO["seyal-protocol<br/>Wire contract"]
    CORE["seyal-core<br/>Headless runtime and built-in packs"]
    BROWSER["seyal-browser<br/>Browser engine"]
    TERM --> CLIENT
    TERM --> PROTO
    TERM -. "optional embedded feature (default)" .-> CORE
    CORE --> CLIENT
    CORE --> PROTO
    CORE -. "runtime feature (default)" .-> BROWSER
    CLIENT --> PROTO
```

There is no `seyal-agents` package today. A future compiler-enforced boundary is a #86 measurement and architecture decision; the current implementation packages need no crate or manifest change. A runtime without a mandatory orchestration implementation dependency is the extraction target if separately approved, not a claim about the present binary.

**B. Target logical component/authority diagram within today's single runtime.** Solid arrows are authorized request/effect paths, dashed arrows are bounded facts/events/projections. They are not Cargo imports. The six first-party packs are existing logical domain owners; labels describe responsibilities, not new services, registries or APIs.

```mermaid
flowchart TB
    HUMAN["Human operator"]
    LEAD["Lead or independent agent"]
    EXT["Authorized automation or workflow client"]
    UI["Native desktop / CLI / MCP / socket or embedded client"]
    HUMAN --> UI
    LEAD --> UI
    EXT --> UI

    subgraph R["One Seyal headless runtime — existing composition"]
        subgraph K["Core execution and authorization"]
            GATE["Single typed action registry<br/>Caller, target, permission and pack gates"]
            EFFECT["Process / PTY / session / layout<br/>Guarded input, request and approval"]
            EVENT["Versioned facts and projections<br/>Events, basic session and attention state"]
        end

        subgraph A["Agent integration domain — existing agent modules"]
            PROFILE["Profiles / capability validation"]
            DRIVER["Visible PTY adapter<br/>ACP after qualification"]
            REDUCE["Correlated turn evidence<br/>One lifecycle reducer target"]
            PROFILE --> DRIVER
            DRIVER -. "source evidence" .-> REDUCE
        end

        subgraph T["Teamwork pack — optional coordination"]
            TASK["Task identity, reservations,<br/>dependencies, dispatch, cancel and wake"]
            RECORD["Existing Teamwork task state<br/>and runs/tasks.jsonl receipts"]
            TASK --> RECORD
        end

        subgraph P["Other existing independent packs"]
            REVIEW["Review — work and verification evidence"]
            REMOTE["Remote — SSH / Kubernetes"]
            AUTOMATION["Automation — jobs / schedules"]
            BROW["Browser — managed browser"]
            PLUGIN["Plugins — optional contributions"]
        end

        GATE -->|"basic shell and individual agent actions"| EFFECT
        GATE -->|"eligible agent action"| PROFILE
        DRIVER -->|"authorized process or input effect"| EFFECT
        GATE -->|"Teamwork action when enabled"| TASK
        TASK -->|"authorized nested action"| GATE
        GATE --> REVIEW
        GATE --> REMOTE
        GATE --> AUTOMATION
        GATE --> BROW
        GATE --> PLUGIN
        EFFECT -. "session facts" .-> REDUCE
        REDUCE -. "correlated turn state" .-> TASK
        REDUCE -.-> EVENT
        EFFECT -.-> EVENT
        TASK -. "scoped task projection" .-> EVENT
        REVIEW -. "bound evidence projection" .-> EVENT
    end

    UI --> GATE
    EVENT -. "versioned projection / response" .-> UI
```

The gate-to-Teamwork and Teamwork-to-gate arrows are request/response interactions at different steps, not a dependency cycle or permission bypass. Only the existing Core authority can perform managed operations; Teamwork cannot grant itself or directly drive the other pack internals. Existing Review acceptance and Teamwork task receipts remain separate. The agent-domain reducer provides evidence, not authority. Generic session operations do not require a Teamwork record or scheduler. Workflow definitions, if adopted later, request the same actions with local owner-confirmed bindings; they install no new authority.

**C. Representative local delegation sequence — intended acceptance path, not a claim of current behavior.** The sequence groups internal steps conceptually; it does not define new wire verbs. For an existing worker, skip launch; the same readiness/identity and guarded input checks apply.

```mermaid
sequenceDiagram
    actor H as Human / lead agent
    participant G as Core gate and effects
    participant T as Teamwork
    participant A as Agent domain / driver
    participant W as Worker PTY
    participant V as Review evidence
    H->>G: agent.task with target and scope
    G->>G: Validate caller, pack state and authorization
    alt Refused or needs person
        G-->>H: Explicit refusal or existing approval request
    else Eligible
        G->>T: Reserve bounded task and record intent
        T->>G: Request authorized launch or existing target
        G->>A: Resolve profile, target and current occupancy
        G->>W: Launch if needed, preserve human control
        A-->>G: Qualified readiness for same occupancy
        T->>G: Request guarded delivery
        G->>G: Recheck grant, pack, identity and draft
        alt Delivery not permitted or uncertain
            G-->>T: Refused or uncertain, never blindly resend
            T-->>H: Task status and reconciliation required
        else Eligible delivery
            G->>W: Submit once
            W-->>A: Correlated source events or bounded reply
            A-->>T: Provisional end / settled turn evidence
            Note over A,T: Early result is not turn settlement
            H->>G: agent.await
            G->>T: Scoped bounded wait or read
            opt Verification requested / dependency gated
                T->>G: Authorized verification request
                G->>V: Check exact candidate and approved scope
                V-->>G: Pass, fail or inconclusive evidence
                G-->>T: Bound evidence reference
            end
            T-->>G: Labelled result / outcome / verification
            G-->>H: Scoped response and attention projection
        end
    end
```

A bounded await is a separate caller action; it does not block unrelated reads or cancellation and a completed task does not mean verified business acceptance. On lost delivery evidence or restart, retain identifiable uncertainty and reconcile, not replay. On Teamwork off, refuse new coordination and reconcile already-admitted effects safely; never silently release an uncertain writer or disable Core's protected human approval/input. Underlying ordinary PTYs and basic agent controls remain usable. On restore, task records are history/evidence unless their existing live authority is actually proven. No new daemon, plugin execution engine, mandatory harness, packages or feature flags.

### Implementation and evidence additions (reuse existing issues)

| Pickup | Smallest outcome and verification |
|---|---|
| O0/#86 baseline | Compare exact head / overlapping PRs; record manifests, owner table, raw Runtime escape count and pure vs effect entrypoints. Use existing architecture and pack tests; inspect `scripts/test-packs.txt` before claiming an all-off run passes. The existing crate-architecture note records 163 tests of unrelated functions needing a pack on the way (historical count, not newly measured). Do not classify incidental regressions as expected disabled behavior. |
| O1/#388 finite correction | Keep source correlation, single agent readiness, protected inputs and launch fixes in existing agent/basic control modules. Touch kernel only for already required effect/identity corrections. Run pack/stand-alone regression: `scripts/test.sh --release --locked -p seyal-core --test packs_core_only --test packs --test architecture` plus named O1 tests and normal engineering gates. Do not block O1 on physical packaging or full #86 acceptance. |
| O2/#273/#283/#86 | For each migrated coordination operation, move the pure decision under Teamwork's existing owned state; retain validated effect and scoped authorization at Core. Test Teamwork alone off while Remote/Automation/Review stay enabled; all-off with ordinary shell, layout, recovery and single-agent control; all-on unchanged. Exercise direct/embedded/socket/CLI/MCP pack refusal, stale/redeemed/scheduled calls, queued/active task switching, blocked user approvals, closure/rename while off, task records after restart/re-enable and duplicate-delivery prevention. Refuse unsafe switch or visibly reconcile pending work; retain task-ID restoration, store health/privacy and required close/rename/approval hooks off. No idle dispatch/coordination timer when off after in-flight work reconciled. Record blocked checks; no claim of zero allocations or OS sandbox. |
| O3–O6 | UI uses the same projections with pack off/unavailable truthfully signalled; manual context still works without Teamwork through existing Core-owned layout/actions; do not route #467 manual objective through Teamwork-owned `context.*`. ACP and runs are added to agent domain and Teamwork ownership as appropriate; Core effects only. Continue existing native/live/scale gates; preserve cross-pack independence and no new raw `Runtime` access. |
| #86 later, separate architecture decision | Compare module isolation with pure-domain extraction: measure targeted build/test wall time, runtime-free fixtures, dependency tree, interface/lock complexity and migration risk on matched hardware. If physical separation is justified, approve a narrow migration and prove an actual standalone execution artifact excludes orchestration code/dependencies while retaining existing service/embedded contracts; composition above Core, no cycles. Do not force a mandatory pure library containing orchestration into Core or start a broad multi-crate migration to land an orchestration feature. |

The existing all-off test `tests/packs_core_only.rs` exercises shell/session, layout, stand-in agent launch/list/close, settings, events and restart; its Teamwork refusal probe is `usage.summary`, not full task-in-flight behavior. The Linux-only `scripts/test-core-only.sh` locks all six packs off in a private mount namespace and classifies pack-related failures. Use the targeted suite for routine PRs and the existing all-off gate in its supported environment (never change the user's system policy). Inspect existing failures rather than broadening exclusions. In addition to functional proofs, record idle wake-ups/CPU, memory and unrelated request latency with Teamwork off versus on/idle under matched load using existing perf practices. These are implementation checks under existing requirement owners, not new milestone gates.

All findings here are static and reviewable, not new runtime or performance results. No requirement closure, roadmap or release change. The first implementation PR remains an existing finite defect under O0/O1.
