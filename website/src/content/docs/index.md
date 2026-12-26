---
title: Seyal documentation
description: A native terminal for Apple Silicon Macs for everyday command-line work. Sessions keep running when you close the window, and agents are optional.
---

**Status:** public beta for Apple Silicon Macs; no stable release. [Install Seyal](/start/install/) or [read the release limits](/help/release-status/).

Keep the background service running to return to the same shells after closing the window. See [session state](/terminal/session-state/).

## Pick your path

<div class="docs-jump-grid">

- [Quick start](/start/quick-start/)\
  Run a command, split a pane, find an action, and close and reopen the window without losing your shell.
- [Work in the terminal](/terminal/workflows/)\
  Split panes, search scrollback, move running terminals, and see Git changes beside your shell.
- [Run coding agents](/agents/)\
  Start an installed agent in a pane and jump to it when it needs input.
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
| [Undo a pane close](/terminal/session-state/) | `Cmd+Shift+T` |

Press **Cmd+?** in Seyal to see your effective bindings. See [all keyboard shortcuts](/start/keyboard/).

:::caution[Public beta: Apple Silicon Mac only]
The [public beta](/start/install/) is ad-hoc signed and **not notarized**, so macOS is expected to block its first launch. The detailed evidence on this site describes the withdrawn v2026.12.16 candidate and development branch; it does not qualify the newer beta. Intel Macs, Linux desktop, and Windows have no supported desktop build. Seyal has no remote network transport yet. [See the evidence and current limits](/help/release-status/).
:::

![Seyal with a tab of two split terminal panes in a demo project and the Changes panel showing a Git diff](/images/release-2026-12-16/workspace-and-changes.png)

*The development build (not release 2026.12.16) at commit 3c2cfb6a8: tabs and panes on the left, two split panes, and the Changes panel. A synthetic sample project, rendered offscreen by the scene runner at 3840×2160.*

## Start in five minutes

1. [Read the install guide](/start/install/): check your Mac, learn the signing limits, and verify the public beta download.
2. [Follow the quick start](/start/quick-start/): run a command, split the pane, find an action, and close and reopen the window without losing your shell.
3. [Learn the workspace model](/start/concepts/): workspaces, tabs, panes, and what keeps running.

New to Seyal? Read the [product overview](/start/overview/) first.

## What to trust

Pages describe what Seyal does today. Behavior that is only on the development branch is marked **Not in release 2026.12.16**, and anything planned lives on the [release status](/help/release-status/) page, not in the guides. Release status links each claim to its evidence.

For your assistant, use the [agent guide](/agents/agent-guide/) ([Markdown](/raw/agents/agent-guide.md)).
