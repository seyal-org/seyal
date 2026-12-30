---
title: Agents working together, in panes you can see
description: How one agent in Seyal hands work to another, waits for the answer and builds on it, while you can read, stop or take over every pane.
date: 2027-01-01
checked_at: d6d7ae573f51b20cf644ba78edcc16fbfa86bc1a
author: Seyal maintainers
tags:
  - engineering
sources:
  - website/src/content/docs/agents.md
  - website/src/content/docs/agents/coordination.md
  - docs/design/agent-orchestration-completion.md
  - docs/design/agent-recording.md
  - docs/performance.md
draft: false
---

Many of us already run more than one agent. One writes a change in the first tab, another looks at a failing test in the second, and a third reviews. The agents do the work. We do the running around: copying a finding from one tab to the next, checking who has stopped, and remembering which question is waiting for an answer.

Seyal can do the running around. An agent in one pane can give a task to an agent in another pane, wait for the result and carry on. You keep the part that matters: you can see what each agent is doing, answer the questions that need a person, and take over at any point.

This post explains how it works, what we tried with real agents, and what we have not proven yet.

## A team is just panes

Seyal has no chat room for agents and no built-in boss. A team is a set of ordinary terminals. The agent that hands out work is called the lead, but it is only an agent in a pane, using the same command-line tool you have. Any agent can be the lead. So can you.

That choice has a practical effect. By default, a worker runs its normal interface in a visible pane. You can scroll up to see what it did. You can type into it. A worker can also run without a terminal, if its profile supports that. Its work and replies then appear in the Activity panel. If you never want agents to talk to each other, nothing changes for you: the terminal works the same without it.

## One task, start to finish

Say you want a second agent to write tests while the first keeps working. From the project folder:

```sh
seyal --ctl agent.task '{
  "new": {"kind": "codex", "name": "tests", "cwd": "'"$PWD"'"},
  "worktree": true,
  "task": "Write tests for the date parser. Report which cases fail."
}'
```

Seyal starts the worker in its own Git worktree, so two agents never write in the same folder by accident. The worktree starts from a commit, so commit anything the worker needs first. The call returns a task ID such as `t1`, and Seyal delivers the task once the worker is ready for input.

```sh
seyal --ctl agent.await '{"tasks":["t1"]}'
```

This returns when the task has finished, and also when the worker is stuck on a question. After a minute it returns anyway and lists the task as pending, so you call it again to keep waiting. The lead does not need to look at the worker's screen and guess.

To build on the answer, give the same worker a follow-up with `thread`, or pass one worker's result to another with `context.results`. To hold a task until others are done, use `after`. The [coordination guide](/agents/coordination/) has the full set.

You do not have to type any of this. Connect your agent to Seyal, ask for a second agent in plain words, and it can make these calls itself. Your agent may ask you to approve the Seyal tools first. In the app, **New Agent Task** and **Hand Off Work** do the same from a form.

## The parts we were careful about

Starting a second agent is easy. The trouble is in what happens around it, and most of our work went there.

**Your typing comes first.** If you have half a sentence in the input box of an agent Seyal recognises, Seyal holds the delivery. It does not add its text to yours, and it does not clear what you wrote.

**Not sure means no.** Seyal delivers a task only when it recognises that the agent is ready. If it does not recognise the screen, it waits, and then says that it gave up. It does not type and hope.

**One task is delivered once.** A lead can repeat a request safely by giving it a `request_id`. The repeat returns the original task and sends nothing new. If Seyal cannot tell whether a delivery arrived, it says so instead of sending it again.

**A finished turn is not a correct answer.** An agent that says "done" has made a claim. You can attach a check, such as your test command. On macOS, Seyal runs it against a fixed copy of the worker's files with no network, and reports the outcome next to the claim.

**Permission stays with you.** When a worker asks to run something, the question shows up in the sidebar and the bell. A lead cannot approve it. You can let Seyal answer one exact kind of prompt for you, with a rule in your settings or a grant that expires. Seyal also limits how many workers an agent may start before it has to ask.

## What we tried

We tested with real, signed-in agents on one Mac, on builds from December 28, 2026. These were scripted trials: we wrote the tasks in advance and limited each lead to them. They show that the handovers work. They do not show how well an agent plans a team on its own.

Claude Code and Codex each took the lead. Each one looked up which workers were available, gave separate tasks to a Codex worker and a Claude Code worker in their own worktrees, waited for both, and passed a result from one to the other for a follow-up. In another run, a Codex lead worked with a Codex worker in a terminal and an OpenCode worker running without one, and combined both findings.

Then we repeated it. Ten runs were planned, five with each lead. Nine passed at the first attempt. In the fifth, the worker gave the right count but wrapped it in an explanation, and our check wanted the exact text. A new run of that case passed. We count that as nine out of ten.

To see what happens with many workers, we used small stand-in programs instead of real agents. Waiting on 240 of them at once worked, and so did 1,000 tasks spread over 80 workers, with each task delivered exactly once.

## What we have not proven

- We have not run Gemini CLI, GitHub Copilot CLI, Amp, Pi, Droid or IBM Bob Shell as part of a live team. Seyal can start them, and it has rules for reading the Gemini and Copilot screens.
- Stopping a worker in the middle of its work is not always confirmed. When Seyal has no proof that the worker stopped, it reports the cancellation as unconfirmed and keeps its folder reserved.
- The stand-in numbers say nothing about cost or rate limits. Ten real agents use ten agents' worth of your plan.
- Checks on a worker's result need macOS.
- Seyal does not sandbox agents. They run as you, with your files.

For these reasons agent features are marked experimental on the [release status](/help/release-status/) page.

## Try it with two

Start small. Open an agent in one pane, and ask it to have a second agent review its change. Watch both panes. If the review is useful, keep it. If not, close the pane.

[Install Seyal](/start/install/), read [Run coding agents](/agents/), and tell us [what went wrong](https://github.com/seyal-org/seyal/issues). The recorded runs behind this post are in the [agent recording notes](https://github.com/seyal-org/seyal/blob/main/docs/design/agent-recording.md).
