---
title: Add Seyal support to an agent
description: Report agent lifecycle changes from a process running in a Seyal pane.
---

An agent can report its state from inside a Seyal-managed terminal. Use the pane's supplied CLI and identity so the report applies to the same terminal the user sees.

## Report state from a pane

Seyal can provide `SEYAL_CLI` in a pane when a compatible executable is available. Invoke it from the agent's lifecycle handler. For example, when a prompt begins:

```sh
if [ -n "${SEYAL_CLI:-}" ]; then
  "$SEYAL_CLI" agent report working
fi
```

Report `blocked` when you require input or approval, `done` when the work finishes, and `idle` when the agent is ready for another prompt. Keep the environment supplied to your process intact when invoking the reporter. Treat pane tokens as credentials and keep them out of logs.

## Verify in the user interface

Run the agent in a pane, trigger a lifecycle transition, and run `seyal --ctl agent.list` from a separate shell. Confirm that the state and source apply to the intended agent. A reported state is a claim. The user can open the pane to inspect the actual prompt or result.

If you want Seyal to recognize the agent without a reporter, see [detection manifests](/agents/#detection-manifests-and-labels). For scoped tool access in the other direction, see [MCP](/reference/mcp/).
