---
title: Coordinate agents
description: Hand a task to another terminal agent, collect its result, and take over when needed.
---

Keep implementation and review moving in separate panes. For example, let one agent work in its checkout while a second reads the changed tests and reports what still needs attention.

A PTY agent profile can set `input.paste_submit_delay_ms` from 0 to 250. This gives the agent time to process a paste before Seyal sends Enter. The Gemini profile uses 75 ms. If a delivered prompt remains in the agent’s input and no work starts, Seyal marks the handover as needing attention.

## What you can do today

Coordination runs on your machine. It is part of the Teamwork [pack](/configure/packs/), which is on by default.

| Task | Where to read |
| --- | --- |
| Give work to an agent in a visible pane, or start a new one | [Giving tasks to agents](/agents/#giving-tasks-to-agents) |
| Start a headless worker over ACP, from a profile with an adapter | [Delegate to a headless worker](#delegate-to-a-headless-worker) |
| Keep two writers out of the same folder, or give each a worktree | [Follow multiple agents](#follow-multiple-agents) |
| Hold a task until others finish, and check the result with a command | [Giving tasks to agents](/agents/#giving-tasks-to-agents) and [verification checks](#verification-checks) |
| Answer a worker's approval prompt, or grant a narrow rule for a limited time | [Approval prompts](/agents/#approval-prompts-of-the-agents-it-started) |
| Wait for results and read a worker's reply | [Wait for results](#wait-for-results) and [read an agent's reply](#read-an-agents-reply) |
| Review a run's history, and its Git changes if you turn that on | [Inspect a run](#inspect-a-run-after-its-pane-closes) |
| Run one prompt as separate attempts in separate worktrees | `fan.start`, `fan.status`, `fan.compare`, `fan.verify`, `fan.select`. Choosing an attempt merges and deletes nothing. |

### What has been checked

The live checks were local trials on development builds before this release. They do not qualify every provider version or configuration.

- **Tried on macOS:** Claude Code and Codex leads giving tasks to Claude Code and Codex workers in terminal panes, in separate worktrees. OpenCode in a terminal pane. Codex and OpenCode workers over ACP. See the [recorded evidence](https://github.com/seyal-org/seyal/blob/main/docs/design/agent-recording.md).
- **Takeover into a terminal:** tried only with the continuation command used in those trials.
- **Not checked live:** IBM Bob Shell. The other agents with a built-in launch command have no recorded delegation trial, and neither do parallel attempts (`fan.*`).
- **Verification commands:** they need the macOS write fence. On Linux the command does not run and the result is inconclusive.
- **Scale:** large numbers of workers were tested with stand-in programs. Real provider sessions at that scale are not qualified.
- **Accessibility:** the run panel has not been tested with a screen reader.

Check the [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) for verified handovers and approval menus. When a profile uses terminal styling to identify a choice, Seyal offers an approval key only while the one-time option is highlighted. On Droid’s high-impact command menu, Escape can cancel any recognized selection. Seyal rechecks the foreground process and prompt before it queues approval keys. If the prompt or process changes, read the current prompt before answering again. (**Not in release 1.0.0**)

**Not in release 1.0.0.** A verified idle composer can still show a background wait while the provider lists running work in its status row. Screen-inferred background waits have no task count. A narrow pane can shorten the footer or show a running-task row in its place. Codex remains idle at its empty composer when its keyboard hint changes with the pane width.

## Follow multiple agents

Start agents in tabs or splits using [agent automation](/agents/automation/). Give each a name that describes its job, such as `implement` or `review`. For tasks that edit the same repository independently, give each writer a [separate worktree](/terminal/git-review/).

**Not in release 1.0.0.** You can split and arrange panes below the tool limits. This also applies to commands you type with your pane token in a pane opened by a person, while Seyal has no registered or observed agent in that pane. A shell opened by a tool counts as the tool's, so commands using that shell's pane token follow the tool size limits even when you type them yourself. The token keeps its usual permissions and spawn limits.

**Not in release 1.0.0.** After a window or attached terminal reports a tab’s size, a tool, including a registered or observed agent using a pane token, needs at least 50 columns and 10 lines for a pane it creates, moves into that tab, or makes smaller. Until a client reports, Seyal uses normal placement, including on a headless service and after a service restart. A default or explicitly requested startup grid is only for the new terminal. The last client report still applies after that client disconnects. Only a person can change or reset `agents.min_pane_columns` and `agents.min_pane_lines`. Automatic agent placement tries the direction chosen by `agents.auto_scheme` and then the other axis if it needs more room. With a client report, the default chooses the pane’s physically longer side. Set the scheme to `tab` to follow the tab's insertion scheme. If the requested placement has too little room, the agent runs without its own pane and still appears in `agent.list` and the sidebar. You can show it later with `agent.show` or from the Agents list; see [agents of one request](/terminal/layout/#agents-of-one-request). It starts in the same directory the split would have used, including when `mux.cwd_inherit` takes the directory from the source pane. Closing, terminating, or detaching a pane can go ahead even if the resulting layout has a smaller pane.

**Not in release 1.0.0.** For a tool request, the `placement` result has a `reason`, a `needed` grid, an `available` grid or `null`, and a `placed` object. Grids use integer `columns` and `lines`. With `reason: "minimum_size"`, `placed.kind` is `headless` for an agent that started and `unplaced` for a direct layout request that made no edit. With `reason: "size_unknown"`, placement went ahead without a size report and `available` is `null`. On successful placement, `placed.kind` is `pane` with its `pane` ID, or `layout` with a `tab` ID. When both automatic split directions are too small, `available` describes the first attempt. If `seyalctl run` cannot open a pane, it prints the needed and available grid sizes and exits with a nonzero status, including when you pass `--wait` or `--json`. A refused `plugin.pane` returns `placement` without an `opened` pane.

**Not in release 1.0.0.** If a Kubernetes pane or a `host.install_key` pane approved through `approval.run` cannot fit, the result gives the needed and available grids and returns `spent: false`. After a client reports enough room, retry the same action with the same approval and nonce before it expires.

`agent.task` reserves write access before it starts or queues work. Tasks without an access setting count as writers. Use `"access":"read"` for work that only inspects files. One child can share the lead agent's folder; when a second writer would use the same owning folder, the call returns `shared_writer`. Retry with `"access":"read"` for a reader, `"worktree":true` for an isolated Git worktree, or `"share":true` when both writers must use the same folder. Explicit sharing reports `mixed_changes` because concurrent edits may be combined. For Git folders, ownership resolves to the canonical repository root, so a subfolder or symlink alias does not create a separate writer slot.

In the sidebar's **Agents** list, an agent appears beneath the agent that started it. This also works when the parent opens a Seyal pane and Seyal recognises the agent running in it. Agents you start in panes you opened yourself have their own rows.

Press **Cmd+J** to jump to a blocked agent. It also visits panes with pending requests. Use the [bell](/terminal/notifications/#check-the-bell) to check what needs you. From the CLI, `agent.wait` can wait for any or all named agents to match the states you choose. Read the matching pane and verify tests or diffs before treating the task as complete. Each agent in the answer says where its state came from, `"source":"reported"` (the agent or its hooks said so) or `"source":"observed"` (seen on the terminal).

### Move a running pane or tab

**Not in release 1.0.0.** Call `layout.move` with a `source` and a `destination`. Use `{"kind":"pane","pane":"p1"}` or `{"kind":"tab","tab":"t1"}` for the source. The destination can be any of these objects.

| Destination | JSON |
| --- | --- |
| New tab at a zero-based index | `{"kind":"new_tab","workspace":"w1","index":0}` |
| Beside a pane | `{"kind":"beside","pane":"p2","edge":"left"}` |
| Existing tab | `{"kind":"tab","tab":"t2"}` |
| New workspace | `{"kind":"new_workspace","name":"Review"}` |

The other edges are `right`, `top`, and `bottom`. Beside places the source in the target tab's tiled layout. Moving a tab into another tab carries its split tree with it. A tab that loses its last pane closes. All moved processes keep running. A tool move keeps your active workspace, active tab, and focused pane where they still exist. Pass `focus:true` to select the destination. A person's move selects its destination by default.

**Not in release 1.0.0.** The reply includes `previous` with the original workspace and tab IDs, their indices, and up to 256 original pane rectangles. If `previous.rects_truncated` is true, the receipt still restores the full layout. Pass the reply's `undo` number as `{"restore":number}` to `layout.move` to restore the preceding layout, broadcast selection, and tab Back/Forward history. The receipt is valid for the same caller and the current layout revision. It can restore panes that were already below the tool limits.

### Delegate to a headless worker

A lead in a local Seyal pane can use `agent.task` to start an [ACP worker](/agents/integrations/#use-an-acp-adapter-from-a-profile). The pane must still belong to the same lead run and have permission to start workers. A shared MCP connection alone cannot do this. Prepare a separate checkout for the worker and select a profile with a configured adapter.

For example, send these arguments from the lead. Replace the lead name, worker kind and directory with values from your workspace.

```json
{
  "from": "lead",
  "new": {
    "name": "check-imports",
    "kind": "your-profile",
    "driver": "acp",
    "cwd": "/absolute/path/to/worker-checkout"
  },
  "task": "Check for unused imports and report the file names.",
  "request_id": "check-imports-1",
  "reply": "turn"
}
```

Keep the returned task ID. Use `agent.await` for settlement and [read the exact result](#read-an-agents-reply) with `agent.reply`. If the response is lost, repeat the same arguments and request ID from the same lead. An explicit ACP request never falls back to typing into a terminal.

Give `agent.task` exactly one target. Use `to` for an existing agent, `new` to launch a worker or `thread` for the worker on a previous task. Choose a nonblank `request_id` of up to 128 bytes with no control characters. Send timeouts as nonnegative integers, `wake` and `context.recap` as booleans and `after` and `context.results` as arrays of up to 16 task IDs each. If Seyal returns `invalid_params`, correct the arguments before retrying.

**Not in release 1.0.0.** Give `agent.task` a short optional `title` such as “Check imports”. Use a verb and a thing, and keep the title to 40 characters, including spaces. Seyal accepts the task when you omit the title and uses the first few words of the assignment for the automatic label in `panel.state`. Agent rows report the label as `agent_title` and its origin as `agent_title_source`, either `manual` for a name you set or `generated` for an automatic label.

During startup, cancellation can arrive while the adapter is connecting. A `cancelled` task with delivery `not_sent` has no prompt to retry automatically. Wait for cleanup to finish before reusing the checkout. If the stop is uncertain, inspect the original worker first.

If a lead or worker closes before the result arrives, the task can become `orphaned`. Closing a terminal alone cannot prove that every process stopped writing. Seyal keeps an uncertain writer’s checkout reserved across restarts and refuses to erase the task. Inspect the checkout before continuing. Use a separate worktree for independent work. A confirmed adapter stop can release the reservation without changing an earlier failure or turning it into a success.

## Send a handover

With registered agents named `implement` and `review`, send the reviewer a concrete task and the notes it needs.

```sh
seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests and report missing cases","context":{"notes":"Start in the tests directory."}}'
seyal --ctl agent.handovers
```

Seyal records the handover and delivers it when the receiver is ready and a person is not typing there. It can also start a receiver using the `new` parameter. Keep context focused on the task. The context can include notes, selected files, Git evidence, and an optional recap.

When calling `agent.start` or starting a new receiver with `agent.handover` from a pane, give the child a different name from the agent in that pane, including a plain pane’s derived `pane-<pane id>` name. Reusing the name returns `conflict`. Omit the name to let Seyal choose an available one.

The built-in screen profiles recognize the Copilot CLI 1.0.129 and Gemini CLI 0.74.1 composers, working screens, folder trust prompts, and shell approval menus exercised on macOS with local test model endpoints. A queued handover waits for a recognized composer. Gemini needs its color composer and visible on-screen input cursor. A different layout or an unrecognized screen can leave the handover queued until its deadline.

Answer folder trust and unfamiliar permission prompts in the agent pane. On the matching shell menu, `agent.answer` can confirm the already selected one-time choice or cancel the prompt. Select the one-time choice in the pane before requesting approval when the highlight is on a different choice.

**Not in release 1.0.0.** If Copilot asks you to scroll to review a path access request, review it in the pane before confirming.

**Not in release 1.0.0.** Stock Pi never asks for tool approval. Seyal recognizes the dialog tested with the [permission example Pi ships](https://github.com/earendil-works/pi/blob/v1.12.0/packages/coding-agent/examples/extensions/permission-gate.ts). To opt in, launch Pi with `pi --extension /path/to/permission-gate.ts`. Seyal leaves installation and activation of the extension to you. While **Yes** is selected, `agent.answer` sends Enter to approve this call or Escape to deny it. When **No** is selected, answer in Pi’s pane.

An idle Claude Code pane can receive a handover while an unaccepted prompt suggestion is still visible. Your unsent text holds delivery even after you move the cursor back to the beginning. The handover shows that it is waiting on your draft.

The receiving agent reports with `agent.result` from its own pane. **Not in release 1.0.0.** The registered Seyal MCP server can report when it receives the worker’s pane identity. Codex’s default MCP registration does not forward that identity. Use the reporting command in the handover. If the terminal sandbox blocks the command, the worker can request one-time approval for it through the native approval prompt. Seyal retains up to 8 KiB of the redacted claim. A large `agent.handovers` list can shorten previews or show only task identities and status. For a row marked `truncated`, request the individual receipt with `seyal --ctl agent.handovers '{"task":"t1"}'`. Check delivery before resending work.

An accepted `agent.result` is recorded once; a repeated report is ignored. `accepted` describes the task receipt, while `notification` describes whether a separate message reached the parent. A notification failure does not undo the accepted result. For a task sent by the local owner, `agent.await` shows the result after the task settles; no parent mail is created. Without an owned state directory, results are memory-only and do not survive a restart.

A delivered handover whose turn settles without an accepted report shows **Turn ended · no report**. If Seyal can recover a reply tied to that turn, the card shows **Reply inferred**, and `agent.handovers` and `agent.await` return the text under `inferred`. Both outcomes use `child_finished_without_result` until the receiver submits its own report for that turn. A sandbox can deny the report command, so check the pane or await the task before resending work.

### Review a handoff to another folder

In the source pane, choose **Pass This Task to Another Agent…**. Seyal can fill the brief from a settled task reply tied to the agent’s current turn. The form identifies the source of the reply. If the connection to that turn is missing, the brief starts empty. Check the text before sending, including anything the agent proposes as instructions.

The brief and selected notes each carry up to 4,096 UTF-8 bytes. Enter adds a line in either field. Choose **Review Handoff** to check the full path, profile, brief and notes. Scroll with the wheel, arrow keys or Page Up and Page Down. Cancel has focus first. Use Tab to move to **Hand Off** and Enter to send. The form sends the reviewed text inline. It does not copy files into the destination or give the sender access to that folder. The new agent can make changes there within its own permissions.

A preview lasts two minutes and can be used once. Reopen the form if the source starts a new turn, the agent changes, the folder is replaced or the preview expires. Set `agents.cross_workspace` to `false` to refuse handoffs outside the sender’s recorded folders. With the setting enabled, an agent that requests a task outside its folders still needs the person’s approval. After `approval_required`, retry the exact request only once approval is granted.

## Follow a turn

An idle report stamped for the current submission or a recognised idle prompt held for `agent.settle_ms` establishes readiness. Unrecognised output remains unknown even when static. An agent that does not report its state can still read as idle too early if it shows its empty prompt and stays still for that long in the middle of a turn. Install its hooks, or raise `agent.settle_ms`. Delegation reports `prompt_submitted: false` when its child never becomes ready during startup.

Screen-based readiness uses the cursor on the live input line. A profile can also recognize an empty composer that paints its own cursor when the matching frame and styles are visible. A prompt in older output or a prompt with unsent text cannot authorize automatic input. Seyal can still show a question or work in progress while the hardware cursor is hidden.

Automatic input waits while the pane shows scrollback. Before sending automatic input or recording observed completion, Seyal checks that the agent's report and the live terminal evidence still match the readiness check. Resizing or scrolling after a confirmed turn keeps its completion record. The current screen can still read `unknown` until a live prompt is recognizable again. A follow-up waits for a fresh readiness check.

A waiting `agent.prompt` returns `outcome: "blocked"` while a permission decision is outstanding, even when a later report claims the turn is over. Inspect the prompt before responding. An unresolved approval prevents another prompt and keeps the turn unsettled.

**Not in release 1.0.0.** OpenCode’s interruption hook lets Seyal recognize a cancelled turn when its composer is available again. Copilot’s idle hook and background-shell footer can clear a pending permission report if Copilot allowed the command without showing an approval dialog.

A direct `agent.prompt` can send to a working agent. It checks the current live screen before enqueueing and retries briefly if the screen changes. A pending approval or question stops the submission. If terminal output is already queued when a working report arrives, the first caught-up screen is the baseline for later observed completion.

When a working report expires or an unstamped idle hint replaces it, a prompt already visible during that work cannot establish readiness or finish the turn. Readiness can come from a terminal report stamped for the current submission, or from later output that changes the live view to a settled prompt. After a resize or scroll, Seyal waits for output after the updated view that changes it, even when it has already seen work for the turn. Recognised work or a question shown on the live view after the submission also counts, except the terminal's echo of the submitted text, including a queued reply and an echo that wraps across rows, so a settled prompt drawn again exactly as before can end the turn only after real work. Without a stamped terminal report, a turn finishes only after Seyal has recognised work or a question for that submission, whichever reader saw it. A screen that changes only beside its prompt, such as a status line, can make the agent ready without finishing the turn. The completion event and `agent.prompt` with `wait` decide from the same record, so they agree. The first settled prompt emits the completion once, even if the state read unknown while it settled.

**Not in release 1.0.0.** Messages waiting for an agent (`agent.queue_reply`) can be read, changed and sent early. `agent.queue_messages {"agent":"NAME"}` lists them with their text and says why they wait (`working`, `asks`, `idle`, `ended`). `agent.queue_edit` changes the text of a waiting message, `agent.queue_remove` removes one (`"undo":true` takes the removal back while the agent lives), and `agent.queue_send_now` types one now the way `agent.prompt` would: it is refused while the agent asks a question, waits for an approval or has ended, and the message then stays. You see and change every waiting message; an agent or token sees the text of, and changes, only those it queued itself, and never another agent's. A waiting message is one line: line breaks are removed when it is queued, and the text is at most 4096 characters. Waiting messages are saved in `waiting.json` in the state folder (owner-only, written whole) so that a restart does not lose what you wrote. After a live update the messages wait for the same agent and are typed when it is ready. After a cold restart the agent is a new process or gone, so nothing is typed by itself: the messages come back as `unsent` (with `maybe_sent:true` when one was being typed as the service stopped), shown as **Not sent** with **Edit**, **Send Now** and **Remove** on the agent's pane when an agent of the same name runs. For an agent that is gone, a quiet notice says once that messages were not sent, and the notification centre lists each one with the agent it was written for and when, with **Copy**, **Send to Another Agent** and **Remove**. `agent.queue_messages` without `agent` lists those (and with `agent` lists one name's). Only you change unsent messages. Delivered, removed and sent text leaves the file at once; unsent text is kept for `runs.max_age_days` (30 by default), at most 256 messages. With `runs.enabled` off nothing is written, turning it off erases the file at once, and the messages end with the service. A live update is refused while a message waits for a busy agent; nothing is lost and it can go ahead once the message was sent. `privacy.delete` with `agent_tasks:true`, or `what:["layout"]`, erases the file, its copies, the unsent messages and the messages still waiting. The text is stored as you wrote it, not redacted. If the agent ends, a message that was not sent shows as `dropped` with its text, and stays until you remove it.


An unstamped working report received after a correlated terminal report starts a new generation and revokes readiness until an idle report carries the new stamp. A done or failed report with the new stamp settles the worker for its parent and fan slot, also after that report expires, while new input still waits for the stamped idle report.

A stamped `agent.report` with `idle`, `done`, or `failed` needs a positive `seq` greater than every sequence accepted through that action for the current submission. A foreign stamp is rejected as `stale submission` before updating state or metadata.

Omit `submission` or `wait` when you have none. The action, report file and terminal report channel reject any report that supplies a malformed stamp or wait, including `null`, before applying the report.

Completion emits one `agent.state` event per submission with `turn_finished: true` and the `submission` stamp. A correlated terminal report can trigger it as soon as Seyal accepts the report, even when nobody reads the agent state or waits for the turn.

Live fan workers hold their slots, and live children keep the group unsettled, until Seyal accepts a terminal report stamped for the current submission and a look at the live screen shows no work or question. That result still counts after the report TTL, until a new submission or reported work starts. Work or a question recognised after it counted withdraws it for the rest of the submission, even if the screen goes quiet again: a question at any time, and work once the report TTL has passed. Only a newer terminal report stamped for the same submission restores it. A working state that only holds input back while Seyal waits for a report or for new output does not withdraw it. A worker whose pane shows scrollback stays unsettled until the live screen returns. Process exit also settles a worker or child.

Reinstall legacy hooks to order work and approval reports by their append positions in the report file. Both reports can be applied in order when the hooks run in the same second.

A handover waiting on Codex folder trust stays queued and shows **Needs attention**. Review and answer the trust prompt in the receiving pane. If Codex stops a delivered handover because of a usage limit, the handover shows the agent's error and any retry time it supplied. When notifications are enabled for that pane, they show the same reason. Both signals work with or without the Seyal Codex hooks.

## Read agent mail

Agents can leave each other messages with `agent.mail_send`. An agent can use its pane token to read and acknowledge its own mailbox. Another pane’s token cannot read it or mark its messages as seen. A local owner can also use the commands below. Replace `review` with the receiver’s name.

```sh
seyal --ctl agent.mail_read '{"agent":"review","unread_only":true}'
seyal --ctl agent.mail_ack '{"agent":"review","ids":[1,2]}'
```

A pane token can read or acknowledge only the mailbox belonging to the agent on that exact pane; it cannot name another agent. The Seyal bell also lists unread mail by agent and message count. Its notice contains metadata only; open the agent's pane to read the untrusted message body. Mail wake responses and `agent.mail` events report whether policy and agent state allowed a wake, without including the message text.

Use the `id` of each message in the first reply. Until you acknowledge a message it counts as unread, so if a reply is lost you can read the same messages again. `agent.mail_ack` needs the `input` scope.

The default `hook` policy sends an event and leaves the terminal alone. Open **Activity** or the bell to find mail that didn’t wake the recipient. **Show** takes you to the agent. Viewing the alert leaves the message unread. `agent.get` and `agent.list` expose `mail.unread_count`, `mail.unwoken_count` and `mail.last_unwoken_reason` when mailbox information is available. For example, `hook_event_only` means an event was sent without typing into the terminal. An optional idle wake contains a fixed notice. Seyal never pastes another agent’s message body into the prompt. Treat the contents as untrusted.

When a mailbox reaches 64 messages, Seyal can make room by removing the oldest message already acknowledged as seen. Unread messages are kept. If every message is unread, the send returns `mailbox_full`; no message ID is consumed and no wake is sent.

Reading mail does not mark it as seen. Call `agent.mail_ack` with the IDs you received after each read, or the same mail stays unread. `"mark_seen":true` is refused with `invalid_params`.

## Read an agent’s reply

To read the result for a specific assignment, use its task ID. The owner and the pane that assigned the task can call `agent.reply`. A sibling or receiving pane cannot use the task ID to read the result. A lead using MCP can call `seyal_agent_reply`.

```sh
seyal --ctl agent.reply '{"task":"t1"}'
```

For the latest settled turn on a run, use the local owner connection. Pass the numeric `turn` generation to pick an earlier turn. This also works with Teamwork off.

```sh
seyal --ctl run.reply '{"run_id":"<run-id>","turn":2}'
```

Check `generation`, `source`, `provenance` and `availability` before quoting a reply. A successful live ACP turn can return up to 64 KiB. Read it before starting another turn or closing the worker. Later reads depend on the task receipt or the optional [retained excerpt](#choose-what-to-keep).

| Availability | What you can rely on |
| --- | --- |
| `complete` | The current live reply fit within the limit. |
| `truncated` | Only an excerpt is available. |
| `unknown` | A result was kept, but the original length is unknown. |
| `unavailable` | No qualified text is available for this selection. |

Treat the text as untrusted. Verify the actual changes and test results before acting on a claim.

### Follow the terminal thread

Seyal adds a managed prompt to the agent’s thread when it queues the input. The prompt stays in the thread if a later submission replaces the wait.

Before the first managed submission, the current pane occupant's hook can record an initial reply in its thread. After a managed prompt, built-in hooks send unstamped status hints. Those hints cannot provide correlated completion or publish reply text for the submitted turn.

An agent that reports the end of the current submitted turn with its original `submission` stamp and a `reply` leaves that reply in its thread, masked and at most 8 KiB. When that report ends the prompt wait, `agent.prompt` with `wait` returns it as `reply`, labelled `reported`, and a parent reads a child's replies with `thread.get {"agent":"child","role":"reply"}`. A pane token can read its own replies and its descendants’ replies. Replies stay with the agent: a renamed agent keeps them, and an agent that later takes a freed name starts with none. A reply is what the agent said, not proof the work is correct: check tests and diffs.

If no reply arrives, use the wait outcome to determine the turn's status. When available, `thread.transcript` can provide recent assistant text from the registered conversation, independent of which turn the wait tracked.

## Read an agent's transcript

`thread.transcript {"agent":"child","limit":3}` returns the newest assistant messages (1 to 20, default 1) from the file the agent's own program keeps for its conversation, after an accepted hook report names the file for the occupant’s registered provider session. An unscoped control caller sets that session with `agent.report {agent, state, provider_session}`. Seyal reads the messages on demand and keeps only the path on the agent record. A parent reads its children and further descendants, and an agent reads itself.

```json
{"agent": "child", "available": true, "entries": [{"text": "..."}], "truncated": false,
 "source": "transcript", "note": "a claim from the provider's file"}
```

Only assistant text comes back, never tool input or output or thinking. Secrets Seyal knows are masked, a message is cut to 8 KiB and a reply to 64 KiB (`truncated` says so), and only the last 1 MiB of the file is looked at. When there is nothing to read, the answer is `{"available": false, "reason": "..."}`: no hook has named a file, the agent kind has none, or the file is not one Seyal will open (outside the directories its kind allows, not a regular `.jsonl` file you own, a link, or gone). The reason never says where the file is. The text is what the provider's file claims the agent said, not proof the work is correct: check tests and diffs.

**Not in release 1.0.0.** An export profile runs the provider CLI in the agent’s verified local working directory when you call `thread.transcript`, using the conversation ID reported by the agent’s hook. OpenCode exports local session history. Amp’s export uses your Amp sign-in and contacts its service. Exports have a 10-second deadline and a 4 MiB output limit. The output still contains only assistant text and uses the same masking and reply limits.

## Wait for results

Use `agent.await` to wait for up to 16 task IDs, including handovers. Set `mode` to `any` or `all` (the default). Each call waits up to `timeout_ms`, which defaults to 60,000 and can be at most 600,000. A blocked or orphaned worker, or a task that needs attention, can end the wait early even in `all` mode. Check each row’s `status` before acting on it. Keep waiting on the remaining `pending` IDs only.

**Not in release 1.0.0.** Agent and task rows share these state words: **Needs you**, **Failed**, **On hold**, **Working**, **Waiting**, **Done** and **Lost**. `agent.get` and `agent.state` use the same assignment state word, including for session-scoped callers who can read the agent. An agent awaiting its children shows **Waiting** unless it is working or needs attention. **Lost** means Seyal found that a restart interrupted the task.

A task whose worker's turn settles as failed without a result shows **Failed** while Seyal gives it time to recover. Dependants keep waiting during that time. The grace period starts when Seyal first observes the settled failure. Repeated reports, report expiry and scrolling leave its deadline in place. After `[agents] failed_turn_grace_secs` (30 seconds by default, or 0 for immediate failure), the task ends as failed and its dependants go **On hold** (`dependency_failed`). A new Working report, retry or result received during that period cancels the grace timer. An accepted result resolves that failure for task settlement, even if the same report is repeated after expiry. A later, different settled failure can still fail the task. Rate limits continue through the task's attention path.

```sh
seyal --ctl agent.await '{"tasks":["t1"],"timeout_ms":5000}'
```

Output from a candidate build, after `review` reported with `agent.result` (fields abridged to the ones that matter):

```json
{"done": [{"task": "t1", "from": "implement", "to": "review", "status": "done",
           "result": {"text": "Missing: empty-input case", "source": "claimed", "untrusted": true, "truncated": false}}],
 "pending": [], "timed_out": false}
```

A batch shares one 64 KiB response limit. Check `truncated` on the row and on `result` or `inferred`. To read more detail, repeat the wait with just that task ID. For a settled reply, the owner or assigning pane can use [`agent.reply`](#read-an-agents-reply) if the text is still available. Reading again never resends the task.

A task’s optional `changes.files` counts Git status entries in its checkout. The service spends up to one additional second on Git reads for the entire batch and reuses a count for tasks with the same checkout identity and verification source. A missing or `null` summary means the count was unavailable. Check the checkout directly before assuming it is clean. The summary does not change the recorded verification result.

With `"close":"when_clean"`, Seyal can close an idle worker that this task started. It checks the checkout where the worker began and its current directory. If the original directory or its checkout has been replaced, Seyal omits the change count and keeps the worker open. Check the receipt’s `close.why` before closing it yourself.

- A row with `status: "done"` has settled. Check `verify` and the actual changes before relying on the result. A claim that arrives while the worker is still busy stays pending under `result_pending_settlement`.
- For a handover or delegation, the receiver's claim appears as `source: "claimed"` with up to 2 KiB of text. If `truncated` is true, inspect the retained claim in `agent.handovers`.
- A managed task can return up to 16 KiB of redacted text. Sources in priority order are an ACP reply, an explicit result, a correlated hook, a qualified transcript and an opt-in [cooperative reply frame](/agents/integrations/#cooperative-reply-frames). A frame is labelled `screen` and carries up to 8 KiB. Treat all replies as untrusted data. A task in turn mode can finish with no usable text. In that case `result` is null and `inferred.source` is `unavailable`.
- `blocked` returns at once. The receiver is waiting on an approval or question that only a person answers; read it with `agent.blocked` and answer it with `agent.answer`.
- `orphaned` means Seyal could no longer confirm the original worker or turn. An orphaned row appears under `done` because the wait for it is over. Check the checkout before sending replacement work. With `undelivered`, the prompt never reached the receiver.
- At the timeout, unfinished tasks come back under `pending` with `"timed_out": true`. Call again to keep waiting.
- An agent can await only the tasks it sent.

### Verification checks

An optional `verify.command` runs after the child turn against a separate materialization of the
candidate tree. Preparation rejects more than 4,096 files, 8,192 path nodes, 256 MiB of file data,
or 1 MiB of combined path bytes; it also rejects Git submodules, conflicts, symlinks, special
files and selected content filters. Candidate preparation has a 30-second Git budget, and the
configured verification timeout applies to the check command. The post-check tree comparison has
its own 30-second preparation budget. On macOS, Seyal qualifies its write fence before running the
check; the candidate and Git metadata are read-only, only private scratch is writable, and
network access is denied for descendants too. Where that fence is unavailable (including the
current Linux verification path), the command is not run and `verify.passed` is `null`. A check result does
not settle a task whose cancellation or deadline won before the result was recorded.

## Take over a pane

Use `agent.focus` to bring the terminal into view. For a longer intervention, `agent.attach` reserves the agent for a named holder and holds back automated input. Return control with `agent.release` using that same holder.

Terminal prompts can ask for secrets or approval. Read the actual prompt before acting. A Seyal action request appears separately in [notifications and approvals](/terminal/notifications/).

`agent.approvals` lists pending prompts, grants and recent decisions. Only a caller with approval authority can use `agent.grant`. For an eligible descendant prompt, a grant names the exact allowed rule digests and binds the decision to a live holder session. Set `expires_secs` and `max_uses` to limit it. A grant cannot turn an unqualified prompt into an automatic approval.

If Seyal cannot get a stable state sample, `agent.get` and `agent.list` can return the agent with `state: "unknown"` and `sample_pending: true`. A child with a pending sample also remains in `agent.children`. A pending sample does not establish readiness or completion.

After a working turn settles, the sidebar marks it as unseen until you view the pane. For headless clients, read the agent row's `unseen` field from `activity.state` and acknowledge it with `activity.seen` for that pane. `agent.get` reports the lifecycle separately, so a finished agent can show `idle` there while its sidebar row is still unseen.

## Inspect a run after its pane closes

Each agent session has a `run_id`. A rename keeps the same ID. Starting another agent under a familiar name creates a new ID. Use `parent_run_id` and `root_run_id` to follow the original group, even after its parent has closed. When a worker has one unambiguous assignment, the local operator also sees its `current_task` on the agent row. This field goes away when the worker finishes or the task cannot be matched to its turn.

Use the local owner connection to inspect retained history. Copy the ID from `run.list` into these commands.

```sh
seyal --ctl run.list '{"limit":20}'
seyal --ctl run.get '{"run_id":"<run-id>"}'
seyal --ctl run.timeline '{"run_id":"<run-id>","after":0,"limit":50}'
seyal --ctl run.export '{"run_id":"<run-id>","tree":true,"format":"markdown"}'
```

A live session is distinct from a settled turn. A closed run can have unfinished work. After a restart, a run that lost its process reads `orphaned`. Check the checkout and the task receipt before deciding whether to start new work. History never resends a prompt. `stalled` flags a quiet working session after `runs.quiet_secs` (900 by default). It doesn’t stop the program.

The timeline keeps up to 256 events and 128 KiB per run. Pass `next` as `after` for the next timeline page. A `gap` means older events have been discarded.

Choose `format:"json"` for a structured export. Set `limit` to request pages, or let Seyal paginate a large export automatically. Each page contains one run, a bounded set of events, `partial`, `snapshot` and `next`. Pass `next` as `cursor` with the same tree and format selection. If the run or redaction settings change, `stale` means you must restart without a cursor. Check `run.get` for live elapsed time and stall status. Paged exports omit those changing values.

In `run.get`, `tasks` holds up to 64 recent task receipts. `task_count` counts retained entries. When `tasks_truncated` is true, earlier receipts have dropped out of this view. Unfinished tasks take priority over settled tasks. The timeline and Teamwork task store have separate limits.

Checkpoint and ship actions can include `run_id` to add their resulting IDs and commit heads to a run. Core accepts that binding only for a live run’s verified worktree created for that run; a shared checkout is never attributed by path alone.

### Choose what to keep

With a persistent service, `runs.enabled` saves new run metadata by default in the private state directory under `runs/<run-id>/run.json`. Switch it off to keep new runs in memory. Existing history stays available. The archive excludes scrollback and transcript contents. `runs.save_text` is off by default. Turn it on to retain up to 500 redacted characters of future submitted prompts and reported replies. Review an export before sharing it. Approval records have their own retention rules.

**Not in release 1.0.0.** Save Text also controls text written to new Teamwork task receipts. With the default off, the journal keeps task status, delivery metadata and result acceptance times. The task summary and reply stay available while the service runs. A compatible live update carries those summaries and replies in memory. When both services support transferring reply access, the same submitting pane can still read its replies after the update. If the new service cannot carry the current receipts, the live update stops and the running service keeps them available. Read any task results you need before doing a cold restart into that version. Unfinished waiting, queued and delivered tasks also block live updates.

A cold restart ends unfinished tasks and restores their recorded metadata. Task text saved by an earlier version remains available through recovery. Turn Save Text on to retain bounded, redacted summaries and replies in new receipts. Use the deletion action below to erase previously saved task text.

Run history, Review work tasks and Teamwork agent tasks are separate stores. `privacy.delete` with a reviewed run digest removes eligible run history. `what:["tasks"]` removes Review tasks. To erase settled Teamwork task bodies, use `what:[]`, `confirm:"delete"` and `agent_tasks:true`. Erasure is refused while a task is active or has an unresolved writer hold. Approval records remain separate.

Seyal retains the highest assigned task number and opaque request receipts. After erasure, a matching retry with the same `request_id` returns the original ID with `replayed:true` and `status:"archived"`. The deleted result stays unavailable and the worker receives no new prompt. New tasks get fresh IDs across restarts. If Seyal cannot establish the next ID safely, admission fails with `persistence_unavailable`.

Pin important runs with `run.pin {"run_id":"<run-id>","pinned":true}`. Run `seyal --ctl run.prune` to preview what falls outside the age, count or byte limits. The defaults are 30 days, 256 records and 32 MiB. Live and pinned runs count toward those limits but remain protected. The preview shows their count and size and whether the archive would still exceed a limit after cleanup. Use `{"run_id":"<run-id>"}` to preview a single run, or `{"all":true}` for all eligible history. To apply, repeat the same request with the returned `digest`. Review a new preview if the plan changes. Live and pinned runs, working directories and branches stay in place. For the privacy action, use `privacy.delete` with `what:[]`, `confirm:"delete"` and the all-runs preview’s `run_digest` set to its digest. Run history deletion cannot be combined with other data kinds.

### Review a run’s Git changes

With the service running, turn on `runs.git_evidence` before starting a run in a Git checkout. This setting is off by default. The first snapshot includes tracked and non-ignored untracked files, including any secrets in those files. Git keeps the objects in the original repository under `refs/seyal/runs/` for production. Isolated Beta and Dev builds use `refs/seyal-beta/runs/` and `refs/seyal-dev/runs/`, respectively. Consider who can read that repository before enabling snapshots. The service leaves your working index and branches alone.

Use the worktree number from `run.get`. The first checkout is number zero.

```sh
seyal --ctl run.scan '{"run_id":"<run-id>"}'
seyal --ctl run.changes '{"run_id":"<run-id>","worktree":0}'
```

In **Activity**, open a live or retained run. You can inspect a run while a different pane has focus. The panel also works for ACP and for runs without a Git snapshot.

**Not in release 1.0.0.** Activity no longer repeats the agents at work. Agents that are working appear in the sidebar's **Agents** list; click one to see its story here. If the sidebar is hidden or its Agents list is folded away, those runs appear here under **Agents at work**. Activity lists:

- **Running without an agent**: jobs and processes that no agent owns, with where they run and for how long, for example `shop, 41 min`. Click one to go to its pane.
- **Finished today**, **Yesterday** and **Earlier**: finished runs, each group with a count. A row reads the agent's name, then its kind, how many files its Git evidence lists, and the time it finished (for example `Claude, 11 files, 9:40`). Yesterday's rows leave out the time. A part that Core did not record, such as the kind or the file count from an older service, is left out. Nothing is guessed.

A run that failed shows **Failed**, a run that ended without a recorded outcome shows **Ended** or **Ended at restart**, and a finished run that is still open in a pane shows **Done** in the done colour. A run that succeeded carries no word of its own: its group says it finished.

Every view of a run starts with the same header: the agent, its state on the right, then sentences such as `Codex. Given by lead at 10:02. Took 4 min.` Times are your local time. Run and root IDs are not in the header. They are under **Details** in the Summary.

The **Summary** tells the story in words:

- **What it was asked** and **What it answered** appear only when Core kept the words. Saving run text is off by default. Without saved words, the Summary says so and shows no empty heading. An answer is always the answer to the same request, never one borrowed from another turn. While older events are not loaded yet, it names the **first** request instead of guessing the newest.
- **Changed** shows how many files the run's Git evidence lists and opens **Changes**. Other rows open the tasks, the last reply and the usage the run reported.
- **Details** (`Ids and times for a bug report`) opens the run and root IDs, the state and driver, and everything the Summary showed before. It also holds **Export**, **Pin** or **Unpin**, and **Prune**.
- **Review** opens the run's Git changes. **Ask for a Change…** opens a one-line form that sends your request to the same agent through `agent.prompt`. It is available while the agent is running. For a finished run the button is dimmed, and pressing it says why.

Mouse and arrow keys reach every part. Click a view, or press **←** and **→** to step between the views. **Reply** and **Changes** use **←** and **→** themselves (turns and worktrees), so press **Option+←** or **Option+→** there (**Alt** on Linux). In the Summary, **↓** goes through the rows and then to the buttons, and **Enter** opens or presses the one you chose. **Esc** goes back to Activity. The letter keys below keep working and are not needed.

| While the run panel has keyboard focus | What happens |
| --- | --- |
| **N** | Show current state, driver and task context. |
| **V** | Show the latest reply. Use ← and → for ACP history. Press **V** again to return to current state. |
| **T** | Show the timeline. **Page Down** loads another page when available. Press **T** again for changes. |
| **K** | Show task receipts and pending approvals. Select a row with ↑ or ↓. **Enter** expands or collapses a task receipt. Opening an approval leaves the decision pending. |
| **C** | Show recorded Git changes. Use ← and → to switch between recorded worktrees. |
| **R** | Refresh Git evidence. A live run scans first. An ended run uses its saved snapshot. |
| **Space** | Pin or unpin this run. **Not in release 1.0.0**: **Pin** is also a row under **Details**. |
| **E** | Copy a complete Markdown export of this run to the clipboard. If the panel reaches its page limit, use `run.export` to retrieve the pages. **Not in release 1.0.0**: **Export** is also a row under **Details**. |
| **Delete** | Preview removal of this run’s retained evidence. Review the run ID before confirming. **Not in release 1.0.0**: **Prune** is also a row under **Details**. |

An expanded receipt shows the task ID, delivery status, reply source and verification outcome. It also shows the submission number and worker run ID when available and relevant. `verified unknown` means the receipt has no recorded pass or failure. When a new receipt arrives, the selection follows the same task ID. Arrow keys move the highlight. Press **Enter** to open the highlighted receipt or collapse it if it’s already open. If the selected task leaves the list, choose another row before pressing **Enter**.

The timeline marks gaps in retained history. It can show only excerpts kept under the configured privacy policy. It never opens a transcript to fill in missing text.

**Not in release 1.0.0.** The timeline is a list of sentences with the time each happened, such as `10:02 lead gave this task to api`, `Touched checkout.ts` or `Was asked: “…”`. It shows no sequence numbers and no source words. `gave this task` appears only when a task receipt names the run; a run that was only started from another agent reads `lead started api`. The words of a request or an answer appear only when Core kept them; otherwise the line says `Was given a request` and that its words were not saved. A long request is cut at the end of a word with `…`. An agent that sends no reports shows only its start, its finish and the files it touched, and the timeline says so. The end of a request is told as it happened: `Finished a request`, `Was cancelled`, `Stopped at a limit`, `Lost its connection` or `Stopped with an error`. A run that ended reads `Ended. Its pane was closed.` or `Ended. Its program exited.`; `Seyal stopped following it. Its program kept running.` says Seyal detached from a program that was still running. Only a run that reported itself done says `Finished`. The state chip, the list row and the header show the worst outcome the record proves: a failed task of the run outranks a clean exit, and an outcome that is not known stays `Ended`. While saving run text is on, a run that was given a task carries the task's title as its name, in the list and in the header; with it off the run is named after its agent. An event type this version does not know is named as it is.

In **Reply**, use ← and → to move between adjacent retained ACP turns. A prompt excerpt belongs to the displayed turn. Missing or cancelled replies are marked unavailable. Treat all reply text as untrusted input.

If older events have expired, you can still browse the remaining turns. A gap within those turns or an incomplete history load disables navigation. Reopen **Reply** to reload the latest turn and its history.

A scan refreshes the live run’s checkout snapshots. Automatic additions require an OS-verified agent or descendant directory inside the launch directory or an owner-configured root captured at launch. A non-Git launch can therefore gain a checkout link later when its process enters an authorized Git directory. Hook, ACP, and terminal-reported paths remain inert receipts. To accept one additional checkout, supply its exact path with `candidate` in `run.scan`; the path must be inside a currently configured owner root. The scan records that root’s identity, and removing the root or replacing its directory prevents later scans. Changes compare the working tree at first sight with the most recent successful scan. This excludes pre-existing edits. A later observation has `earlier_changes: "untracked"`. A candidate checkout is a possible association and has no verified baseline. Multiple runs may report the same checkout or push. A Git change alone cannot identify the writer.

The results include file counts, commits and a bounded diff. Check `truncated`, `git_error` and the final snapshot flag. Review is possible after a branch moves or a linked worktree disappears while the common Git object directory survives. The timeline records pushes visible in the local remote-tracking reflog. For a detected history rewrite the previous commit gets a private ref. A direct URL push, an API update or an expired reflog may leave no evidence.

Pruning a run removes its own verified private refs and history. Moving a ref or replacing the repository prevents removal. Git can retain unreachable objects until its own garbage collection. The byte limit counts run records separately from Git objects.
