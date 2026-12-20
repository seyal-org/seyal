---
title: Concepts
description: Learn how workspaces, tabs, and panes organize your terminals, and what keeps running after you close the window.
---

A Seyal window shows your workspaces and terminals. The background service owns the shells. If you keep it running, you can reopen the window and pick up where you left off.

## How terminals are organized

<div class="docs-hierarchy">

- **Workspace** · Project or task
  - **Tab** · One layout of panes
    - **Pane** · A view of a terminal
      - **Terminal session** · The running shell or program

</div>

For example, a workspace called **API** could have a **Development** tab split between a coding agent and a shell for tests, plus a **Logs** tab for the running server. You can [move a terminal to another tab](/terminal/layout/#move-a-running-terminal) while its program keeps running.

## What stays running

In release 2026.12.16, closing a window connected to the background service leaves its shells running. On the development branch, `quit.behavior` controls whether to keep the service running, ask, or stop it. (**Not in release 2026.12.16**) Closing a pane can keep its shell briefly for undo if its tab stays open and unchanged. After a service restart, Seyal can restore the layout and working directories with fresh shells. See [session state](/terminal/session-state/).

A **service session** has its own layout and terminal sessions. To keep a separate environment for work, open a named session with `seyal --session work`. [List and target named sessions from the CLI](/reference/cli/).

## Agents, jobs, and actions

A [coding agent](/agents/) runs as a program in a terminal. Seyal can show its status when it recognizes the agent or receives a status report. A **job** is a command started through the runtime's job actions, with its own output and exit status.

The action palette, CLI, socket API, and MCP all expose runtime actions. Requirements depend on the action. Taking a screenshot needs a window, while listing sessions works [from a headless runtime](/reference/headless/).
