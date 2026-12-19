---
title: Coordinate agents
description: Hand a task to another terminal agent, collect its result, and take over when needed.
---

Keep implementation and review moving in separate panes. For example, let one agent work in its checkout while a second reads the changed tests and reports what still needs attention.

## Follow multiple agents

Start agents in tabs or splits using [agent automation](/agents/automation/). Give each a name that describes its job, such as `implement` or `review`. For tasks that edit the same repository independently, give each writer a [separate worktree](/terminal/git-review/).

Use the bell or **Cmd+J** to jump to blocked work. From the CLI, `agent.wait` can wait for any or all named agents to match the states you choose. Read the matching pane and verify tests or diffs before treating the task as complete.

## Send a handover

With registered agents named `implement` and `review`, send the reviewer a concrete task and the notes it needs.

```sh
seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests and report missing cases","context":{"notes":"Start in the tests directory."}}'
seyal --ctl agent.handovers
```

Seyal records the handover and delivers it when the receiver is ready and a person is not typing there. It can also start a receiver using the `new` parameter. Keep context focused on the task. The context can include notes, selected files, Git evidence, and an optional recap.

The receiving agent reports with `agent.result` from its own pane identity. Use the handover’s task ID to inspect its record. If the handover is queued or undelivered, check the receiver’s state before resending.

## Read a child's or parent's reply

**Not in release 2026.12.16.** An agent that reports the end of its turn with `reply` (Claude Code's `Stop` hook sends its last message this way) leaves that reply in its thread, masked and at most 8 KiB. `agent.prompt` with `wait` returns it as `reply`, labelled `reported`, and a parent reads a child's replies with `thread.get {"agent":"child","role":"reply"}`. The child can read back only its direct parent's last reply, with `thread.get {"agent":"parent","role":"reply","limit":1}`, and nothing else of the parent. A reply is what the agent said, not proof the work is correct: check tests and diffs.

## Take over a pane

Use `agent.focus` to bring the terminal into view. For a longer intervention, `agent.attach` reserves the agent for a named holder and holds back automated input. Return control with `agent.release` using that same holder.

Terminal prompts can ask for secrets or approval. Read the actual prompt before acting. A Seyal action request appears separately in [notifications and approvals](/terminal/notifications/).
