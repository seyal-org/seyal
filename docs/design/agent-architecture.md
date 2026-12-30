# Agent architecture

> **Delivery reconciliation (2026-12-26):** The approved proposal below remains historical. See [implementation handoff](agent-orchestration-completion.md#10-implementation-handoff--small-pr-contracts) for current-base ownership, known-fault guards and decisions still required. Teamwork currently owns `runs/tasks.jsonl`, separate from Review work records; do not add another recovery store or assume the older "nothing implemented" statement is current. Notice-first remains accepted; request retention and cancellation during approval are still decisions/qualification gates.

Dec 23, 2026

> Added to the repository with a verification pass: see [Checked against the code](#checked-against-the-code) at the end. The text above that section is the approved proposal, unchanged. Recording tooling and fault tests are described in [agent recording](agent-recording.md).

Seyal decides what an agent is doing in one place, only on evidence tied to that agent’s current turn. The first beta needs one new code module and no new data file. Nothing here is implemented yet.

## Decisions still needed

- [ ] **Saved request text is off by default.** Recommended. A recovery record works without it, and masking cannot catch every secret. People can allow up to 500 characters.
- [ ] **May a lead cancel a child that is waiting for approval?** Recommended: yes. Cancelling sends Escape, which should decline the request. It lets a lead refuse, never approve. A test must confirm this for each supported agent.

## What was approved, and what checking changed

| Decision | Result of checking |
| --- | --- |
| Lightweight recovery records | Confirmed. Request text is not needed by default |
| Notices instead of a default deadline | Confirmed. The quiet notice moves from 10 to 15 minutes |
| People answer anything that may be an approval | Confirmed, and wider than first thought. Today another caller could also relabel an approval as a question |
| Live update despite unfinished tasks | Confirmed, but only after the faults below are fixed. Then surviving agents stay tracked instead of becoming `unknown` |
| Lead counts in writer awareness | Confirmed |
| Unlabelled tasks count as writing | Confirmed |
| Queued tasks can be withdrawn | Confirmed. Nothing does this today |

Reading the code turned up three faults. Each needs a failing test first, then a fix for the beta:

- **A live update cuts agents off.** The new service deletes pane credentials before it takes over the panes. Agents keep working, but their reports would be refused.
- **Multi-line prompts are unsafe after a live update.** The new service does not know the agent accepts pasted text, so each line could be submitted separately.
- **Task IDs repeat.** They restart at `t1` with the service, so an old agent’s result could name a new task.

## Shape

```text
Callers    window, CLI, MCP, waiting agents
              |
Core       task service (send, wait, notices, folder choice)
              |
           turn reducer (the only decider)
           live state in memory + small recovery record on disk
              |
Sources    hooks | plugins | screen (hints only) | ACP later
              |
Profiles   one data file per agent
```

A new agent adds a profile at the bottom. A new kind of integration adds one source. Neither changes the reducer.

## Rules that must always hold

1. **One decider.** Only the reducer sets a turn’s state. The window, CLI, MCP and waiting agents read the same record.
2. **Matched or unknown.** A turn ends only on evidence tied to that turn.
3. **Time is not evidence.** It can raise a notice, never decide an outcome or unlock anything.
4. **Settled is final.** Nothing builds on a turn until it settles.
5. **Never resent automatically.** A person, a lead or the CLI itself can still repeat work.
6. **If it might be an approval, a person answers.**
7. **Claims stay claims.** A reply is not proof, and a session ID grants no access.
8. **No agent names in Core logic.** Differences live in profile data.

## Three records

| Record | Meaning | In the beta |
| --- | --- | --- |
| Run | One logical agent session. Process, pane and session ID are optional details | Today’s `Agent` record |
| Turn | One prompt until it settles | Replaces the submission fields and `TurnRecord` |
| Task | Work given to a run | Today’s `Task`, plus an ID that is never reused, its turn, folder, access and final outcome |

**Children Seyal did not start** stay as notes on their parent. They get no run, turn or task. Their stop events never end the parent’s turn. If one asks for permission, the request names that child.

## How a turn is matched and settled

```text
Queued  -> Sent       text typed
Sent    -> Running    start matched
Sent    -> Uncertain  no start seen
Running -> Blocked    needs action
Blocked -> Running    answered
Running -> Ended      end matched
Ended   -> Running    works again
Ended   -> Settled    seen idle
Running -> Unknown    no end seen
```

**Matching the start.** Three keys are tried in order:

1. The task ID, which every handover prints in its text
2. A fingerprint of the prompt, taken after removing wrapper lines the profile names
3. The only waiting turn, if nobody typed in the pane since it was sent

The second key exists because Claude’s hook can add [marker lines around pasted text](https://code.claude.com/docs/en/hooks), and Seyal sends prompts as a paste. The fingerprint is taken before long text is shortened. An event that matches nothing never touches a managed turn.

**Matching the end.** With a turn ID, the end must carry the same one. Without it, the session must match and no other prompt may have started since.

**Settling.** An end is provisional, because another hook can tell the agent to continue. The turn settles once the agent is seen idle for the settle window and reports no background work.

- **Work resumes before settling:** the turn goes back to running, and nobody is woken.
- **Work resumes after settling:** the outcome stays, `continued_after_settle` is recorded, and the lead is told once.
- **`agent.result` arrives early:** it is kept, and the task settles when the turn does.
- **Clearly idle, but no end event:** the task settles with the explicit result if there is one, marked `end_unseen`. Otherwise it is `unknown`.

**Known weak point:** an agent that continues by itself in separate turns can settle early. The lead is told, but Seyal cannot prevent it.

## Outcomes and notices

An outcome says how work ended and needs evidence. A notice asks for attention and changes nothing. `uncertain` is neither: the prompt was typed but no start was seen, so it is never sent again automatically.

| Outcome | Evidence |
| --- | --- |
| `done` | The agent gave an explicit result and the turn settled |
| `settled_without_result` | The turn settled, but only a reply exists. The lead must check the work |
| `failed` | The agent reported a failure, or its process ended mid-turn |
| `interrupted` | A person or the agent stopped the turn |
| `cancelled` | A caller withdrew or cancelled it, and the stop was seen |
| `undelivered` | The receiver ended before the prompt was sent |
| `unknown` | Seyal lost track, or the agent is idle with no end event and no result |

| Notice | Raised when | Default |
| --- | --- | --- |
| `still_queued` | A prompt has not been delivered | 10 minutes |
| `quiet` | No report and no screen change during a turn | 15 minutes |
| `paused` | The agent reports a usage limit | At once |
| `needs_person` | The agent waits on something only a person may answer | At once |
| `overdue` | The caller’s own time budget has passed | No budget unless set |

Each notice is sent once per episode and can be changed in settings.

**Why 15 minutes:** Claude lets a single command run for [up to ten minutes by default](https://code.claude.com/docs/en/tools-reference), so a 10-minute notice would fire during ordinary builds.

**Both defaults are provisional.** The recording step measures real gaps, on the machine only and with no telemetry. The proposed target is a false notice in fewer than 1 in 100 turns.

**Waiting** is separate from all of these. A caller’s wait ends after 60 seconds by default and 10 minutes at most, returns `pending`, and leaves the task alone.

## Approvals

One check in Core covers every way of typing into a pane: send, keys, answer, queued replies, handovers, CLI and MCP.

- **An agent may type into a waiting pane only if** that pane’s own hook reported a plain question and its profile marks that event as one.
- **Everything else goes to a person.** That includes prompts seen only on screen, unclear events, and reports from any other caller.
- **Protection ends on evidence, not time.** The agent reports moving on, the turn or process ends, or a person answers or dismisses it. The current 15-minute expiry becomes a reminder.

**The cost:** a lead cannot answer simple questions for agents without good hooks. A false match on screen also waits for a person.

**The limit:** a program running as the same user outside Seyal’s credentials can still act as that user. This check prevents mistakes, not a hostile program.

## Sharing a folder

The lead chooses. Sharing suits a tester who must see the same files.

- **Unlabelled tasks count as writing.** A caller can pass `access: "read"`.
- **The lead counts as a writer.** Its first writing child borrows the folder with no question. If the lead keeps working there, it gets one warning.
- **A second writer needs a choice.** The task is refused as `shared_writer`. The lead repeats it with `access: "read"`, `worktree: true` or `share: true`.
- **Agents a person opened** in that folder count while they are working or blocked.
- **An `unknown` task keeps its place as a writer** until its process ends, it is seen idle, or a person clears it.
- **Restricted agents** may choose `worktree: true` only.

When writers share a folder, the result says `mixed_changes`, because Seyal cannot tell whose edit is whose. It does not control file access.

## Recovery records

Each task gets one receipt in the existing `work.json`. Live state stays in memory.

**Saved by default:** task ID, sender, receiver, agent kind, folder, branch, starting commit, session ID, access choice, times and outcome.

**Not saved by default:** the request and the reply. With the session ID, a person can usually reopen the agent’s own history to see the request. Folder and branch names can themselves be sensitive, so `privacy.delete` covers these records too.

| Request text setting | What is kept |
| --- | --- |
| `0` (default) | Nothing |
| `1` to `500` | That many characters, masked |

The full text is masked before it is shortened, so a secret cut in half is not missed. Setting it back to `0` removes text already saved.

**Why off:** masking finds known shapes, not confidential meaning. Published results vary widely: pattern matching caught [nearly every secret in one study of issue reports](https://arxiv.org/pdf/2410.23657), while [a comparison of nine tools](https://arxiv.org/html/2307.00714) traced misses to faulty patterns and incomplete rules.

- Records are written when a task is accepted, when its session ID is known, and when it ends.
- If a write fails, the person is warned and work continues.
- Open records are kept, plus the latest 200 finished ones.
- A record is history. It never causes work to be sent again.

## Live updates

Agents keep running while the service is replaced. `unknown` alone would be wrong here, because it would hide work that is still going on.

1. **Refuse by default** while any task is unfinished. The automatic upgrade of an old service gets the same refusal.
2. **Show the person what is affected:** running agents, queued prompts, open approvals and shared folders. Only a person can continue.
3. **Pause sending** and finish any prompt already being written.
4. **Pass the live records** over the existing private handoff connection: agents, turns, tasks, queued text, approvals, writers and paste mode. Queued text is never written to disk for this.
5. **Take over the panes first,** then retire credentials for panes that are gone.
6. **Resume sending** only after the new service confirms. If anything fails, the old service carries on and the new one sends nothing.

| Risk | How it is handled |
| --- | --- |
| Work continues | The task stays running, tied to the same process and credential |
| A report is lost during the swap | The usual idle rule applies. The task never becomes `done` by guesswork |
| Work is sent twice | Only one service may send. A prompt that may have been sent is never sent again |
| Two writers | Writer places move with the tasks |
| An approval is open | Its protection moves too |

**The first update is different.** Older builds cannot pass these records. Their surviving agents show as `unknown, still running`. They keep their writer place, and Seyal sends them nothing until a person confirms.

## Restarts

| Event | Agents | Tasks |
| --- | --- | --- |
| Window closes | Keep running | Unchanged |
| Live update | Keep running | Stay tracked |
| Service restart or crash | Expected to end with their terminals | `unknown`, with resume offered if the session ID is known |

After a restart, repeating a task takes an explicit choice. The prompt shows the folder and warns that earlier changes may already be there.

## Session identity

Seyal prefers an ID it chose at launch. Otherwise a hook may supply one, only when all three hold:

1. The report comes from that pane’s own credential.
2. The reported agent kind matches the pane.
3. A prompt Seyal sent is waiting there.

A later, different ID starts a new session record. It never replaces the old one silently. An ID helps a person resume work and grants no access.

## Adding an agent

Each agent is a data profile: how to start and resume it, which hook events mean what, and what has been proven. It needs new Core code only if it uses a new kind of integration.

| Level | What works |
| --- | --- |
| Launch only | Open, type and read the screen. A person answers every prompt |
| Tracked | Turns are matched and settled from hooks |
| Full | Replies, plain questions and session resume are also proven |

A level is given only after a recorded live session passes. Vendor documentation alone is not enough. An unlisted agent still works at launch-only level, and there is no limit on how many can be added.

## Code changes

| Area | Change |
| --- | --- |
| New `agents/turns` module | The reducer, with no input or output of its own |
| `agents_api.rs`, `agent.rs` | Call the reducer. Remove the old submission and turn fields |
| `agents_api/blocked_input.rs` | One approval check for every typing route, with no expiry |
| `pane_env.rs` | Check the agent kind on state reports, not only on transcripts |
| `hooks/` | Fingerprint the prompt before shortening it. Map Codex’s reply |
| `agents/handover.rs`, `agents/orch.rs` | Unique task IDs, outcomes, writer choice, withdrawal, and clearing old finished tasks |
| `work/` | A task receipt and the text setting |
| `persistence/live.rs`, `daemon.rs` | Pass live records and paste mode. Keep credentials until panes are taken over |

Existing action names stay. New fields are optional, except the `shared_writer` refusal, which changes default behaviour.

## Build order

1. **Record** real Claude and Codex sessions: pasted, long, queued, interrupted, awaiting approval and self-continuing.
2. **Fix the safety faults:** approvals, credentials, paste mode and task IDs. These do not depend on the reducer.
3. **Build the reducer** beside the current code and compare the two on the recordings.
4. **Switch over** and remove the old state.
5. **Finish the task path:** outcomes, notices, writer choice, withdrawal, records and live update.
6. **Prove it live** with a lead and two workers, ten times.

## The beta is ready when

- [ ] A late or foreign report never ends the wrong turn
- [ ] No agent can type into a possible approval by any route, even hours later
- [ ] Passing time alone never changes an outcome
- [ ] A queued task can be withdrawn, and a withdrawn prompt is never sent
- [ ] A second writer is refused until someone chooses
- [ ] With default settings, no request text appears in `work.json`
- [ ] After a live update, a running child still reports, and its result reaches the lead once
- [ ] A live update that fails at any step leaves the old service working, with nothing sent twice
- [ ] A made-up agent works through a profile alone
- [ ] 100 agents and 1,000 tasks run without refusing the 257th task

## Safe to defer

- Automatic ordering between tasks. The lead can wait, then send.
- Cancelling a whole tree at once. The lead can cancel each child.
- New running limits, a full run log, background agents over ACP, and remote agents.

## Still unproven

- Everything in the proposal comes from reading code at `b17bdb7` and vendor documentation. No real agent was run. The faults were reproduced with stand-in agents (see [Known faults](#known-faults-and-their-tests)); several were then fixed on main by #612. The recorder exists but no live recording has been made.
- Whether Escape declines an approval in every supported agent.
- How often self-continuing agents settle early.

This file replaces earlier plans for the same work.

## Checked against the code

Read at `b17bdb7` by an independent reviewer, then exercised by tests where noted. Paths are under `crates/seyal-core/src/`. Main was merged after #612 (core + six packs refactor); every statement below was re-read against the merged code, and those that changed are marked "(as of b17bdb7; changed by #612)" with the current state. The proposal above is unchanged.

### Faults and approval claims

| Claim | Verdict from reading | Evidence |
| --- | --- | --- |
| A live update cuts agents off | Confirmed (still true after #612; the call moved to `runtime/mod.rs:630`, line numbers below are as of `b17bdb7`) | `runtime/mod.rs:587` calls `drop_stale_pane_tokens()` while `sessions` is still empty, before `daemon::run` adopts panes (`persistence/live.rs`). Every pane token is removed and saved. No env file is deleted; the agent keeps the old `SEYAL_PANE_TOKEN`, and its `core.auth` gets `auth_failed: unknown token` (`security/token.rs`), so `seyalctl` exits 4 (`seyalctl.rs:618-623`). A connection that presents no token still gets a pane-limited caller (`server.rs:491-500`), so only a presented token fails. |
| Multi-line prompts after a live update | Fixed | `session::Snapshot` captures bracketed-paste state with the screen generation, and `persistence/live.rs` reapplies DECSET 2004 after replay when it was enabled. `agent_faults_live::f_b_multi_line_prompts_stay_bracketed_after_a_live_update` checks enabled and disabled panes across the real daemon handoff. The other input modes and the program's own colours follow the same way (#667, #720); scrollback remains outside the handoff contract. |
| Task IDs repeat | Confirmed at `b17bdb7`; **fixed on main by #612** | (as of b17bdb7) `next_task` was in memory only. Now tasks persist in `runs/tasks.jsonl` and `restore_tasks` raises `next_task` past every stored id before any id is issued (`agents/task_store.rs:149-212`, `:162`; called at `runtime/mod.rs:626`). |
| An old agent's result can name a new task | Narrower than written; reader side fixed by #612 | `agent.result` needs the caller's agent name and current session to match the task's child, so a different agent is refused. With ids no longer reused, an old `t1` names the original task (restored as `orphaned`), never a new one. |
| An agent can type into an approval seen only on screen | Confirmed at `b17bdb7`; **fixed on main by #612** | (as of b17bdb7) a screen-only block was `WaitKind::Input`. Now it takes the kind its rule declares, and a rule that declares none is `approval` (`agent.rs:441-462`, `screen_wait.unwrap_or(WaitKind::Approval)`), which `approval_pending` refuses on every route (`agents_api/blocked_input.rs:71-83`). Still low confidence, observed. |
| Another caller can relabel an approval as a question | Confirmed at `b17bdb7`; **fixed on main by #612** | (as of b17bdb7) `agent.report` took any state from any `control` caller. Now a state is accepted only from the agent's own token or pane, or a person at the window; any other caller is refused `denied`, `seq` 0 included (`agents_api.rs:907-919`, FXR-06; `runtime/specs/tools.rs:38`). |
| Protection ends after 15 minutes | Display freshness still expires; managed input safety fixed on this candidate | `agent.wait_max_secs` still bounds the displayed hook report. A per-occupant approval guard survives expiry and unrelated reports. The displayed state can be `unknown` while the actionable lifecycle remains `blocked`. Direct managed raw input, `agent.prompt`, `agent.interrupt` and `agent.cancel` stay refused until fresh PTY output for the same submission shows post-grace work or the agent returns to its shell. A direct return to idle also needs a fresh terminal report for the same submission and live evidence that the recognized dialog disappeared. A failed or changing sample does not clear the guard. `reserve_report_completion` and submission settlement also wait for clearance. The task-internal cancellation/deadline path remains outside this slice. |

The approval check (`runtime/call.rs:125`, as of b17bdb7 `:230`) covers `session.send_text`, `type_text`, `insert_path`, `paste`, `paste_image`, `send_key`, `mouse`, `wheel`, `click_cursor`, `run`, `buffer.paste`, `tape.run`, `agent.keys` and `pane.broadcast_text`. It exempts the embedding app and a tokenless full-scope caller outside a pane. Other routes have their own gates: `agent.prompt` and `review.send` refuse any blocked agent; handovers, delegations, queued replies and mail wake need lifecycle `idle`; `agent.answer` needs the prompt fingerprint. This candidate adds the sticky approval guard to direct `agent.prompt`, `agent.interrupt` and `agent.cancel` calls after display expiry. The task-internal cancellation/deadline path remains unqualified and is not covered by this slice.

### Statements that are wrong or not true today

1. **Quiet notice "moves from 10 to 15 minutes".** No quiet notice exists. The only related 10 minutes is the delivery wait: (as of b17bdb7) `DEFAULT_DELIVERY_SECS = 600` in `agents/handover.rs:34`; (changed by #612) the constant is now `TASK_WAIT_SECS = 600` (`agents/task.rs:33`), carried per task as `delivery_secs`. After it an undelivered task is marked `undelivered`. The 15-minute default is a new value, not a change.
2. **"Today another caller could also relabel…"** is correct, but "one approval check in Core" is not today's state: the check exists (`runtime/call.rs:125` after #612) and covers only the first group of routes above.
3. **`privacy.delete` "covers these records too".** (as of b17bdb7) It deleted fixed categories (`runtime/state.rs:206-208`) and none held task receipts. (changed by #612, but not in a way that helps) Delegation tasks are now persisted in `runs/tasks.jsonl` (`agents/task_store.rs:27-31`). The `tasks` category (`runtime/specs/tools.rs:206-208`) belongs to the review pack's work records (`packs/review.rs:255-258`) and no code path removes `runs/tasks.jsonl`, so `privacy.delete` does not cover persisted delegation tasks: a new or extended category is still needed, and is now more pressing. The proposal's receipts and outcomes are still targets.
4. **"Each task gets one receipt in the existing `work.json`".** (as of b17bdb7) Delegation tasks were not in `work.json`; they lived in `agents::Inner`. (changed by #612) They are now appended to `runs/tasks.jsonl` (`agents/task_store.rs:27-80`, compacted by `compact_tasks`), still not in `work.json`, which holds a different kind of task (`work/tasks.rs`), so the names still collide.
5. **"Latest 200 finished" and "500 characters".** Neither exists. Today: 8 KiB of task text, a 120-character summary (`agents/task.rs:488`), and `MAX_TASKS = 256` (`agents/orch.rs:22`). (as of b17bdb7) Nothing removed finished tasks, so the 257th task was refused `busy`. (changed by #612) A full table first forgets the oldest ended tasks, never live ones (`agents/task_table.rs:~52-100`, called from `task_limits.rs:51-52`, `handover.rs:98`, `orch.rs:106`); `busy: too many live tasks` now means 256 unfinished ones. The task file keeps at most 128 ended records after compaction (`task_store.rs:132`). The "200 / 500" numbers are still not implemented.
6. **"Refuse by default while any task is unfinished."** Still true after #612: `handoff.live` refuses for running jobs, Kubernetes panes and saved-host SSH panes only (`persistence/live.rs:234,253,286`), plus whatever a pack reports through `handoff_blockers` (`live.rs:294`); the teamwork pack reports none and says a task in flight needs no block because its record is on disk (`packs/teamwork.rs:173-176`).
7. **"Fingerprint the prompt before shortening".** No prompt fingerprint exists for task text (the fingerprints in `blocked_input.rs` and `state_evidence.rs` are of dialogs and screens). Hook text fields are cut to 8 KiB (`hooks.rs:146,155`).
8. **Outcomes, `shared_writer`, `access`, `mixed_changes`, withdrawal.** Targets, not current behaviour. Today's outcomes include `done`, `blocked`, `undelivered` and `orphaned` (restored in-flight tasks read `orphaned`, `agents/task_store.rs:163-164`); the status list is in `agents/task.rs:~15-30`, and #612 added more states (`waiting`, `reserving`, `needs_attention`, `cancel_requested`).
9. **"Cancelling sends Escape".** True for `agent.cancel` (Ctrl-C when `hard`), except for an adapter that negotiated `cancel`.
10. **"Escape declines an approval".** Not verifiable from the repository. The shared rules (`agents/manifest/`, key lists in `agents/manifest.rs:51`) list Escape as the deny key for some dialogs, `n` plus Enter for y/n prompts and no keys for others. Claude's trust-folder rule deliberately has no approve keys. The recording scenarios answer this per agent; no live run has been done.
11. **Claude paste marker lines.** No handling exists locally and the vendor behaviour cannot be checked here.
12. **Codex hook identity (found in the first live recording).** The architecture requires that a report comes from the pane's own credential. Codex runs hooks from a shared `codex app-server` that keeps the environment (`SEYAL_PANE`, `SEYAL_PANE_TOKEN`, `SEYAL_SESSION`) of the pane that started it, so a Codex hook can report as a different pane, or, with no `SEYAL_CLI`, not at all (the installed command then silently does nothing). Session-identity rule 1 cannot hold for Codex hooks as installed today. See [agent recording](agent-recording.md#what-the-first-live-run-showed).
13. **`agent.start` ignores `cwd`** on a fresh isolated service: the agent started in the home directory (observed with a stand-in; other placements were not tested). Reported as an issue.
14. A stale comment at `persistence/handoff.rs:1-5` (the file moved under `persistence/`) says live handoff is "NOT implemented"; the code is implemented (`persistence/live.rs`). Still present after #612. That is a code comment, not a doc error.

Correct as written: the names `Agent`, `TurnRecord`, `Task`, `agent.result`, `agent.await`, `agent.blocked`, `agent.answer`; the await default of 60 seconds and maximum of 10 minutes; task IDs printed in every handover.

### Known faults and their tests

Each fault below was reproduced against `b17bdb7` with a stand-in agent. The tests assert the behaviour the proposal wants. While a fault exists the assertion is wrapped in `known_fault(id, reason, ...)`: it fails, the failure is printed as `SEYAL-KNOWN-FAULT <id>`, and the test passes so CI stays green. When a fix makes the assertion pass, the test fails with "known fault <id> now passes" until the wrapper is removed. Preconditions (the agent really is waiting, the token really worked before the update) sit outside the wrapper, so a setup error cannot hide as a known fault. Stand-ins prove nothing about a real CLI.

Main was merged after #612 and these strict markers caught the change: F-C1, F-C2, F-D1, F-D2 and F-D3a started failing with "now passes" (or a changed precondition), each was re-checked against the new code, and the wrapper was removed. Those tests stay as plain guards with a "FIXED by #612" note. F-A remains wrapped. F-D3b's wrapper was removed after its expiry, unrelated-report and positive-clearance regression passed on this candidate; the visible wait still expires, while the per-occupant guard keeps managed input blocked. F-B's wrapper was removed after its real-daemon regression passed on candidate `48cb919b`; this transfers bracketed-paste mode when the outgoing service supports it, while agent-record identity loss remains open. F-D3a is fixed only because a visible dialog now reads as an approval, not because expiry became evidence-based.

| ID | Fault | Verdict | Test |
| --- | --- | --- | --- |
| F-A | A live update drops pane credentials: `core.auth` with the surviving pane's token returns `auth_failed: unknown token` after `handoff.live`, though the pid and screen survive | Confirmed; live handoff does not carry agent identity and the committed successor retires adopted pane credentials | `tests/agent_faults_live.rs` `f_a_live_update_keeps_a_surviving_agents_pane_credential` (known fault) |
| F-A2 | If the successor fails after adoption, the old service stops honouring the token | **Disproved**: the old service keeps its in-memory tokens | same file, `f_a2_a_failed_handoff_leaves_the_old_service_honouring_the_pane_token` (plain guard) |
| F-B | A multi-line prompt after a live update is not bracketed (`n1\nn2\nn3` arrives bare, `session.paste` reports `bracketed: false`); before the update it is `^[[200~…^[[201~`. The agent record is also lost, so the pane re-registers under a new name | Bracketed-paste behavior fixed on candidate `48cb919b`; mode is supplied by the outgoing service. Agent-record identity remains open. | `f_b_multi_line_prompts_stay_bracketed_after_a_live_update` (plain regression, checks enabled and disabled panes across real daemon handoff) |
| F-C1 | After `seyald --stop --restart` a new handover is `t1` again | Confirmed at `b17bdb7`; **fixed on main by #612** (`agents/task_store.rs:149-212`, `runtime/mod.rs:626`): the new task gets a fresh id | `f_c1_a_task_id_that_was_issued_is_not_issued_again_after_a_restart` (now a guard) |
| F-C1-reader | A lead holding the old `t1` read the NEW task | Confirmed at `b17bdb7`; **fixed on main by #612**: the old id names the original task, restored as `orphaned` | same test (guard: the old id may be not-found or the original, never the new task) |
| F-C1 stale result | An old receiver's token reporting `agent.result` on the new `t1` | **Not reproduced**: refused `bad_token` (the restart kills the old receiver and its token) | same test (plain guard) |
| F-C2, F-C2-reader | After a live update the new task was `t1` again and the old ID answered for it | Confirmed at `b17bdb7`; **fixed on main by #612**: tasks are read back by the successor, the new id differs, and the old id names the original (`orphaned`). Agent records are still not carried across (`agent.get` says no agent); that is F-B's second half | `f_c2_a_task_id_that_was_issued_is_not_issued_again_after_a_live_update` (now a guard) |
| F-D1 | An approval seen only on screen was `input`, low confidence, and an agent caller could type into it | Confirmed at `b17bdb7`; **fixed on main by #612** (`agent.rs:441-462`, `agents_api/blocked_input.rs:71-83`): a screen-only dialog is an observed `approval` and every route refuses | `src/agents_api/blocked_input_faults_tests.rs` `f_d1_screen_only_dialog_refuses_agent_typing` (now a guard) |
| F-D2 | An `mcp`-profile caller relabelled a hook-reported approval as a plain question with `agent.report`, or reported `working`, then typed into the dialog | Confirmed at `b17bdb7`; **fixed on main by #612** (`agents_api.rs:907-919`): refused `denied` | `f_d2_a_foreign_report_cannot_relabel_an_approval_as_a_question`, `f_d2_a_foreign_working_report_cannot_unlock_an_approval` (now guards) |
| F-D3a | After 901 s, with the dialog still on screen, the protection was gone | Confirmed at `b17bdb7`; **fixed on main by #612** for a visible dialog (it reads as observed `approval`, `agent.rs:460`). The report's own expiry is unchanged (`agent.rs:287-300`) | `f_d3_an_old_approval_with_the_dialog_still_up_stays_protected` (now a guard) |
| F-D3b | After 901 s with nothing recognisable on screen, no wait is left (`unknown`) and typing is accepted and reaches the pane | Managed input fix on this candidate; report freshness and visible lifecycle remain unchanged | `f_d3_an_old_approval_the_screen_does_not_show_stays_protected` (plain regression: unrelated Idle report, prompt and direct interrupt/cancel refusal, target-pane proof, then same-occupant positive clearance) |

Baselines that pass today and must keep passing: a hook-reported approval is refused on every checked route for both an `mcp` and an `input`-only caller; a hook-reported plain question is accepted. A regression checks that a managed direct interrupt does not send Escape into a pane with a pending approval; this does not decide what Escape means to a real agent or qualify task-internal deadline/cancel behavior.

Observations: in the F-D1 probe `agent.keys` returned `human_active`, which is its own gate and not the approval check; `session.mouse` and `tape.run` are accepted too once given valid parameters. The fault assertions therefore require that no route accepts input and that the marker never reaches the pane, not that one refusal code appears. The remaining live-update fixes are linked: carrying credentials across a live update (F-A) is not enough, because agent records are not carried either (still open after the bracketed-paste portion of F-B was fixed).

These tests live in `make test-full`-style binaries (`tests/agent_faults_live.rs`, `-p seyal-core --test agent_faults_live`) and in the library tests (`blocked_input_faults_tests`, which PR CI runs). Replay of recordings: `tests/agent_replay.rs`.

