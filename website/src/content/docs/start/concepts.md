---
title: Concepts
description: Learn how workspaces, tabs, and panes organize your terminals, and what keeps running after you close the window.
---

A Seyal window shows your workspaces and terminals. The background service owns the running shells, so you can close the window and pick up where you left off.

## How terminals are organized

<div class="docs-hierarchy">
  <strong>Workspace</strong> · Project or task
  <ol>
    <li>
      <strong>Tab</strong> · One layout of panes
      <ol>
        <li>
          <strong>Pane</strong> · A view of a terminal
          <ol>
            <li><strong>Terminal session</strong> · The running shell or program</li>
          </ol>
        </li>
      </ol>
    </li>
  </ol>
</div>

For example, a workspace called **API** could have a **Development** tab split between a coding agent and a shell for tests, plus a **Logs** tab for the running server. You can [move a terminal to another tab](/terminal/layout/#move-a-running-terminal) while its program keeps running.

## What stays running

Closing the window leaves your shells running in the background service. Closing a pane and confirming ends its shell. After a service restart, Seyal can restore the layout and working directories with fresh shells. [See what happens when you close, quit, or restart Seyal](/terminal/session-state/).

A **service session** has its own layout and terminal sessions. To keep a separate environment for work, open a named session with `seyal --session work`. [List and target named sessions from the CLI](/reference/cli/).

## Agents, jobs, and actions

A [coding agent](/agents/) runs as a program in a terminal. Seyal can show its status when it recognizes the agent or receives a status report. A **job** is a command started through the runtime's job actions, with its own output and exit status.

The action palette, CLI, socket API, and MCP all expose runtime actions. Requirements depend on the action. Taking a screenshot needs a window, while listing sessions works [from a headless runtime](/reference/headless/).
