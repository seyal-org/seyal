---
title: Add Seyal support to an agent
description: Report agent lifecycle changes from a process running in a Seyal pane.
---

An agent can report its state from inside a Seyal-managed terminal. Use the pane's supplied CLI and identity so the report applies to the same terminal the user sees.

## Report state from a pane

In release 2026.12.16 every agent that Seyal starts gets environment variables including `SEYAL_AGENT_NAME`, `SEYAL_AGENT_TOKEN` and `SEYAL_AGENT_REPORT`. Append one JSON line per change to the report file:

```sh
printf '{"token":"%s","seq":%s,"state":"%s","message":"%s"}\n' \
  "$SEYAL_AGENT_TOKEN" 1 working "writing the change" >> "$SEYAL_AGENT_REPORT"
```

Use a rising `seq`. Report `blocked` when you need input or approval, `done` when the work finishes, and `idle` when ready for another prompt. The token identifies your agent only, so never print or log it. A runnable example is [Run two agents side by side](/agents/side-by-side/).

`SEYAL_CLI` is **not** set in this release, so an example that depends on it does nothing. Without the file channel you can still call `seyal --ctl agent.report '{"agent":"NAME","state":"working"}'` from the same machine.

Seyal shows what it observes as well as what you report. A question still visible on screen keeps the pane marked as needing the user until the screen changes.

## Verify in the user interface

Run the agent in a pane, trigger a lifecycle transition, and run `seyal --ctl agent.list` from a separate shell. Confirm that the state and source apply to the intended agent. A reported state is a claim. The user can open the pane to inspect the actual prompt or result.

If you want Seyal to recognize the agent without a reporter, see [detection manifests](/agents/#detection-manifests-and-labels). For scoped tool access in the other direction, see [MCP](/reference/mcp/).

**Not in release 2026.12.16.** Append reports to the plain file in Seyal’s private report directory. If the path points to a link, a FIFO or a file owned by another user, Seyal closes the file channel for that agent. In-band reports and screen observation still apply. The `message` field holds status text. Seyal masks recognized secrets, strips control characters and limits it to 1000 bytes. Use `reply` on a stamped report for the turn’s answer.
