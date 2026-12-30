---
title: Product overview
description: What Seyal is for, what it includes, and where it stops.
---

Seyal is for people who run several long-lived terminal tasks at once, such as a coding agent in one pane, tests in another, and an interactive shell for yourself, and who want to leave and return without losing them.

## The problem it solves

Terminal tabs end with their window, and it is hard to tell which of several panes is waiting on you. Seyal splits the two jobs apart. A **background service** owns the shells. The **window** is a native client of that service. Keep the service running to return to the same shells when you reopen the window.

![Seyal with a tab of two split terminal panes in a demo project and the Changes panel](/images/release-2026-12-16/workspace-and-changes.png)

*A sample project in the development build (not release 2026.12.16) at commit 3c2cfb6a8: tabs and panes on the left, two split panes in the middle, and changed files with a diff on the right. Rendered offscreen by the scene runner; the sample is synthetic.*

## What you can do

[Release status](/help/release-status/) lists what has been verified and what has not.

- **Keep shells alive.** Close the window and reopen it to return to the same running shells while the service stays up. With layout restore enabled, restarting the service brings the layout back with fresh shells. [Session state](/terminal/session-state/)
- **Arrange work.** Workspaces, tabs, and split panes, with a navigable workspace tree. [Layouts](/terminal/layout/)
- **Find a command.** Press **Cmd+Shift+P** to search the action palette. [Keyboard](/start/keyboard/)
- **See what needs you.** Look for waiting agents in the sidebar or under the bell. **Cmd+J** jumps to the next blocked agent. It also visits panes with pending requests. [Notifications](/terminal/notifications/)
- **Hand work between agents.** One agent can ask another for a review, give a task to a worker in its own checkout, and read the result. You can watch and take over any pane. [Coordinate agents](/agents/coordination/)
- **Connect to machines.** Open an SSH address or a saved host with Quick Connect (**Cmd+Shift+K**), and keep forwards, keys and Kubernetes contexts in one view. [Connect to machines](/terminal/connecting-machines/)
- **Review changes.** Show changed files and a diff beside the terminal in a Git checkout. [Worktrees and diffs](/terminal/git-review/)
- **Script it.** Call runtime actions with `seyal --ctl` or the local socket. MCP clients get access according to their grant. [CLI](/reference/cli/)

![Seyal activity view with one agent blocked, one working, and one finished](/images/release-2026-12-16/agent-activity.png)

*Activity view of the development build (not release 2026.12.16) at commit 3c2cfb6a8, rendered offscreen by the scene runner with synthetic agents. It shows the interface, not a recording of a live agent.*

## Limits to know before you install

| Area | Today |
| --- | --- |
| Platform | Apple Silicon macOS. Intel Macs, Linux desktop, and Windows have no supported desktop build. |
| Remote | Local only. There is no remote network transport. Saved SSH hosts and Kubernetes are experimental. |
| Agents | Seyal runs the agent CLIs you install. Claude Code, Codex and OpenCode were checked in live runs on one Mac. Others have not been run live. |
| Accessibility | An accessibility tree exists, but it has not been tested with a screen reader. |
| Updates | Seyal can check for a newer release when you ask. It never downloads or installs one. |

## Where to go next

- [Install Seyal](/start/install/) and follow the [quick start](/start/quick-start/).
- Check [platform support](/help/platforms/), [release status](/help/release-status/), and [updates](/help/updates/).
- Get [support](/help/support/). Report vulnerabilities privately through the [security policy](https://github.com/seyal-org/seyal/blob/main/SECURITY.md).
- Read the [source and license](https://github.com/seyal-org/seyal). Developer internals live in the repository’s `docs/` directory and are not part of this site.
