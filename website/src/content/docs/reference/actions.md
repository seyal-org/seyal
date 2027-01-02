---
title: Action reference
description: Every runtime action in Seyal 1.0.0, grouped by what it works on.
---

Everything Seyal can do is an action with a name. The palette, the [CLI](/reference/cli/), the [socket API](/reference/socket-api/) and [MCP](/reference/mcp/) all call the same ones. This page lists the 655 actions of the app in this release (1.0.0 had 621), so you can see what is there and find the name to look up.

## Look up one action

Ask your own installation for the parameters, the permission the action needs, and an example:

```sh
seyal --ctl help pane.split
```

To search by a word, or to get the full list with parameters as JSON:

```sh
seyal --ctl actions.search '{"query":"split"}'
seyal --ctl actions.list
```

A listed action can still refuse a call. It may need a permission your connection does not have, a person's approval, or a system feature that is missing. [Release status](/help/release-status/) says which areas are experimental. Plugins can add actions of their own.

The separate `seyald` service has the same actions except `app.*`, `window.*` and `ui.screenshot`. `seyal --ctl update.latest`, which [checks for a newer release](/help/updates/), is answered by the `seyal` command itself and is not in the list.

## Terminals, panes and layout

| What it is for | Actions |
| --- | --- |
| Start, read, type into, search and close terminal sessions | `session.clear`, `session.click_cursor`, `session.close`, `session.create`, `session.find`, `session.foreground`, `session.hints`, `session.hyperlink_at`, `session.insert_path`, `session.link_at`, `session.list`, `session.mouse`, `session.paste`, `session.paste_image`, `session.prompt_jump`, `session.prompts`, `session.read`, `session.rename`, `session.reset`, `session.resize`, `session.resize_owner`, `session.resume`, `session.run`, `session.running`, `session.screen`, `session.scroll`, `session.search`, `session.select`, `session.select_drag`, `session.select_end`, `session.selection`, `session.send_key`, `session.send_text`, `session.theme`, `session.type_text`, `session.wait`, `session.wheel` |
| Recently closed panes and tabs | `closed.list`, `closed.reopen`, `closed.reopen_last` (**Not in release 1.0.0.**) |
| Undo or redo a workspace edit | `edit.history`, `edit.undo`, `edit.redo` (**Not in release 1.0.0.**) |
| Split, move, resize, focus and capture panes | `pane.attach`, `pane.balance`, `pane.break_out`, `pane.broadcast_text`, `pane.capture`, `pane.close`, `pane.close_others`, `pane.cycle`, `pane.detach`, `pane.dock`, `pane.float`, `pane.float_rect`, `pane.float_toggle`, `pane.focus`, `pane.focus_directional`, `pane.focus_previous`, `pane.icon`, `pane.move`, `pane.multi_copy`, `pane.multi_search`, `pane.multifocus`, `pane.neighbors`, `pane.new`, `pane.nudge`, `pane.objective.clear`, `pane.objective.get`, `pane.objective.set`, `pane.reopen`, `pane.reorder`, `pane.report`, `pane.resize`, `pane.resize_cells`, `pane.resize_edge`, `pane.resize_percent`, `pane.restore`, `pane.retile`, `pane.reveal`, `pane.rotate_split`, `pane.snapshot_at`, `pane.split`, `pane.split_auto`, `pane.split_preselect`, `pane.split_preview`, `pane.subagent`, `pane.swap`, `pane.terminate`, `pane.timeline`, `pane.timeline_clear`, `pane.title`, `pane.titles`, `pane.zoom`, `pane.zoom_toggle` |
| Create, rename, reorder and close tabs | `tab.activate`, `tab.autobalance`, `tab.broadcast`, `tab.close`, `tab.close_others`, `tab.create`, `tab.get`, `tab.history`, `tab.list`, `tab.move`, `tab.navigate`, `tab.rename`, `tab.reorder`, `tab.select`, `tab.set_gap` |
| Group tabs, with a starting folder, environment and color | `workspace.activate`, `workspace.activate_slot`, `workspace.close`, `workspace.collapse`, `workspace.create`, `workspace.defaults`, `workspace.get`, `workspace.list`, `workspace.rename`, `workspace.slot` |
| Read the layout, save it as a template, and arrange columns or a main pane with a stack | `layout.columns`, `layout.columns.cycle`, `layout.columns.scroll`, `layout.get`, `layout.master_stack`, `layout.rects`, `layout.scheme.set`, `layout.template.cycle`, `layout.template.delete`, `layout.template.export`, `layout.template.list`, `layout.template.load`, `layout.template.save` |
| Move and select in terminal output without a mouse | `copymode.cancel`, `copymode.enter`, `copymode.move`, `copymode.search`, `copymode.select`, `copymode.state`, `copymode.swap_ends`, `copymode.yank` |
| Named snippets to paste | `buffer.delete`, `buffer.get`, `buffer.list`, `buffer.paste`, `buffer.set` |
| Render the result of a plugin action as data | `block.run` |
| Screen updates for clients that draw a terminal | `screen.image`, `screen.sync` |
| Show or hide the sidebar and right panel | `panel.state`, `panel.toggle` |
| The rows of the sidebar | `sidebar.rows` |
| Terminal font and text size | `font.adjust`, `font.resolve` |
| List, preview and set terminal themes | `theme.apply`, `theme.import`, `theme.list`, `theme.preview`, `theme.resolve`, `theme.revert` |
| Page through a file’s changes in a pane | `diff.view` |
| List and detach the windows connected to the service, and take a picture of one | `window.detach`, `window.list`, `window.report`, `ui.screenshot` |
| Write a report for a bug, or quit and end all shells | `app.diagnostics`, `app.quit_all` |

**Not in release 1.0.0.** Use `layout.choose` to open a layout preview for a tab, preview choices, and then apply or cancel the preview using its lease.

**Not in release 1.0.0.** Use `agent.show` with an agent's name (and its `run`, to name that exact run) to show it in the pane beside the lead of its request. The agent that was there keeps running without a pane, with its text and size. A tool may use it only with a grant for layout control. It changes nothing for an agent whose pane you closed or moved, or in a tab you arranged yourself, and it answers with the reason. `all: true` gives every agent of the request a pane, for you only. The window uses `layout.report_grid` to tell Core how many columns and rows a tab really has; a tool cannot call it.

**Not in release 1.0.0.** Pass `create_if_absent: true` to `layout.template.save` to save only when the name is unused. An existing name returns a `conflict` error. By default, this action replaces an existing layout of the same name.

**Not in release 1.0.0.** `layout.move` moves a pane or a tab to a new tab, beside another pane, into another tab or to a new workspace. It needs the `control` scope and returns where the item was, with a receipt that puts it back.

**Not in release 1.0.0.** `session.command_results` lists the finished commands of a shell that reports them, newest first, with line count, duration and exit status. `session.copy_command` reads the kept output of one, its command, or both. Both need only the `read` scope.

## Agents and coordination

| What it is for | Actions |
| --- | --- |
| Start, prompt, wait for, hand over to and close agents | `agent.answer`, `agent.approvals`, `agent.attach`, `agent.auto_detect`, `agent.await`, `agent.blocked`, `agent.cancel`, `agent.children`, `agent.close`, `agent.close_impact`, `agent.delegate`, `agent.delegation`, `agent.delegation_result`, `agent.describe`, `agent.discover`, `agent.explain`, `agent.focus`, `agent.get`, `agent.grant`, `agent.guide`, `agent.handover`, `agent.handover.preview`, `agent.handovers`, `agent.inbox`, `agent.interrupt`, `agent.keys`, `agent.label`, `agent.list`, `agent.mail_ack`, `agent.mail_grant`, `agent.mail_policy`, `agent.mail_read`, `agent.mail_send`, `agent.manifest`, `agent.manifest_load`, `agent.manifest_rollback`, `agent.mark_unread`, `agent.meta`, `agent.presets`, `agent.prompt`, `agent.queue_edit`, `agent.queue_list`, `agent.queue_messages`, `agent.queue_remove`, `agent.queue_reply`, `agent.queue_send_now`, `agent.read`, `agent.release`, `agent.rename`, `agent.reply`, `agent.report`, `agent.result`, `agent.rollup`, `agent.screen_reply_challenge`, `agent.settle`, `agent.snooze`, `agent.start`, `agent.start_preset`, `agent.task`, `agent.task_cancel`, `agent.task_retry`, `agent.task_start_now`, `agent.view_delete`, `agent.view_list`, `agent.view_save`, `agent.wait` |
| Saved runs, their replies, changes and export | `run.changes`, `run.export`, `run.get`, `run.list`, `run.pin`, `run.prune`, `run.reply`, `run.resume`, `run.scan`, `run.takeover`, `run.timeline` |
| An agent’s conversation entries and transcript | `thread.append`, `thread.get`, `thread.recap`, `thread.transcript` |
| Structured agent connections | `adapter.get`, `adapter.negotiate` |
| Detect agents and register the MCP server | `integration.hook_install`, `integration.hook_snippet`, `integration.inventory`, `integration.unregister` |
| Install or remove status hooks | `hooks.install`, `hooks.uninstall` |
| The guide Seyal gives to agents | `skill.get`, `skill.install`, `skill.topics` |
| Agents, processes and jobs in the Activity panel | `activity.remote_export`, `activity.remote_list`, `activity.seen`, `activity.state` |
| What needs a person | `attention.jump`, `attention.list` |
| Alerts about agents, and which are muted | `alert.ack`, `alert.config`, `alert.focus`, `alert.list`, `alert.mute`, `alert.tabs` |
| Send notices to a command you choose. Off by default | `notify.config`, `notify.log`, `notify.test` |
| Record that a one-time notice was shown | `notice.claim` |
| List, snooze and clear inbox items | `inbox.dismiss`, `inbox.list`, `inbox.restore`, `inbox.snooze` |
| Turn all agent features on or off | `agents.mode` |
| Reported token use and budgets | `usage.budget.check`, `usage.budget.get`, `usage.budget.set`, `usage.export`, `usage.record`, `usage.summary` |
| Running, failed and finished work in one list | `background.detail`, `background.summary` |
| Rules for starting queued tasks automatically | `dispatch.offer`, `dispatch.pause`, `dispatch.policy`, `dispatch.provider_limit`, `dispatch.report_outcome`, `dispatch.resume`, `dispatch.status`, `dispatch.tick` |
| Settle task claims reported by several hosts | `federation.arbitrate` |
| Run one prompt as separate attempts in separate worktrees, and compare them | `fan.compare`, `fan.select`, `fan.start`, `fan.status`, `fan.verify` |

**Not in release 1.0.0.** `agent.queue_messages` lists the messages waiting for an agent, with their text and why they wait. `agent.queue_edit` changes one, `agent.queue_remove` removes one (or takes the removal back with `undo`), and `agent.queue_send_now` types one now. `agent.queue_messages` needs `read`; the others need `input`. Send Now is refused while the agent asks a question, waits for an approval or has ended. `agent.task_retry` gives a failed task again, with the same text, to the same agent as a new task; the text of a task that has not finished or can be tried again is saved with the waiting messages (`waiting.json`) when `runs.save_text` is on and redaction would not change it (off when `runs.enabled` is off, erased by `privacy.delete` with `agent_tasks:true`), so after a restart Try Again goes to the agent that has the task's name then, and answers `agent_replaced` if none runs; without the saved text (the default, `runs.save_text` off) it answers `task_text_gone` and the card says the text is gone. `agent.task_start_now` delivers a task that waits for others without waiting for them. Both need `control`.

## Tasks, review and Git

| What it is for | Actions |
| --- | --- |
| Durable tasks with a claim, stages and evidence | `task.block`, `task.board`, `task.claim`, `task.create`, `task.draft_discard`, `task.draft_get`, `task.draft_list`, `task.draft_save`, `task.finish`, `task.get`, `task.list`, `task.next`, `task.policy`, `task.reap`, `task.release`, `task.stage`, `task.unblock`, `task.update`, `task.verify` |
| Group tasks, agents, checkouts and files | `work.archive`, `work.close`, `work.create`, `work.decide`, `work.get`, `work.link`, `work.list`, `work.search` |
| The command that verifies a task | `verify.configure`, `verify.get` |
| Review links, summaries and decisions | `review.comment`, `review.decide`, `review.link`, `review.list`, `review.send`, `review.summary` |
| Edit, resolve and delete review comments, mark them as fixed, and undo one change in a file | `changes.revert_hunk`, `review.delete`, `review.edit`, `review.fixed`, `review.resolve` (**Not in release 1.0.0.**) |
| Checks a worktree must pass | `gate.record`, `gate.require`, `gate.run`, `gate.status` |
| Records of what an operation did | `receipt.finish`, `receipt.get`, `receipt.list`, `receipt.resolve`, `receipt.start` |
| Registered files and whether they changed | `artifact.get`, `artifact.list`, `artifact.prune`, `artifact.register`, `artifact.remove`, `artifact.retain`, `artifact.verify` |
| Files attached to tasks | `attachment.gc`, `attachment.get`, `attachment.link`, `attachment.list`, `attachment.put` |
| Create, list and remove Git worktrees | `worktree.create`, `worktree.list`, `worktree.remove`, `worktree.repositories` |
| Snapshot and restore a working tree | `checkpoint.auto`, `checkpoint.create`, `checkpoint.diff`, `checkpoint.list`, `checkpoint.restore` |
| Changed files since a starting point | `changes.begin`, `changes.get` |
| Which agents could have changed which files | `attribution.changes`, `attribution.lease` |
| Hooks and filters a repository defines, and whether you trust them | `git.status`, `git.trust` |
| Turn a remote address into a repository name | `repo.identity` |
| Commit, push, open a pull request and merge, each with approval | `ship.commit`, `ship.merge`, `ship.merge_check`, `ship.pr`, `ship.preview`, `ship.push` |
| Commit and push a confirmed revision | `publish.commit`, `publish.confirm`, `publish.push`, `publish.status` |

**Not in release 1.0.0.** Saved workflows have their own actions, for the CLI, MCP and socket API: `workflow.list`, `workflow.get`, `workflow.check`, `workflow.import` and `workflow.runs` need `read`; `workflow.save`, `workflow.delete`, `workflow.run`, `workflow.stop` and `workflow.resume` need `control`. See [Workflows](/terminal/workflows/). The window has no workflow screen yet.

## Requests and permissions

| What it is for | Actions |
| --- | --- |
| Ask a person and read the answer | `request.answer`, `request.cancel`, `request.create`, `request.items`, `request.list`, `request.responder`, `request.wait` |
| Ask to run one exact action | `approval.request`, `approval.run`, `approval.status` |
| Issue, inspect and revoke access tokens | `token.issue`, `token.list`, `token.revoke`, `token.revoke_subject` |
| Runtime information, health, and limits on a connection | `core.auth`, `core.health`, `core.hello`, `core.info`, `core.restrict`, `core.shutdown`, `core.status`, `core.stop` |
| The permission policy in force | `policy.status` |
| Give a job a secret without printing it | `secret.job`, `secret.list`, `secret.remove`, `secret.set` |
| Clipboard access for hosts and programs | `clipboard.consent`, `clipboard.latest`, `clipboard.policy`, `clipboard.request`, `clipboard.write` |
| Export or delete saved data | `privacy.config`, `privacy.delete`, `privacy.export` |
| Run a command in a sandbox, where the system supports it | `isolation.capabilities`, `isolation.run` |

## Jobs and automation

| What it is for | Actions |
| --- | --- |
| Run commands beside your terminals | `job.cancel`, `job.get`, `job.list`, `job.log`, `job.match`, `job.output`, `job.purge`, `job.start`, `job.wait` |
| Run a program, or actions on a timer or an event | `script.after`, `script.args`, `script.cancel`, `script.every`, `script.exec`, `script.invoke`, `script.list`, `script.subscribe`, `script.unsubscribe` |
| Actions that run on a schedule | `schedule.add`, `schedule.approve`, `schedule.list`, `schedule.remove`, `schedule.tick` |
| Run several actions in order | `flow.run` |
| Record and replay terminal input | `tape.parse`, `tape.record_pause`, `tape.record_start`, `tape.record_stop`, `tape.run` |
| Save a pane’s output to a file | `capture.list`, `capture.prune`, `capture.start`, `capture.stop` |
| Follow what changes | `events.poll` |
| Saved terminal history | `history.clear`, `history.get`, `history.policy`, `history.restore`, `history.save` |
| Programs that start again after a restart | `resume.agent`, `resume.allow`, `resume.list`, `resume.plan`, `resume.recovery`, `resume.report`, `resume.rules`, `resume.run` |
| What came back after a restart | `restore.summary` |
| Move terminals to a newer service | `handoff.live`, `handoff.plan`, `handoff.snapshot`, `handoff.verify` |
| Drive a browser for web checks | `browser.click`, `browser.close`, `browser.eval`, `browser.events`, `browser.fill`, `browser.list`, `browser.navigate`, `browser.open`, `browser.pick`, `browser.press`, `browser.screenshot`, `browser.snapshot`, `browser.wait` |
| Facts an agent reports, and packs of them | `context.get`, `context.pack`, `context.report` |

## Machines

| What it is for | Actions |
| --- | --- |
| Saved SSH hosts, connections and file copy | `host.add`, `host.api`, `host.check`, `host.connect`, `host.copy_cancel`, `host.copy_from`, `host.copy_to`, `host.disconnect`, `host.discover`, `host.edit`, `host.exec`, `host.export_ssh_config`, `host.import_ssh_config`, `host.install_key`, `host.known_hosts_path`, `host.list`, `host.ports`, `host.read_address`, `host.remove`, `host.rename_group`, `host.status`, `host.typed_list`, `host.typed_remove` |
| List connections | `connection.list` |
| The Connections view | `connections.environments`, `connections.show` |
| Open a saved host in a pane | `remote.exec`, `remote.fetch_open`, `remote.open_session`, `remote.open_typed`, `remote.open_url`, `remote.read_file`, `remote.reopen_session`, `remote.session`, `remote.write_file` |
| Port forwards | `forward.close`, `forward.list`, `forward.open`, `forward.rule_add`, `forward.rule_edit`, `forward.rule_list`, `forward.rule_remove`, `forward.socket` |
| SSH keys | `sshkey.add_to_agent`, `sshkey.generate`, `sshkey.list`, `sshkey.public_key` |
| Kubernetes contexts, pods and logs | `kube.contexts`, `kube.exec_pane`, `kube.logs_pane`, `kube.open_pane`, `kube.pane_context`, `kube.pods`, `kube.port_forward` |
| List up to 300 namespaces in the named Kubernetes `context` (**Not in release 1.0.0**) | `kube.namespaces` |
| Give a Kubernetes context a label such as `prod`, or change one pane’s context or namespace (**Not in release 1.0.0**) | `kube.label_context`, `kube.pane_set` |
| Find listening ports on this machine | `port.discover` |
| Print a config snippet for an SSH server you run yourself | `service.ssh_config` |
| Processor and memory use of sessions and this machine | `resource.host`, `resource.sessions` |
| Remote sessions kept in one view | `compose.attach`, `compose.call`, `compose.detach`, `compose.list` |
| Server modes and who each one trusts | `server.modes` |
| Send large data in parts | `bulk.transfer` |
| Work out what a name refers to | `target.resolve` |

## Settings, plugins and discovery

| What it is for | Actions |
| --- | --- |
| Read, set and reset settings | `settings.get`, `settings.list`, `settings.reset`, `settings.set` |
| The configuration file | `config.check`, `config.defaults`, `config.init`, `config.issues`, `config.origin`, `config.path`, `config.print`, `config.reload`, `config.reload_if_changed`, `config.validate` |
| Key bindings | `keys.bind`, `keys.conflicts`, `keys.doctor`, `keys.explain`, `keys.export`, `keys.list`, `keys.mode`, `keys.preset`, `keys.reset`, `keys.unbind` |
| Command palette words and favorites | `palette.scopes` |
| List and search actions | `actions.describe`, `actions.list`, `actions.search` |
| The machine-readable schema | `api.schema` |
| What each operation can do | `capability.get`, `capability.list` |
| Describe one action | `help` |
| Browse files in allowed folders | `files.list`, `files.preview`, `files.roots`, `files.select` |
| Check a link | `link.validate` |
| Data views for plugins | `view.from_output`, `view.kinds`, `view.validate` |
| Install and manage plugins | `plugin.activate`, `plugin.cleanup`, `plugin.disable`, `plugin.info`, `plugin.install`, `plugin.link`, `plugin.list`, `plugin.logs`, `plugin.pane`, `plugin.remove`, `plugin.resolve_link`, `plugin.stage`, `plugin.unlink` |
| The plugin marketplace | `market.index`, `market.install`, `market.list`, `market.unpin` |
| List feature packs | `packs.list` |
| Declare your own command-line or MCP tools | `tool.call`, `tool.discover`, `tool.list`, `tool.register`, `tool.remove` |
| Describe Seyal to an external interface. Experimental | `bridge.install`, `bridge.manifest`, `bridge.uninstall` |
| Commands for the pane and multiplexer compatibility shims | `compat.call`, `compat.input`, `compat.read`, `compat.verbs` |
| Check for a newer release and verify a download | `update.channel`, `update.check`, `update.verify` |
| A redacted report for support | `diagnostics.bundle` |
| State files and rollback | `state.info`, `state.rollback` |
| Keep the Mac awake, and Seyal’s own processor use | `power.keep_awake`, `power.report`, `power.status` |
