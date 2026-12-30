---
title: Is a second agent worth it?
description: Research shows clear gains from several agents on some jobs, and none on others. Here is how to tell which kind of job you have.
date: 2027-01-01
checked_at: d6d7ae573f51b20cf644ba78edcc16fbfa86bc1a
author: Seyal maintainers
tags:
  - guides
sources:
  - website/src/content/docs/agents/coordination.md
draft: false
---

More agents sound like more work done. Sometimes that is true. The research is useful because it shows when, so you can spend a second agent where it pays off.

## Where several agents win

**Searching in many directions at once.** Anthropic compared one agent with a lead agent and several helpers on its own research tests. The group did [90.2% better](https://www.anthropic.com/engineering/multi-agent-research-system). Running searches side by side also cut the time for complex questions by up to 90%.

Use it when you ask things like "where in this project do we handle refunds, and what depends on it?" Give each agent one part of the project.

**Having someone else write the tests.** In the [AgentCoder study](https://arxiv.org/abs/2312.13010), one agent first wrote both the code and its tests. Then the work was split between two. With separate agents, solved problems on a standard set went from 71.3% to 79.9%. The tests got better too: 87.8% of them were correct, up from 61.0%.

The authors' reason is easy to recognise. If you test your own code, you test what you thought of. Somebody else thinks of something different.

## Where one agent is enough

**Small changes, and steps that depend on each other.** The same Anthropic article says that most coding work splits less easily than research. If step two needs the result of step one, a second agent only waits. Other studies of coding work have found one agent doing as well as a group, or better.

**When cost matters more than time.** Anthropic saw groups of agents use about 15 times as many tokens as a normal chat. A single agent used about 4 times as many.

## A simple test

Ask yourself two questions.

1. Can I describe the second job without mentioning the first agent's progress?
2. Would I want a different person to do it?

Two times yes: use a second agent. Reviews, tests, searching a large project and comparing two ideas usually pass. Renaming a function does not.

## How to do it in Seyal

Tell the agent you are working with, in plain words:

> Ask a second agent to write tests for this from the description. Do not show it your code.

The second agent opens in its own tab, and the result comes back to the first. You can watch both, and answer when one of them has a question. [Agents working together](/blog/agents-working-together-in-panes-you-can-see/) walks you through it.
