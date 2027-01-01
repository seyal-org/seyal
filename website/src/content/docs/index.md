---
title: Seyal documentation
description: A native terminal for Apple Silicon Macs for everyday command-line work. Sessions keep running when you close the window, and agents are optional.
---

**Status:** for Apple Silicon Macs, signed and notarized, in a stable and a beta channel. [Install Seyal](/start/install/) or [read what has been verified](/help/release-status/).

Keep the background service running to return to the same shells after closing the window. See [session state](/terminal/session-state/).

## Pick your path

<div class="docs-jump-grid">

- [Quick start](/start/quick-start/)\
  Run a command, split a pane, find an action, and close and reopen the window without losing your shell.
- [Work in the terminal](/terminal/workflows/)\
  Split panes, search scrollback, move running terminals, and see Git changes beside your shell.
- [Run coding agents](/agents/)\
  Start an installed agent in a pane and jump to it when it needs input.
- [Let agents work together](/agents/coordination/)\
  Hand a task to another agent, wait for its result, and review it in its own checkout.
- [Connect to machines](/terminal/connecting-machines/)\
  Open SSH hosts and Kubernetes contexts beside your local shells.
- [Automate from scripts](/reference/cli/)\
  Drive the same actions from the CLI, socket API, or MCP, with or without a window.
- [Customize Seyal](/configure/customize/)\
  What you can change in the Settings window, what only the config file can do, and how to check, reload and reset it.
- [Fix a problem](/help/troubleshooting/)\
  Recover from launch, connection, and configuration problems, or [report an issue](/help/support/).

</div>

## Keys you'll use first

| Task | macOS default |
| --- | --- |
| Open the action palette | `Cmd+Shift+P` |
| Split right / down | `Cmd+D` / `Cmd+Shift+D` |
| New tab | `Cmd+T` |
| Search terminal scrollback | `Cmd+F` |
| Jump to a blocked agent | `Cmd+J` |
| [Undo a pane close](/terminal/session-state/) (a closed tab too: **Not in release 1.0.0**) | `Cmd+Shift+T` |

Choose **Keyboard Shortcuts…** in the palette (**Cmd+Shift+P**) to see your effective bindings. See [all keyboard shortcuts](/start/keyboard/).

:::note[Apple Silicon Macs only]
Intel Macs, Linux desktop, and Windows have no supported desktop build. Seyal has no remote network transport yet. [See the evidence and current limits](/help/release-status/).
:::

![Seyal with a tab of two split terminal panes in a demo project and the Changes panel showing a Git diff](/images/release-1-0-0/workspace-and-changes.png)

*Tabs and panes on the left, two split panes, and the Changes panel. A synthetic sample project, rendered offscreen by the scene runner on macOS from commit 3c2cfb6a8, shortly before this release. Small details can differ.*

## Start in five minutes

1. [Read the install guide](/start/install/): check your Mac, pick a channel, and install.
2. [Follow the quick start](/start/quick-start/): run a command, split the pane, find an action, and close and reopen the window without losing your shell.
3. [Learn the workspace model](/start/concepts/): workspaces, tabs, panes, and what keeps running.

New to Seyal? Read the [product overview](/start/overview/) first.

## What to trust

Pages describe what Seyal does today. Anything planned lives on the [release status](/help/release-status/) page, not in the guides. Release status links each claim to its evidence.

These guides were checked against 1.0.0. A feature added after that beta says **Not in release 1.0.0** beside it. If you run that beta or an older one, you do not have it. See [what was added since](/help/release-status/#added-after-this-release).

For your assistant, use the [agent guide](/agents/agent-guide/) ([Markdown](/raw/agents/agent-guide.md)).
