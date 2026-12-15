---
title: "Quick start"
description: "Create a split, run a command, and return to a live shell."
---

## Walk through setup with an agent

> Follow the Seyal agent guide linked from the docs. Check my platform and how Seyal was installed. Help me open the app, create my first split, and verify that my shell survives closing the window. Explain any changes to permissions or agent configuration before making them.

[Read the agent guide](/agents/agent-guide/) · [Raw Markdown](/raw/agents/agent-guide.md)

## Verify your first terminal

1. At the prompt, run `printf 'Seyal is ready\n'`. The text should appear in the pane.
2. Press **Cmd+D** to split right. Click the second pane and run `pwd`.
3. In either pane, run `export SEYAL_QUICKSTART=ready`. Close the window using its red close button and reopen Seyal. Return to that pane and run `printf '%s\n' "$SEYAL_QUICKSTART"`. Seeing `ready` confirms you returned to the same live shell.

**Cmd+W** asks to close the pane and can end its shell. Use the window close button when you want to leave the shell running.


## Open your project

Change to your project directory, then press **Cmd+T** for a new tab or **Cmd+Shift+D** to split down. Use separate panes for your shell, test output, and an [installed coding agent](/agents/). Try **Cmd+Shift+P** to find actions by name.

Next, learn [the workspace model](/start/concepts/) and [keyboard shortcuts](/start/keyboard/).
