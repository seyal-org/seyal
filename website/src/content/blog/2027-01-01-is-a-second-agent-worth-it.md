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

**Searching in many directions at once: 90% better.** Research compared one agent with a lead agent and several helpers on research questions. The group did 90% better. Searching side by side also cut the time for complex questions by up to 90%.

Use it when you ask things like "where in this project do we handle refunds, and what depends on it?" Give each agent one part of the project.

**Having someone else write the tests: 88% correct, up from 61%.** In another study, one agent first wrote both the code and its tests. Then a separate agent wrote the tests. Correct tests went from 61% to 88%, and solved coding problems from 71% to 80%.

The reason is easy to recognise. If you test your own code, you test what you thought of. Somebody else thinks of something different.

## Where one agent is enough

**Small changes, and steps that depend on each other.** Research also shows that most coding work splits less easily than a search does. If step two needs the result of step one, a second agent only waits, and one agent can do just as well.

**When cost matters more than time.** Groups of agents used about 15 times as many tokens as a normal chat. A single agent used about 4 times as many.

## A simple test

Ask yourself two questions.

1. Can I describe the second job without mentioning the first agent's progress?
2. Would I want a different person to do it?

Two times yes: use a second agent. Reviews, tests, searching a large project and comparing two ideas usually pass. Renaming a function does not.

## How to do it in Seyal

Tell the agent you are working with, in plain words:

> Ask a second agent to write tests for this from the description. Do not show it your code.

The second agent opens in its own tab, and the result comes back to the first. You can watch both, and answer when one of them has a question. [Agents working together](/blog/agents-working-together-in-panes-you-can-see/) walks you through it.

[Download Seyal](/download/) and try it with two.
