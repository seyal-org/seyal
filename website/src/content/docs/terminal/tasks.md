---
title: Track and verify work
description: Give agent work a durable task, run verification in its checkout, and record a review of the exact result.
---

Use a Seyal task when a terminal’s scrollback is too little context for the next person. A task can hold the goal, checkout, claim, progress, and evidence for review. Use the following runtime actions from the [CLI](/reference/cli/) or an authorized [MCP client](/reference/mcp/).

## Record and claim a task

Use an existing checkout path. Copy the returned task ID for later commands.

```sh
seyal --ctl task.create '{"title":"Add parser tests","prompt":"Cover invalid input and document the expected errors.","worktree":"/absolute/path/to/checkout"}'
seyal --ctl task.list
```

Once you have the task ID, claim it and move it into progress. A live claim prevents another worker from taking it at the same time.

```sh
seyal --ctl task.claim '{"id":"TASK_ID","holder":"implementer"}'
seyal --ctl task.stage '{"id":"TASK_ID","stage":"doing","actor":"implementer"}'
```

Use `task.block` to record what is missing. `task.get` shows the task’s journal and current claim.

## Run verification in the checkout

A person with approval scope sets the command with `verify.configure`. Check the active command with `verify.get` before running it. When the change is ready to test, move the task to `verify` with the same holder name.

```sh
seyal --ctl task.stage '{"id":"TASK_ID","stage":"verify","actor":"implementer"}'
seyal --ctl verify.get
seyal --ctl task.verify '{"id":"TASK_ID"}'
seyal --ctl review.summary '{"id":"TASK_ID"}'
```

Verification executes in the task’s worktree and records evidence for that tree. After a pass, the holder can move the task to the review stage. If the files change afterward, run the checks again before relying on the result.

## Review the result

Use `review.link` to attach a test job or registered artifact, then inspect the changes and evidence with `review.summary`. A reviewer records a decision through `review.decide`, bound to the exact tree they reviewed. The task holder cannot approve their own task. The review records the decision. Publishing is a separate [Git workflow](/terminal/git-review/#finish-the-task).

For larger efforts, use `work.create` and `work.link` to keep related tasks, agents, checkouts, and artifacts together. Use `work.search` to find them when you return.
