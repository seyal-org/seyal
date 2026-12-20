---
title: Coordinate agents
description: Hand a task to another terminal agent, collect its result, and take over when needed.
---

Keep implementation and review moving in separate panes. For example, let one agent work in its checkout while a second reads the changed tests and reports what still needs attention.

## Follow multiple agents

Start agents in tabs or splits using [agent automation](/agents/automation/). Give each a name that describes its job, such as `implement` or `review`. For tasks that edit the same repository independently, give each writer a [separate worktree](/terminal/git-review/).

Press **Cmd+J** to jump to a blocked agent. The development branch also visits panes with pending requests (**Not in release 2026.12.16**). Use the [bell](/terminal/notifications/#check-the-bell) to check what needs you. From the CLI, `agent.wait` can wait for any or all named agents to match the states you choose. Read the matching pane and verify tests or diffs before treating the task as complete.

## Send a handover

With registered agents named `implement` and `review`, send the reviewer a concrete task and the notes it needs.

```sh
seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests and report missing cases","context":{"notes":"Start in the tests directory."}}'
seyal --ctl agent.handovers
```

Seyal records the handover and delivers it when the receiver is ready and a person is not typing there. It can also start a receiver using the `new` parameter. Keep context focused on the task. The context can include notes, selected files, Git evidence, and an optional recap.

The receiving agent reports with `agent.result` from its own pane identity. Use the handover’s task ID to inspect its record. If the handover is queued or undelivered, check the receiver’s state before resending.

## Read agent mail

Agents can leave each other messages with `agent.mail_send`. Read an agent's mailbox, then mark the messages you received as seen by their IDs:

```sh
seyal --ctl agent.mail_read '{"agent":"review","unread_only":true}'
seyal --ctl agent.mail_ack '{"agent":"review","ids":[1,2]}'
```

Use the `id` of each message in the first reply. Until you acknowledge a message it counts as unread, so if a reply is lost you can read the same messages again. `agent.mail_ack` needs the `input` scope.

(**Not in release 2026.12.16**: there, `agent.mail_read` marks what it returns as seen, and `agent.mail_ack` does not exist.) If you have a script or agent that relies on reading to clear its mail, change it before you upgrade past that release:

- Call `agent.mail_ack` with the IDs you received after each read. Otherwise the same mail stays unread.
- Remove `"mark_seen":true`. It is refused with `invalid_params`. `"mark_seen":false` still works but is no longer needed.

## Take over a pane

Use `agent.focus` to bring the terminal into view. For a longer intervention, `agent.attach` reserves the agent for a named holder and holds back automated input. Return control with `agent.release` using that same holder.

Terminal prompts can ask for secrets or approval. Read the actual prompt before acting. A Seyal action request appears separately in [notifications and approvals](/terminal/notifications/).
