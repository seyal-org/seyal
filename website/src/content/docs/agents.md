---
title: Agents
description: Run coding agents in panes, understand their status, and find the ones that need your attention.
---

Run your coding agent in a Seyal pane to keep its conversation beside your editor, tests, or logs. The pane stays connected to the agent's terminal process when you close the window and reopen it while the service is running.

## Start an agent

1. Open your project directory in a pane and start the installed agent as you normally would.
2. Press **Cmd+D** to split right. Use the new pane for tests or logs while the agent works.
3. Look in the pane header or the tab list for agent status. Click an agent’s inbox row or select it and press **Enter** to jump when it has a pane. Blocked agent rows also offer **Show**. **Cmd+J** goes to the next blocked agent and also visits panes with pending requests. **Not in release 1.0.0.** An agent without a pane is listed like any other; click its row to show it beside its lead. See [agents of one request](/terminal/layout/#agents-of-one-request).

Search the command palette for **New Agent Task…**. Describe the work, choose an installed agent and check its folder. In a Git repository, Seyal proposes a new branch and worktree. Choose **This folder** to stay in the current checkout. The agent opens in a tab and appears in the sidebar.

**Not in release 1.0.0.** Search for **Snooze Agent Alerts…** and choose an agent. If an agent is focused, it starts highlighted. Choose a preset, enter a duration in minutes, seconds or hours, or pick **Resume alerts now**. The duration starts when you submit it. **Until 9:00 tomorrow** uses your local time. New completion and failure notifications are quiet until the deadline. Questions and approvals remain visible.

The picker uses `seyal --ctl agent.presets` and offers every installed agent with a launch profile unless its profile opts out. **Installed** means Seyal found the executable. Sign in and review prompts in the agent’s terminal. A profile without approval modes has no **Approvals** field and starts with the agent’s own defaults. If Seyal hasn’t recognized a ready screen, the task waits and the window says it is waiting for the agent to be ready.

For a task queued at launch, run `seyal --ctl agent.get '{"agent":"review"}'` with the name shown in the sidebar. The `initial_prompt` receipt belongs to that session and run. `waiting` means the prompt is still queued. `delivered` means Seyal wrote the prompt, which doesn’t establish that the work finished. `undelivered` means the wait ended without sending it. If the receipt says `uncertain`, check the pane and the files before trying again. The receipt contains a reason and no task text.

When one agent is ready for a second opinion, [hand off a review](/agents/coordination/) with the relevant notes and track its reply. For changes in parallel, put each writer in its own [Git worktree](/terminal/git-review/).

**Not in release 1.0.0.** With **Save run history** enabled, you can reopen a run’s recorded home folder and branch from **Activity** after restarting the service. [Show Changes](/terminal/git-review/#review-changes-beside-the-terminal) lists changes in the home checkout first, then the other recorded repositories.

**Not in release 1.0.0.** Today only Claude Code reports the files it edits. For every other agent a changed file shows as **You, or not known** in Review. With several agents in one checkout, Seyal never picks who gets a review comment: you choose.

## Supported agents

| How you use Seyal | Agents |
| --- | --- |
| Built-in screen rules | Claude Code, Codex, Gemini CLI, GitHub Copilot CLI and OpenCode |
| Built-in launch commands | Amp, Claude Code, Codex, Droid, Gemini CLI, GitHub Copilot CLI, [IBM Bob Shell](/agents/integrations/#ibm-bob-shell), OpenCode and Pi |
| Optional hooks | See [hook install commands and files](/agents/integrations/#install-lifecycle-hooks) for the supported profiles. |
| Automatic MCP registration | Claude Code and Codex. Other profiles that declare registration are **Not in release 1.0.0**. |

**Not in release 1.0.0.** Built-in profiles also include Antigravity CLI (`agy`). The [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) lists recorded screen recognition, hooks, MCP registration, and other capabilities per kind.

Discovery checks whether Seyal can find the program. Sign-in, screen recognition, hooks and structured execution need separate checks. See [agent integrations](/agents/integrations/) for their limits. To keep a profile out of the picker, set `hide_presets = true` under `[launch]` in its local profile.

Other agents can run as ordinary terminal programs. To launch one as a tracked agent, supply its command and arguments through [agent automation](/agents/automation/). The detection rules, launch commands, and hooks each serve a different purpose. Check the rules available on your running version with `seyal --ctl agent.manifest`.

## How status works

| State | What to check |
| --- | --- |
| Idle | The agent appears ready for input. Read its current screen before submitting a prompt. |
| Working | The agent appears active. Review its output for progress. |
| Blocked | The agent may need input or approval. Open the pane and read the exact request. |
| Done | Review the result and verify it in your project. |
| Unknown | Seyal has no reliable state yet. Open the pane to see what's happening. |

**Not in release 1.0.0.** In the window, agents and tasks use these words: **Needs you** (an approval or question; it replaces **Blocked**), **Failed**, **On hold**, **Working**, **Waiting** (for a task or its children; not **Idle**), **Done** and **Lost**. Each has its own mark in the sidebar, tabs, pane header and menus, and one row shows one mark. An agent that has reported nothing shows no mark and no **Unknown** word. When several agents share a tab, its mark shows the most urgent state. `agent.get`, `agent.state` and task rows give the same word.

**Observed** indicates that Seyal inferred the state from terminal output. **Claimed** indicates that the agent or a hook reported it. The API calls the latter source `reported`. A status is a navigation cue. Verify completion through evidence such as a test result or diff.

If you expect a prompt but see no blocked state, inspect the pane directly. A new agent version, unusual prompt, or wrapper can change what Seyal can detect. `agent.explain` shows the rule and evidence for a tracked agent, while `agent.discover` shows what Seyal sees in its process tree.

## Your unsent draft is not merged with automated text

While you have an unsent draft in an agent's input, Seyal does not type, clear or submit anything there for an automated caller. This covers `agent.prompt`, a task or handover, queued replies, mail wake notices, `agent.keys` keys that type or press Enter (when the agent shows no dialog), and `session.send_text`, `session.type_text`, `session.paste` and `session.send_key` from a caller without the `approve` scope (a token, an MCP grant, a pane's own token) into a session that hosts an agent. A direct call fails with `person_draft`. A queued task waits; after `agent.draft_wait_secs` (default 120, or half its delivery deadline if that is shorter) it shows `delivery: "waiting_for_person"` in `agent.await` and `agent.handovers`, and it goes through once you send or clear the draft. If the draft is still there at the task's `delivery_timeout_secs`, the task ends `undelivered` with `delivery: "person_draft"` and the text is not sent; a first prompt or a task-result notice that cannot be delivered the same way is dropped and raises `agent.handover_undelivered` with `reason: "person_draft"`. `agent.get` shows `person_draft`.

How the draft is found is data, per kind: the `input` entry of a detection manifest (`marks`, `borders`, `placeholders`; fields left out come from `generic`). The input line is the row the cursor is on, or, when the cursor is hidden, the newest row that starts with a mark. Dimmed text there (a placeholder or a suggested prompt) is not a draft, nor is text that starts with a configured placeholder such as `Try "` while the cursor is at the start of the box. Where the screen shows no input line Seyal knows, only text you typed in Seyal and have not sent counts (Escape, arrows, Tab and deleting do not add to it; Enter, Ctrl-C, Ctrl-D and Ctrl-U clear it). A draft typed outside Seyal in such a pane is protected only for the few seconds after your last key.

**Not in release 1.0.0.** A fresh Amp pane can become idle while its welcome logo is animated. Seyal checks that the complete rendered input box is empty and that the box and its status footer stay still for the configured settle time. The profile option is `input.rendered_cursor.settle_on_composer`. The profile must include a working rule. Enable the option only when brief periods of work change the watched box or footer, or reliably send a hook report. Amp’s low-credit and error dialogs hold prompts and handovers until someone handles the dialog in the pane.

OpenCode’s built-in profile checks the shape and colors of the Build input and its footer. It also recognizes the composer when it is centered in a wide or tall pane (**Not in release 1.0.0**). A matching hint lets an empty input become ready. Typing or pasting the same words can still leave a protected draft. If a different theme or layout leaves the agent waiting, inspect the pane before sending anything. To adapt a profile, see `[input.styled]` in the bundled `opencode.toml`.

Claude Code’s built-in profile recognizes the live composer when it paints its cursor over the first letter of a dimmed suggestion. This uses the composer’s frame, the cursor’s inverted colors, and the suggestion’s faint style or exact foreground. The bundled `claude.toml` defines this under `[input.painted_suggestion]`. Adding or changing the rule in a loaded profile requires approval.

An open approval prompt is refused separately, as `denied` ("waiting on an approval prompt"), never as `person_draft`. Not guarded: `agent.answer` answers a dialog, so it refuses only when the screen shows a draft the dialog is not itself; input you give yourself; and panes with no tracked agent. With a hidden cursor, a menu row that starts with a mark can be read as a draft; the result is that delivery waits, not that text is typed. `force` (merge anyway) needs a caller with the `approve` scope that is neither a token, a grant nor a pane token; the others get `denied`. Loading a manifest that drops a mark or border, or adds a placeholder, needs `approve`.

## Detection manifests and labels

Screen rules match text the agent prints, also when a narrow pane wraps it over several rows; the bare word "approve" in ordinary output does not read as a pending approval (the built-in rule needs the question "approve?"). Detection manifests describe process names and terminal patterns for particular agent kinds. Inspect the active manifest with `agent.manifest`. If you maintain custom rules, use `agent.manifest_load` to merge a local manifest, and `agent.manifest_rollback` to restore the previous one. Invalid manifests leave the active rules in place. Adding or changing launch commands, resume forms, model, effort or permission arguments, MCP registration, hooks or transcript profiles requires the `approve` scope. This also applies when `agent.manifest_rollback` would restore different values for those capabilities. Detection-only kinds and additional screen rules can still be loaded with `control`. Removing or changing an effective blocked rule, or changing the keys that `agent.answer` types for approve or deny, requires `approve`, including on rollback.

An entry for a built-in kind that leaves out `resume`, `mcp_list`, `mcp_add`, `mcp_remove`, `hooks`, `legacy_hooks` or `transcript` (as every manifest written before they existed does) keeps what the kind already has for them. An entry that names one replaces it, and an empty list or `null` removes it; removing one needs the `approve` scope, like any change to what a kind runs. MCP registration is kept only for an entry that has a launch `command`.

Agents and programs using a token do not hold the `approve` scope, so they get `denied` for those changes. Make them yourself in the app or in a terminal outside Seyal.

A kind that names a `command` is listed by `integration.inventory`, with `source: manifest` (a built-in kind shows `source: builtin` until you override its command), and `agent.start` launches it from that command when you give no `argv`.

For a profile command whose program contains a path separator, Seyal resolves a relative path from the service's working directory and stores the absolute path for that launch. It does not resolve the path from the agent's selected checkout. A bare program name is resolved through the configured agent command path.

Use a descriptive name when [starting a tracked agent](/agents/automation/). To add a display alias or labels to an existing agent, run `agent.label` with its registered name. For example, after finding an agent named `review` with `agent.list`:

```sh
seyal --ctl agent.label '{"agent":"review","alias":"Review test failures","labels":{"project":"example"}}'
```

Seyal classifies screens with manifest rules. A rule can match all of its `contains` strings and optionally require the last non-blank line to equal one of its `last_line` strings. Matching ignores case. A rule needs one or both fields. `tail` defaults to 25 lines and can be set from 1 to 200. A kind can declare up to 64 rules in addition to inherited defaults. Each rule can name up to eight exact last lines.

Blocked rules take precedence over working and idle rules. Within a state, a kind's rules take precedence over the shared `generic` rules. `agent.explain` identifies the matched rule. The shared `prompt-mark` rule reads a line containing only `>`, `❯` or `›` as an idle prompt for kinds that inherit it.

**Not in release 1.0.0.** Bundled kinds that drop the shared prompt rule need their provider's recognized input box before Seyal can deliver queued work. For a wrapper that prints a plain `>` prompt, set `"kind": "generic"` and pass the wrapper's executable and arguments as `argv` in [`agent.start`](/agents/automation/). To recognize a different prompt, load a custom kind with `agent.manifest_load` using the example below, then start the wrapper with that kind.

Built-in screen rules exist for Claude Code (including the folder-trust prompt), Codex, Gemini CLI, GitHub Copilot CLI and OpenCode, taken from recorded screens. An agent with no rule reads `unknown`, never idle: add rules for it with a manifest as below. A startup prompt that blocks the agent is `blocked`. `agent.get` and the `ready` result of `agent.start` with `wait_ready` show its text as `blocked_prompt`/`prompt`. Seyal never answers it; ask the person.

An incoming `generic` entry merges rules by ID and its explicit rules take precedence within each state. Set `drop_rules` to remove specific shared IDs before merging, or use `["*"]` to remove every shared rule. For any other kind, an incoming entry replaces its own rules. It can override a shared rule by reusing the ID or ignore it with `drop_rules`.

```json
{"version": 1, "kinds": {
  "generic": {"rules": [{"id": "prompt-mark", "state": "idle", "last_line": [">", "❯", "›", "λ"]}]},
  "example": {"drop_rules": ["thinking"],
    "rules": [{"id": "ready", "state": "idle", "last_line": ["example>"]}]}
}}
```

## Reopen or resume

If you leave the service running when you close the window, open the same named runtime to reattach to your agents. After a service restart, expect fresh shells in restored panes. If your provider supports resuming a saved conversation, use its resume command with the corresponding provider session ID. See [integrations](/agents/integrations/) for reporting and supported resume forms.

For a structured ACP run with a qualified `takeover` profile command, an owner can call `run.takeover` between turns, including after `agent.close`, to continue the same run in a PTY. Seyal checks the durable run, profile revision, working directory and saved provider session before closing a live provider; it then confirms the adapter process group has stopped and rechecks the durable claim before starting the validated profile command. A live ACP process owned by a pane task grant cannot be taken over; revoke that grant to stop the process, then use owner recovery after the stop is confirmed. The run keeps its ID, parent/root lineage and history; the PTY does not receive the previous prompt again. The result reports `continuity_confirmed:false`: attaching a PTY and later receiving a generic state report cannot prove that the provider conversation continued. Takeover is refused while a prompt is active, when the saved session or working directory no longer matches, or when process shutdown cannot be confirmed. It is a one-use transition, so inspect `run.get` before retrying.

## Let an agent orchestrate

A pane started by an app with a state directory has `seyalctl` on its `PATH` and `$SEYAL_CLI` set to a path that stays valid when the app moves or updates (without a state directory `$SEYAL_CLI` is the program's own path and `PATH` is unchanged). An agent in a pane can start and drive other agents with the pane token alone, for the panes and agents it started. `seyalctl skill --short` prints a short, version-matched guide for it (start, prompt, wait, read, close, errors and scope rules).

To install the guide, use the owner connection. Choose an enabled kind with an `instructions` entry. Replace `<kind>` with its identifier and review the proposed file path and diff.

```sh
seyalctl agent.guide '{"kind":"<kind>"}'
seyalctl skill.install '{"kind":"<kind>","mcp":false}'
seyalctl skill.install '{"kind":"<kind>","mcp":false,"confirm":true,"digest":"<digest-from-preview>"}'
```

For MCP registration, set `mcp` to `true` in both install commands and review the registration command. Registration needs consent. Check its outcome separately from the file write. Changing the destination, file contents or registration choice invalidates the preview. If it is stale, inspect a fresh preview before confirming.

The profile selects a skill folder or a marked block within an instructions file. `verified:false` means the location has not been checked with that agent. Seyal preserves the surrounding instructions and file permissions. It refuses unreadable files, links and ambiguous ownership markers. A profile without an instructions location can still use the guide from the CLI.

### Approval prompts of the agents it started

When an agent that another pane or agent started shows an approval prompt, Seyal opens one request for it (see `request.list`) and types nothing until it is decided, by the first of: a rule in your `agents.approval_rules` setting, a grant you gave to the agent above it (`agent.grant`: named prompt rules, an expiry of at most an hour, optionally a number of uses), or you. The orchestrating agent sees that its child is blocked (`agent.get` shows `blocked_request`) and can tell you, but it cannot answer, grant, cancel the request or change the rules; those need the `approve` scope, which a pane token never has.

Seyal types only the keys the agent kind's manifest names for approve or deny, only while that exact prompt (every line shown) is still on screen, and once. Rules and grants apply only to a prompt rule whose author marked it `auto`, anchored to the last line of the screen and the only blocked rule that matches; they name the rule's digest (`agent.blocked` shows both), so a redefined rule stops matching. Built-in rules are not marked `auto`, so by default every prompt asks you. Sign-in and setup screens have no keys and stay with you. `agent.approvals` lists the rules, live grants, pending prompts and the latest decisions with who or what decided, when, and the prompt that was shown; the newest 256 decisions are kept, also across a restart (a private file in the state folder). An agent you started yourself, below nothing, is not routed: answer it in its pane as before.

## Giving tasks to agents

An agent, a person or an MCP client can send work to an agent of any kind and follow it:

- Send `agent.task` to an existing agent with `to`, launch a worker with `new`, or continue an earlier task on the same worker with `thread`. By default, a new worker runs in a visible PTY without taking focus. Delivery waits for readiness and leaves any draft alone.
- For a headless worker, set `new.driver` to `"acp"`, use a [profile with an ACP adapter](/agents/integrations/#use-an-acp-adapter-from-a-profile), and supply an absolute `new.cwd` in an authorized checkout. Prepare that checkout first. Omit pane placement, `argv`, worktree creation and PTY resume options. Explicit ACP requests fail if unsupported. With `"auto"`, Seyal can select the PTY before launch and returns the reason. It never retries a possibly started ACP turn in a terminal.
- Supply a `request_id` of up to 128 UTF-8 bytes without control characters when retrying a client request. Use the same caller authority and exactly the same arguments. An identical retry returns the original task ID without another delivery. Changed arguments return `request_conflict`. The service keeps up to 2,048 opaque request receipts. At capacity, new keyed requests return `request_capacity` before launch. Erasing or compacting task bodies preserves those receipts. An archived ID can still prevent a duplicate even when its task details are gone.
- `after` holds a task until others are done and `context.results` hands their results over as data. A predecessor with `verify` must still match its recorded candidate, run and turn, and its check must have passed, before a successor is released. `verify` runs only when Core can enforce a write fence around an exact detached snapshot; the result includes the isolation mechanism and scope. On macOS, the candidate, source and linked-worktree Git administration metadata are outside the command's write scope; only private scratch is writable, and network is denied. The command receives a minimal `PATH` and scratch `TMPDIR`/`TMP`/`TEMP`; other host environment is omitted. Trees above 4,096 files or 256 MiB, symlinks, submodules and materializations whose raw bytes or executable modes differ from the pinned tree are inconclusive. If the host cannot enforce the fence, the check is inconclusive (`passed: null`) and cannot release a dependent task. The check uses tracked and non-ignored untracked files; ignored files and external dependencies remain outside that tree identity. The caller needs the right to run commands (a tool inside a pane does not have it). A failed or stale check stops the dependent task; follow up explicitly on the same child when that is appropriate. `close: "when_clean"` closes a child the task started, and only when nothing else is using it and its folder has no uncommitted change; otherwise it stays and the answer says why. When `deadline_secs` expires, Seyal ends the task and requests cancellation. Check whether the stop was confirmed before reusing a checkout.
- `agent.await` returns the task status, result source, verification outcome and worker state. A blocked task returns early so a person can decide. A wait that would create a cycle is refused. If the wait expires, inspect `pending` and wait again. The timeout does not cancel the work.
- `agent.task_start_now` (Not in release 1.0.0) delivers a task that waits for other tasks, or that stopped only because one of them failed, without waiting for them. It names the exact task and its run. `agent.task_retry` (Not in release 1.0.0) gives a failed task again, with the same text, to the same agent, as a new task; Core keeps the text in memory, and on disk only with `runs.save_text` on; without it, `agent.task_retry` answers `task_text_gone` after a restart. Both are allowed for a person and for the caller who gave the task, and for nobody else. `agent.delegation` now also returns `why`, `run_id`, `retry` and, for a failed task, `holds` (the tasks waiting for it).
- `agent.task_cancel` requests cancellation from the children up. A confirmed stop and an outstanding request are distinct outcomes. A withdrawn queued task is never delivered. Completed tasks and other callers’ tasks on the same agent are left alone.
- An idle orchestrating agent gets a one-line notice (no result text) when its task ends, never while you type.
- Limits: `agents.max_parallel_turns` (tasks delivered, waiting or running under one orchestrating root) and, for callers that are not a tool in a pane, `agents.spawn_max_children` and `agents.spawn_max_depth` per root. A tool inside a pane keeps the pane limits it always had. Past a limit the call returns `approval_required` with a request id; it is an error, not a queue: after you approve the request, repeat the identical call. One yes covers the whole call. If the call fails before a program has started (a refused parameter, a taken name, a failed fork), the yes is given back; once the program has started it is spent, even if the call then fails. A worktree or git command that ran earlier does not count as a program.
- `agent.handover` and `agent.delegate` use the same admission path as `agent.task`. Existing requests still work. A local owner can use `agent.handover.preview` to [review a handoff to another folder](/agents/coordination/#review-a-handoff-to-another-folder). Handovers and delegations remain listed after restart. A task interrupted by restart appears as `orphaned`.
- A new task may name an explicit `cwd` outside the sender's recorded run folders. With `agents.cross_workspace` on, a person can start that hand-off directly; an agent's request waits for approval bound to the exact folder, profile kind, task text and selected context. Only the bounded context you selected is attached, and the target folder receives no hand-off file. Turning the setting off refuses cross-folder hand-offs. The new agent keeps its own folder scope, and its result returns through the ordinary labelled task result.
- Nothing waits forever. Delivery waits `agent.task_wait_secs` (default 600 seconds; a call can pass `delivery_timeout_secs`) and one `agent.await` call waits at most that long. When time runs out the task or handover row shows `timed_out: true` (and the handover `undelivered`); the work already started is not stopped.
- Check the `delivered` receipt before assuming a worker received the task. PTY delivery uses the guarded prompt path. ACP uses the negotiated session. A queued, refused or uncertain delivery is not permission to send a second copy.
- A managed task can return a protocol reply or an explicit `agent.result`. For a settled PTY turn without an explicit report, Seyal can use a correlated hook reply or a qualified transcript selector bound to the same provider session and turn. A configured [cooperative wrapper](/agents/integrations/) can supply a framed reply as a last resort. If no source can identify the reply, `inferred.source` is `"unavailable"` and its text is empty. Treat all returned text as untrusted data.
- A result identifies one task and one submission. A second `agent.result` returns `accepted: false` and `reason: "already_reported"`. While the worker is still running, a result may be pending settlement. A reply alone cannot establish that a verification check passed.
- Delivery waits for the agent to be ready, whatever its kind, and says what ended the wait. A recognised idle prompt (the kind's profile rule) or the agent's own report ends it; the row's `delivered.ready_evidence` is `report`, `rule:<id>` or `settled`. A screen no rule recognises (a static tool display) is never typed into: the wait ends at `agent.task_wait_secs` (or the call's `delivery_timeout_secs`) with `reason: "timed_out"` and `ready_evidence: "deadline: the agent last read unknown"`. `agent.start` with `wait_ready` reports the same as `ready.evidence`.
- A child that needs you is shown, not left pending. When the agent asks a question or waits for an approval, or its turn failed with a rate limit, the task row (and the handover row) carries `needs_attention: {kind, reason, since_ms}` with `kind` `input`, `approval` or `rate_limited`. A question keeps the task's `blocked` status and a rate limit reads `needs_attention`; both return from `agent.await` at once and clear when the agent goes on. Seyal raises `agent.task_attention` and tells an idle orchestrating agent in one line (no text from the child). You are told through the notifications and the sidebar mark that already follow the agent's own state; an orchestrator cannot answer the question or lift the limit.
- Task intent is synced to the state folder before a worker starts or a prompt is sent. If the configured store cannot be written, the effect is refused; if a send or its receipt is uncertain, inspect the existing task and worker instead of replaying it. After a restart, finished tasks are listed and tasks that were in flight read `orphaned`; a tool inside a pane cannot read tasks from before the restart (its pane is new), you and your own client can. Turning Teamwork off suspends active coordination and marks tasks `suspended`; workers keep running, and turning it back on does not resend old prompts. Submit an explicit follow-up with `thread` or reconcile the worker yourself.
- To erase settled Teamwork task bodies, call `privacy.delete` with `what:[]`, `confirm:"delete"` and `agent_tasks:true`. Seyal keeps the highest assigned task number and opaque retry receipts. A new task gets a fresh ID, even after restart. Repeating a previously accepted keyed request returns its archived ID without running it again. The `what:["tasks"]` selector applies to Review tasks.

**Not in release 1.0.0.** The owner’s agent list and pane status name the workers a Teamwork task is waiting for. The window shortens the label to fit. Hover over the agent row to read the full list. A pane keeps the name a person gave its agent through a compatible live update. [Choose what task text to keep](/agents/coordination/#choose-what-to-keep) with Save Text.

For a worked example of waiting, verification and recovery, see [Agent coordination](/agents/coordination/). Each profile and adapter needs its own qualification.
