---
title: Concepts
description: Understand the relationship between a window, workspace, pane, and terminal session.
---

| Term | What it holds |
| --- | --- |
| Workspace | Tabs grouped around a project or task. |
| Tab | One arrangement of panes. |
| Pane | A view of a terminal session. |
| Terminal session | A shell or program with its own input and output. |
| Service session | A background runtime with its own layout and terminal sessions. It can have a name such as `work`. |

## Window and service

The window displays the service's terminals and sends it input. Closing the window allows the service to continue running. Closing a pane can end its shell. See [session state and restore](/terminal/session-state/) for the behavior after a service restart.

## Agent and job

A coding agent usually runs as a program inside a pane. Seyal can surface its state when it recognizes or receives a report from the agent. A job is a command started through the runtime's job actions, with its own output and exit status. See [agents](/agents/) and [everyday workflows](/terminal/workflows/).

## Where actions come from

The palette, CLI, socket API, and MCP expose actions from the runtime. Each surface has its own permissions and prerequisites. For example, a screenshot needs a window, while session listings also work headless.
