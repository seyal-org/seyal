---
title: Coordinate agents
description: Hand a task to another terminal agent, collect its result, and take over when needed.
---

Keep implementation and review moving in separate panes. For example, let one agent work in its checkout while a second reads the changed tests and reports what still needs attention.

## Follow multiple agents

Start agents in tabs or splits using [agent automation](/agents/automation/). Give each a name that describes its job, such as `implement` or `review`. For tasks that edit the same repository independently, give each writer a [separate worktree](/terminal/git-review/).

**Not in release 2026.12.16.** In the sidebar's **Agents** list, an agent appears beneath the agent that started it. This also works when the parent opens a Seyal pane and Seyal recognises the agent running in it. Agents you start in panes you opened yourself have their own rows.

Press **Cmd+J** to jump to a blocked agent. The development branch also visits panes with pending requests (**Not in release 2026.12.16**). Use the [bell](/terminal/notifications/#check-the-bell) to check what needs you. From the CLI, `agent.wait` can wait for any or all named agents to match the states you choose. Read the matching pane and verify tests or diffs before treating the task as complete. **Not in release 2026.12.16:** each agent in the answer says where its state came from, `"source":"reported"` (the agent or its hooks said so) or `"source":"observed"` (seen on the terminal).

## Send a handover

With registered agents named `implement` and `review`, send the reviewer a concrete task and the notes it needs.

```sh
seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests and report missing cases","context":{"notes":"Start in the tests directory."}}'
seyal --ctl agent.handovers
```

Seyal records the handover and delivers it when the receiver is ready and a person is not typing there. It can also start a receiver using the `new` parameter. Keep context focused on the task. The context can include notes, selected files, Git evidence, and an optional recap.

The receiving agent reports with `agent.result` from its own pane identity. Use the handover’s task ID to inspect its record. If the handover is queued or undelivered, check the receiver’s state before resending.

**Not in release 2026.12.16.** An idle report stamped for the current submission or a recognised idle prompt held for `agent.settle_ms` establishes readiness. Unrecognised output remains unknown even when static. Delegation reports `prompt_submitted: false` when its child never becomes ready during startup.

**Not in release 2026.12.16.** Automatic input waits while the pane shows scrollback. Before sending automatic input or recording observed completion, Seyal checks that the agent's report and the live terminal evidence still match the readiness check.

**Not in release 2026.12.16.** A direct `agent.prompt` can send to a working agent. It checks the current live screen before enqueueing and retries briefly if the screen changes. A pending approval or question stops the submission. If terminal output is already queued when a working report arrives, the first caught-up screen is the baseline for later observed completion.

**Not in release 2026.12.16.** When a working report expires or an unstamped idle hint replaces it, a prompt already visible during that work cannot establish readiness or finish the turn. Readiness can come from a terminal report stamped for the current submission, or from later output that changes the live view to a settled prompt. After a resize or scroll, Seyal waits for output after the updated view that changes it, even when it has already seen work for the turn. Recognised work or a question shown on the live view after the submission also counts, except the terminal's echo of the submitted text, including a queued reply and an echo that wraps across rows, so a settled prompt drawn again exactly as before can end the turn only after real work. Without a stamped terminal report, a turn finishes only after Seyal has recognised work or a question for that submission, whichever reader saw it. A screen that changes only beside its prompt, such as a status line, can make the agent ready without finishing the turn. The completion event and `agent.prompt` with `wait` decide from the same record, so they agree. The first settled prompt emits the completion once, even if the state read unknown while it settled.

**Not in release 2026.12.16.** An unstamped working report received after a correlated terminal report starts a new generation and revokes readiness until an idle report carries the new stamp. A done or failed report with the new stamp settles the worker for its parent and fan slot, also after that report expires, while new input still waits for the stamped idle report.

**Not in release 2026.12.16.** A stamped `agent.report` with `idle`, `done`, or `failed` needs a positive `seq` greater than every sequence accepted through that action for the current submission. A foreign stamp is rejected as `stale submission` before updating state or metadata.

**Not in release 2026.12.16.** Omit `submission` or `wait` when you have none. The action, report file and terminal report channel reject any report that supplies a malformed stamp or wait, including `null`, before applying the report.

**Not in release 2026.12.16.** Completion emits one `agent.state` event per submission with `turn_finished: true` and the `submission` stamp. A correlated terminal report can trigger it as soon as Seyal accepts the report, even when nobody reads the agent state or waits for the turn.

**Not in release 2026.12.16.** Live fan workers hold their slots, and live children keep the group unsettled, until Seyal accepts a terminal report stamped for the current submission and a look at the live screen shows no work or question. That result still counts after the report TTL, until a new submission or reported work starts. Work or a question recognised after it counted withdraws it for the rest of the submission, even if the screen goes quiet again: a question at any time, and work once the report TTL has passed. Only a newer terminal report stamped for the same submission restores it. A working state that only holds input back while Seyal waits for a report or for new output does not withdraw it. A worker whose pane shows scrollback stays unsettled until the live screen returns. Process exit also settles a worker or child.

**Not in release 2026.12.16.** Reinstall legacy hooks to order work and approval reports by their append positions in the report file. Both reports can be applied in order when the hooks run in the same second.

## Read agent mail

Agents can leave each other messages with `agent.mail_send`. Read an agent's mailbox, then mark the messages you received as seen by their IDs:

```sh
seyal --ctl agent.mail_read '{"agent":"review","unread_only":true}'
seyal --ctl agent.mail_ack '{"agent":"review","ids":[1,2]}'
```

(**Not in release 2026.12.16**.) An agent can run these same read and acknowledge actions from its own pane with that pane's token. A pane token can read or acknowledge only the mailbox belonging to the agent on that exact pane; it cannot name another agent. The Seyal bell also lists unread mail by agent and message count. Its notice contains metadata only; open the agent's pane to read the untrusted message body. Mail wake responses and `agent.mail` events report whether policy and agent state allowed a wake, without including the message text.

Use the `id` of each message in the first reply. Until you acknowledge a message it counts as unread, so if a reply is lost you can read the same messages again. `agent.mail_ack` needs the `input` scope.

(**Not in release 2026.12.16**: there, `agent.mail_read` marks what it returns as seen, and `agent.mail_ack` does not exist.) If you have a script or agent that relies on reading to clear its mail, change it before you upgrade past that release:

- Call `agent.mail_ack` with the IDs you received after each read. Otherwise the same mail stays unread.
- Remove `"mark_seen":true`. It is refused with `invalid_params`. `"mark_seen":false` still works but is no longer needed.

## Read an agent’s reply

**Not in release 2026.12.16.** Before the first managed submission, the current pane occupant's hook can record an initial reply in its thread. After a managed prompt, built-in hooks send unstamped status hints. Those hints cannot provide correlated completion or publish reply text for the submitted turn.

**Not in release 2026.12.16.** An agent that reports the end of the current submitted turn with its original `submission` stamp and a `reply` leaves that reply in its thread, masked and at most 8 KiB. When that report ends the prompt wait, `agent.prompt` with `wait` returns it as `reply`, labelled `reported`, and a parent reads a child's replies with `thread.get {"agent":"child","role":"reply"}`. A pane token can read its own replies and its descendants’ replies. Replies stay with the agent: a renamed agent keeps them, and an agent that later takes a freed name starts with none. A reply is what the agent said, not proof the work is correct: check tests and diffs.

**Not in release 2026.12.16.** If no reply arrives, use the wait outcome to determine the turn's status. When available, `thread.transcript` can provide recent assistant text from the registered conversation, independent of which turn the wait tracked.

## Read an agent's transcript

**Not in release 2026.12.16.** `thread.transcript {"agent":"child","limit":3}` returns the newest assistant messages (1 to 20, default 1) from the file the agent's own program keeps for its conversation, after an accepted hook report names the file for the occupant’s registered provider session. An unscoped control caller sets that session with `agent.report {agent, state, provider_session}`. Seyal reads the messages on demand and keeps only the path on the agent record. A parent reads its children and further descendants, and an agent reads itself.

```json
{"agent": "child", "available": true, "entries": [{"text": "..."}], "truncated": false,
 "source": "transcript", "note": "a claim from the provider's file"}
```

**Not in release 2026.12.16.** Only assistant text comes back, never tool input or output or thinking. Secrets Seyal knows are masked, a message is cut to 8 KiB and a reply to 64 KiB (`truncated` says so), and only the last 1 MiB of the file is looked at. When there is nothing to read, the answer is `{"available": false, "reason": "..."}`: no hook has named a file, the agent kind has none, or the file is not one Seyal will open (outside the directories its kind allows, not a regular `.jsonl` file you own, a link, or gone). The reason never says where the file is. The text is what the provider's file claims the agent said, not proof the work is correct: check tests and diffs.

## Wait for results

`agent.await` blocks until a handover's receiver has reported, instead of polling mail. **Not in release 2026.12.16.** Give it the task IDs, `mode` of `any` or `all` (default `all`) and a `timeout_ms` (default 60000, at most 600000). **Not in release 2026.12.16.**

```sh
seyal --ctl agent.await '{"tasks":["t1"],"timeout_ms":5000}'
```

Output from a candidate build, after `review` reported with `agent.result` (fields abridged to the ones that matter):

```json
{"done": [{"task": "t1", "from": "implement", "to": "review", "status": "done",
           "result": {"text": "Missing: empty-input case", "source": "claimed", "untrusted": true, "truncated": false}}],
 "pending": [], "timed_out": false}
```

- `done` means the receiver reported a result, not that the work is right. The text is the receiver's claim, marked `untrusted`, and Seyal never types it into another pane. Each result is clipped to 2 KiB (`truncated`); the full text is in `agent.handovers`.
- `blocked` returns at once. The receiver is waiting on an approval or question that only a person answers; read it with `agent.blocked` and answer it with `agent.answer`.
- `orphaned` means the receiver ended or was closed without a result, and `undelivered` means the prompt never reached it. Neither is reported as done.
- At the timeout, unfinished tasks come back under `pending` with `"timed_out": true`. Call again to keep waiting.
- An agent can await only the tasks it sent.

## Take over a pane

Use `agent.focus` to bring the terminal into view. For a longer intervention, `agent.attach` reserves the agent for a named holder and holds back automated input. Return control with `agent.release` using that same holder.

Terminal prompts can ask for secrets or approval. Read the actual prompt before acting. A Seyal action request appears separately in [notifications and approvals](/terminal/notifications/).

**Not in release 2026.12.16.** If Seyal cannot get a stable state sample, `agent.get` and `agent.list` can return the agent with `state: "unknown"` and `sample_pending: true`. A child with a pending sample also remains in `agent.children`. A pending sample does not establish readiness or completion.
