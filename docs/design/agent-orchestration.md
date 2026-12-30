# Agent orchestration: any agent drives others (AGT-060..063, AGT-069, AGT-070, AGT-073..075, ADR-0007)

For the exact-base audit, delivery sequence and local completion evidence, see [local orchestration and task-aware execution completion plan](agent-orchestration-completion.md). It clarifies sequencing and status without replacing this action contract.

**Development build.** `agent.task`, `agent.await` and `agent.task_cancel` support visible PTYs and configured local ACP workers. `agent.handover` and `agent.delegate` keep their existing caller contracts and share task admission. `agent.grant` can authorize bounded decisions on matching descendant prompts. An exact reply read exposes its provenance and availability. These additions are absent from release 2026.12.16.

Admission reserves the parallel-turn budget and the writer’s checkout before launch. A new keyed request records the caller and request identity. Retries return the original task ID. Pane callers retain their separate child and depth limits. When an approval is required, repeat the exact request after approval. Verification also requires authority to run the check.

The service that owns the state directory stores bounded task history under `runs/tasks.jsonl`. In-memory embedders have no durable task file. At cold restart unresolved work becomes orphaned and queued prompts stay unsent. See [operator guidance](../../website/src/content/docs/agents/coordination.md) for current actions and limits. The remaining design examples describe the intended contract where they differ from the implementation.

**Goal.** Claude, Codex, Bob or any profiled agent, from its own pane or headless, opens panes/tabs,
starts the same or another kind, sends it work, gets the answer, follows up, and continues its own
flow; a person and an external MCP client can do the same. Everything is visible in the run tree
and recorded in the event log. Overview: [agent-platform](agent-platform.md).

## What exists (kept)
`agent.start {kind|argv, placement: tab|split|auto, cwd, worktree, prompt}`; `agent.prompt {wait}`
with correlated outcomes; `agent.handover`/`agent.delegate` → task delivered when idle and nobody
types; `agent.result`; verified mail; pane token `spawn` with descendant/depth limits and one-use
approvals; curated MCP tools.

## Gaps closed here
1. No blocking wait on a result (orchestrators poll mail).
2. The result exists only if the child obeys an instruction.
3. Tasks in memory, two code paths, lost on restart.
4. No follow-up thread, no close policy, no subtree cancel, no budgets, no deadlock guard.
5. A child's approval has no route except a person noticing its pane.
6. An idle orchestrator is not told that a child finished.

## Contract
`agent.task {to | new: {kind|argv, name?, driver: pty|acp|auto, placement?, cwd?, worktree?,
preset?, mode?}, task, context?: {notes, files, git, recap, results: [task]}, after?: [task],
thread?, reply: auto|result|turn, verify?: {command, timeout_secs}, close: never|when_clean,
deadline_secs?, delivery_timeout_secs?}` → `{task, to, run, driver, created, delivery}`.
- `driver`: `pty` (default for every caller) = the agent's real TUI in a pane/tab the person can
  watch and type into; `acp` = headless child shown in the run tree and conversation view, used
  when the person or orchestrator asks for background work; `auto` = `acp` when the kind's ACP
  driver is qualified, otherwise `pty`. A headless child can be taken over later (`run.takeover`).
- `placement`: honors what the person asked ("separate pane" → `split`/`auto`, "new tab" →
  `tab`); without a request the existing default applies; focus is never stolen.
- `after` (AGT-074): the task waits (`waiting`) until those tasks are `done`, then is delivered;
  if one ends otherwise it becomes `dependency_failed`. The plan proceeds even if the orchestrator's
  own turn ended. `context.results` attaches those tasks' results (bounded, labelled, untrusted).
  `done` alone is not verified acceptance. For the proposed team experiment, a required evidence
  gate checks exact accepted attempt/result/input/target before preparing or delivering a gated
  successor; a failed, stale, absent or uncertain check blocks it. An explicit corrected follow-up
  and new evidence binding can make it eligible using the same task owner, not a second scheduler.
  This does not change ordinary ungated `after` behavior or add an alpha requirement.
- `verify` (AGT-075): after the child's turn settles, Seyal runs the command in the child's
  worktree through the evidence gate (AGT-032), bound to the exact tree; the result reports
  `verify: {passed, exit, output_tail, tree}`; a failure keeps the task `done` with
  `verified: false` so the orchestrator can follow up (`thread`) on the same child.
- `reply: auto` = `turn` for ACP children (exact turn end), `result` otherwise; `result` waits for
  `agent.result`; `turn` completes at the first settled turn after delivery.
- `thread`: an earlier task id; goes to the same child run, which keeps its context.
- `close: when_clean`: close the child after done only if its worktree has no uncommitted change.
- `deadline_secs`: past it the task is cancelled (recorded `deadline`).

`agent.await {tasks: [id], mode: any|all, timeout_ms (default 60000, max 600000)}` →
`{done: [...], pending: [...]}`, each `{task, status, result: {text, source, untrusted: true},
run, now: {state, activity}, changes: {files, commits}, blocked?: {request}}`.
Statuses: `waiting → queued → delivered → working → done | blocked | undelivered | orphaned |
cancelled | deadline | dependency_failed`. `blocked` returns at once with the request id (see approvals). `orphaned` = child run
ended without a result. At timeout → `pending`; the caller loops (keeps MCP tool calls short).

`agent.task_cancel {task, tree?: true}`: children first; ACP `session/cancel`, else the profile's
cancel capability, else the interrupt key; outcome `requested` vs `confirmed` (AGT-026).

`agent.reply {task}` belongs to Teamwork. It uses the same task-giver boundary as `agent.await`. The local owner can also call `run.reply {run_id, turn?}` with Teamwork off. `turn` is the numeric submission generation. Both paths can return up to 64 KiB of a live structured reply after a qualified end. Receipt text and the optional 500-character retained run excerpt have separate limits. Every response identifies its source, provenance, availability and untrusted text.

**Follow-up.** Continue a live assignment with `agent.task {thread: …}`. A failed check requires an explicit follow-up. Inspect an orphaned assignment before starting new work. Resuming a qualified provider conversation and submitting a new task are separate decisions.

## Result sources (labelled in every result)
1. `acp` identifies the negotiated protocol turn’s reply.
2. `result` is the PTY child’s explicit `agent.result` for this task.
3. `hook` requires a profile rule that correlates the provider’s reply to the submitted turn.
4. `transcript` requires a qualified selector and the same provider session and turn.
5. `screen` requires an opt-in wrapper, a one-use challenge and an intact frame for the same PTY input. Ordinary screen text cannot establish a reply.

Core bounds task results to 16 KiB, redacts them and labels them untrusted. A cooperative frame has a separate 8 KiB limit. A settled turn without qualified text can report `unavailable`. A reply by itself cannot authorize input, settle a turn or certify verification.

## Safety (AGT-070)
- **Budgets per root:** `agents.max_depth` (2, as the pane-token default), `agents.max_children`
  (4), `agents.max_parallel_turns` (4, ACP sessions start their own MCP servers, so this protects
  the machine), per-task `deadline_secs`. Beyond limits: `approval_required` naming a person's
  request (existing flow). Cost caps are passed to the agent only when its profile declares the flag.
- **Deadlock refusal:** the await graph (who awaits which task's run) is checked; an await that
  would close a cycle fails `would_deadlock` with the cycle.
- **No automatic retry.** A failed or orphaned task is reported; the orchestrator decides.
- **Untrusted content:** task text, context packs and results are data; delivery uses bracketed
  paste for `pty`, a prompt content block for `acp`; nothing is interpreted by Seyal.

## Approval routing (AGT-069)
A child's permission request (ACP `session/request_permission`, or a screen/hook-detected block)
becomes one Core request in the cross-agent inbox (`run.inbox`), notifying per the user's settings.
Decided by, in order: a matching user policy rule (`agents.approval_rules`, e.g. `{root, kind,
tool_kinds: ["read","search"], decision: "allow_once"}`), an approve grant a person gave to an
ancestor session (`agent.grant {agent|session, scope: subtree, rules, kinds?, expires_secs}`), else a person. The
orchestrator sees `blocked` in `agent.await` and may tell its user; it cannot answer without a
grant. For `pty` children the answer uses the profile's approve/deny keys (`agent.answer`). Every
decision is logged with its decider.

**Implemented for pane-started children (PTY, observed prompts).** Child = an agent with a spawn
ancestor (`pane_tree`; an agent made by `agent.task` is covered only if it is also a spawn
descendant, which routing checks, task budgets use `agent.parent`). One request per blocked prompt
(session + digest of the redacted shown lines), kind `approve`, with a Core-written `review`. The
shown lines are fixed when the route is made; the request, the stale check (re-sampled before any
key), the answer and the decision record all use exactly them, so a changed command under an
unchanged question is a different prompt. Every path (rule, grant, `request.answer`, `agent.answer`)
claims the route under the state lock before typing, so a prompt is answered once; a send that is
deferred (a person typing) or failed retries; keys that leave the same prompt on screen, or a lapsed
request, open a new person request; a prompt that vanishes unanswered is recorded `prompt_gone`.
Decided by, in order: `agents.approval_rules` (a consent key: held in the config file until a person
approves; `{id?, rule, digest, kind?, root?, decision}`), then a live grant (`agent.grant {agent|session,
rules:["id:digest"], kinds?, decision?, expires_secs ≤ 3600, max_uses?}`, scope `approve`, bound to the
holder's session, revocable), else a person. **Automation is narrow:** the manifest rule must carry
`auto: true` (author opt-in; loading it needs `approve`), `last_line` (anchored on the last screen
line), be the only blocked rule matching the screen, have keys for the choice, and still have the
digest the user rule or grant named. Anything else (including every built-in rule) is attention for a
person. Notes: `root` and `kind` compare names the starter chose (`root` is a narrowing, not an
authority: a pane can name its own child `lead`); rule and grant decisions are recorded decisions with
no open request; the decision log keeps the newest 256 records (identical non-decision outcomes merge into a
`count` and go first when it is full; it is written whole to `runs/approvals.json`, mode 0600, only
by the runtime that owns the state directory, and read back at start; `agent.approvals`
returns the newest 16, `agent.approval` events carry each one); `request.cancel` on an agent prompt
needs `approve`; the recorded decider is the connection's identity, not what the caller claims. Input gate:
while a child's prompt is open (a route that is not over, or a blocked child with spawn ancestors),
every `input`-scope action that can type an answer into it (keys, text, paste, mouse, tapes,
buffer paste, `agent.keys`, `agent.prompt`, a broadcast) is refused to a caller without `approve`.
Selection, viewport scrolling (`session.scroll`; not `session.wheel`, which can encode arrow keys
or mouse presses for the program), theme, copy mode, the recorder, `agent.interrupt` (the safe direction), mail,
results and an agent hook's own claims (`pane.report`, `pane.subagent`) are not gated; `review.send`
types into the agent and stays gated (`INPUT_NOT_GATED`; a test lists the registry against it, so a new input action is gated
until listed). Limits: this is Core's gate, not an OS boundary (same user: a process outside
Seyal can write to the pty); a prompt whose text keeps changing (over 4 changes in 60 s) gets one
request that offers no keys, "answer in the agent's own pane", because an answer cannot be bound to
a moving prompt; a slow child that has not yet consumed a typed answer for 3 s may be asked about
again (up to 3 times). `agent.get` of a blocked child carries
`blocked_request`, since a pane token cannot call `agent.approvals`.

## Orchestrator onboarding (AGT-073)
Any kind can orchestrate when it can (a) call Seyal and (b) knows how. (a) MCP registration from the
profile's `[mcp]`, and always the `$SEYAL_CLI` in the pane environment (works for any agent with a
shell tool, no MCP needed). (b) The version-matched Seyal skill (SCRIPT-026 `skill.get`), placed
per profile `[instructions]` (e.g. `~/.claude/skills/seyal/SKILL.md`, `~/.bob/skills/seyal/SKILL.md`,
or a managed block in an `AGENTS.md`), with approve scope + confirm, idempotent, marker-owned. The
skill teaches the recipe: check `SEYAL_PANE`; honor the person's pane/tab wording; `agent.task`
(new or to); `after`/`context.results` for dependent steps; loop `agent.await` (short calls);
verify; follow up with `thread`; read `agent.reply` to summarize; never answer a child's approval
without a grant; close only what it opened. `agent.guide` returns the same text for agents without
a skill system.

## Hand-off to an agent in another folder (AGT-079)
**Development build.** The local owner can open **Hand Off Work…** from a managed pane.
Term asks Core for `agent.handover.preview` with the agent name, pane, session and run ID.
A qualified, settled task reply for that submission can supply an editable brief. An unavailable
reply leaves it empty. The same flow works across enabled profiles without parsing refusal text
or widening access to the sender’s folders.

On **Review Handoff**, a second preview call binds the source, target folder, receiver profile,
brief and selected notes. Each text field is bounded to 4,096 UTF-8 bytes. The one-use
`preview_id` expires after 120 seconds. Core keeps at most 32 pending previews in memory.
Confirmation calls `agent.handover` with the reviewed values. The receiver starts in a new tab
in the selected directory. The form passes text inline and creates no file in the destination.
The existing task receipt and labelled result paths apply.

`agents.cross_workspace` is a boolean, enabled by default. Disabling it refuses both routes
outside the sender’s recorded folders. An agent requesting such a task receives
`approval_required`. It can repeat the exact request after the person approves the destination
and content. The approval is bound to the physical directory. No saved grant replaces that
decision. A folder picker with attachments, automatic diff selection and placement controls
remain proposals beyond the current form.

## Wake
When a task of an idle orchestrator finishes, Seyal uses the metadata-only wake (AGT-043): one
line naming the task and `agent.await`, never the result body, only when it is idle and nobody
types; for an ACP orchestrator, a turn is not started (it is told on its next await). Opt out per run.

## Persistence

The service rebuilds bounded history from `$STATE/runs/tasks.jsonl`. At cold start it preserves terminal outcomes and marks unfinished tasks `orphaned`. An uncertain write stays uncertain. No queued prompt is replayed. A matching keyed retry returns the original task ID even after the task body is compacted. A qualified `run.resume` creates a linked run and sends no prompt. `agent.delegate`, `agent.handover`, `agent.handovers` and `agent.delegation` keep their fields.

## MCP discovery

The curated profile includes `seyal_agent_guide`, `seyal_agent_task`, `seyal_agent_await`, `seyal_agent_reply` and `seyal_agent_task_cancel` where the connection and pack settings allow them. The full profile also lists the legacy `seyal_agent_handover` schema. Direct calls to the alias keep their existing checks. A lead can discover eligible workers, assign a task, wait for it, inspect its exact reply and submit an explicit follow-up with `thread`. See the [recorded trials](agent-recording.md#scoped-mixed-provider-pty-delegation-on-2026-12-28) for qualified combinations.

## The reference workflow (acceptance scenario)
A person asks an orchestrator (Claude, Codex or Bob, in a Seyal pane): "in separate panes, use Codex
for task 1 and Claude for task 2, wait for both, then start task 3 in another pane using their
results, check it, and summarize."
```
t1 = agent.task {new:{kind:"codex", placement:"split"}, task:"task 1", verify:{command:"make test"}}
t2 = agent.task {new:{kind:"claude", placement:"split"}, task:"task 2"}
agent.await {tasks:[t1,t2], mode:"all"} → pending … (loop) → t1 done, verified:false; t2 done
t1b = agent.task {thread:t1, task:"tests fail: <output tail>; fix and finish",
                  verify:{command:"make test"}}   (same pane, same context)
agent.await {tasks:[t1b]} → done, verified:true on current candidate
# Only now submit task 3 using the accepted corrected result; do not attach t1.
t3 = agent.task {new:{kind:"codex", placement:"split"}, task:"task 3", after:[t1b,t2],
                 context:{results:[t1b,t2]}}
agent.await {tasks:[t3]} → done → agent.reply {task:t3} → check availability and evidence → summarize
```
This example uses explicit caller verification before submission; an optional team recipe would enforce the same readiness condition in Core before dispatch, without relying on the lead to obey instructions. If the accepted candidate changes, the gate must revalidate; no automatic correction or retry.

Every step is visible: three panes with live state dots, the run tree with tasks and their
dependency, the timeline, changes per child, and the export afterwards.

## Example (an agent orchestrating three kinds)
```
seyal_agent_task {new:{kind:"bob", driver:"acp", worktree:"auth-tests"}, task:"write tests for src/auth.rs"} → t1
seyal_agent_task {new:{kind:"codex", driver:"pty", placement:"tab"}, task:"profile the build"}         → t2
seyal_agent_task {new:{kind:"claude"}, task:"review docs/api.md", reply:"turn"}                       → t3
seyal_agent_await {tasks:["t1","t2","t3"], mode:"any"} → t3 done (source: protocol)
seyal_agent_task {thread:"t3", task:"fix the two issues you found"}                                   → t4
seyal_agent_await {tasks:["t1","t2","t4"], mode:"all"} → t1 blocked {request: rq9}  (person approves in the inbox)
seyal_agent_await {tasks:["t1","t2","t4"], mode:"all"} → all done; t1 changes: 3 files, 1 commit
```

## Tests
Hand-off (AGT-079), with stand-in agents of two kinds and two temp repos: person-started from a
pane → child in the other folder with the edited brief and attachments, nothing written there,
result back to the source as labelled mail; agent-requested with an outside cwd → card, pending
status, allow → delivered, deny → `refused`; an inside cwd → no card; a grant or rule does not
auto-approve it; `agents.cross_workspace = false` refuses both; oversize content refused; the kind list
equals the enabled profiles; no source string or menu entry names an agent.

The reference workflow end to end with stand-in agents of three made-up kinds (and live with real
kinds when installed). Stand-in agents (scripted PTY program; stand-in ACP agent) for: `after`
ordering and `dependency_failed`, `context.results`, `verify` pass/fail bound to the tree, follow-up
after a failed verify, resume of a closed child, each reply mode and source, blocked
early return and every approval path (rule, grant, person, expiry), orphaned on exit, follow-up on
the same run, await any/all with pending, deadline, subtree cancel order, budgets and
`approval_required`, deadlock refusal, restart persistence and ACP resume, `close: when_clean`
keeps a dirty child, wake only when idle and never with the body, pane-token-only orchestrator.

## Proposed post-Foundation experiment: portable agent teams and optional workflows

[Portable agent teams](agent-teams.md) refines the optional experiment introduced in #389, not the accepted task contract above. The team definition is independent of profession, experience preference and agent launch profile: arbitrary role descriptions, local member bindings and bounded activation. A person or any eligible agent can coordinate ad hoc work; a repeatable recipe is optional. No mandatory manager, hardcoded stage or second runtime. Reuse ADR-0007's task/dependency/result/evidence/approval model, not a new scheduler. Compare single-agent work with independently scoped fresh-context or concurrent tasks only when justified. The prior developer sequence is one illustrative validation scenario, not the product requirement. #164 owns proposed design, #170 portability feasibility, #89 existing lead/worker qualification and optional later experiment; existing alpha and Foundation gates are unchanged. See the proposal for context, authority, import/export, lifecycle, interoperability, evaluation and open decisions.
