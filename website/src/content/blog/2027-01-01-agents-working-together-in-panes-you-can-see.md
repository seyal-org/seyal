---
title: Agents working together, in panes you can see
description: Let one agent write tests while another reviews. See who is working, who is done and who needs you, all in one Seyal window.
date: 2027-01-01
checked_at: d6d7ae573f51b20cf644ba78edcc16fbfa86bc1a
author: Seyal maintainers
tags:
  - guides
sources:
  - website/src/content/docs/agents.md
  - website/src/content/docs/agents/coordination.md
  - docs/design/agent-recording.md
draft: false
---

You ask an agent to change your checkout page. While it works, you wait. Then you ask it for tests, and you wait again. Then a review, then the docs. Each step is small, but you are in the middle of all of them.

With Seyal you can hand those steps to different agents at the same time. One makes the change. One writes the tests. One reviews. They pass results to each other, and you step in when a decision is yours.

![Four agents side by side in Seyal: the lead is fixing a bug, tests is done, review is working, and docs needs an answer](/images/blog/agents-together.png)

*One change, four agents. Tests is done, docs has a question. Sample content.*

## What you get

**Less waiting.** Tests, review and docs do not have to queue behind each other. While the lead fixes one thing, the others keep going.

**A second pair of eyes.** An agent that checks its own work tends to miss its own mistakes. In one study, a separate agent got 88% of the tests right, up from 61% when one agent did everything. It can even be a different product: let Codex review what Claude Code wrote.

**No more tab hunting.** The sidebar shows who is working, who is done and who needs you. Press **Cmd+J** to go straight to the next one waiting for an answer.

**No copy and paste.** The agent that asked for the work gets the result back. You do not carry findings from one window to another.

**Your files stay tidy.** Give each agent its own copy of the project, so two agents do not edit the same files. You look at each change before you keep it.

**You stay in charge.** Each agent works in its own pane. Read along, type into it, or stop it. If you are halfway through typing, Seyal holds the next task until you are done.

## Try it in two minutes

You need two agents that you already use and are signed in to, such as Claude Code and Codex. Seyal works with your own accounts.

1. Open your project in Seyal and start your first agent.
2. Ask it in plain words:

   > Ask a Codex agent to review this change. Tell me what it finds before you fix anything.

3. The reviewer opens in its own tab. Add "in a split" to your request to see them side by side. Your first agent waits for the answer and brings it back to you.

Your agent may ask for permission to use Seyal the first time. If you would rather start the second agent yourself, press **Cmd+Option+N** for **New Agent Task**, describe the work and choose who does it.

## Three good places to start

**Review before you commit.** "Ask another agent to look for bugs in this change. Only report, do not edit."

**Tests by someone else.** "Have a second agent write tests for the discount code from the description, without reading my solution first."

**Two answers to one hard bug.** "Ask two agents to find the cause of this crash, separately. Compare what they say."

Each of these splits cleanly, so the agents do not trip over each other. [Is a second agent worth it?](/blog/is-a-second-agent-worth-it/) shows which jobs gain the most, with the numbers.

## Start with two

Two agents are easy to follow and often enough. Each one uses your plan with its provider, so add a third when you have a job for it.

[Install Seyal](/start/install/), then read [Run coding agents](/agents/) for setup and [Coordinate agents](/agents/coordination/) when you want more.
