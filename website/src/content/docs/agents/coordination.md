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

## Take over a pane

Use `agent.focus` to bring the terminal into view. For a longer intervention, `agent.attach` reserves the agent for a named holder and holds back automated input. Return control with `agent.release` using that same holder.

Terminal prompts can ask for secrets or approval. Read the actual prompt before acting. A Seyal action request appears separately in [notifications and approvals](/terminal/notifications/).
