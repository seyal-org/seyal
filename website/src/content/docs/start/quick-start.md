---
title: "Quick start"
description: "Run a command, split a pane, find an action, and return to a live shell after closing the window."
---

This takes about five minutes once Seyal opens after [installing it](/start/install/). Each step says what you should see.

## 1. Open Seyal and run a command

Open Seyal and run this in a pane:

```sh
printf 'Seyal is ready\n'
```

You should see `Seyal is ready` in the pane.

**Not in release 1.0.0.** The first time you open a new profile, four cards sit at the bottom of the window: **Give an agent a task**, **Connect**, **Split this pane** and **Find anything**, each with its shortcut. Type as usual; typing goes to the terminal and leaves the cards open. Choose a card, or **Hide**, and they do not come back; to close them from the keyboard, run **Hide First Steps** in the palette. They stay out of the way of a pane that holds an agent, and a very small window shows none. Updating from an earlier release never shows them.

## 2. Split the pane

Press **Cmd+D** to split right, or **Cmd+Shift+D** to split down. Click the new pane and run `pwd`. Each pane is its own shell. Press **Cmd+T**, or the **+** next to the tabs, for a new tab.

## 3. Find an action by name

Press **Cmd+Shift+P**, type `split`, and press **Enter** on **Split Pane** or **Split Pane Down**. It runs at once. Type in the palette to find more commands. See [keyboard shortcuts](/start/keyboard/).

## 4. Close the window and come back

In either pane, run:

```sh
export SEYAL_QUICKSTART=ready
```

By default, `quit.behavior = "ask"` keeps idle shells running without a prompt. If something is still running and Seyal asks, choose **Keep running in background and close**. Set `quit.behavior = "keep"` to keep shells running without being asked.

Close the window with the red close button, then open Seyal again. In the same pane, run:

```sh
printf '%s\n' "$SEYAL_QUICKSTART"
```

Seeing `ready` means you returned to the same live shell. **Cmd+W** closes a pane. You can usually undo that briefly if the tab stays open and its layout is unchanged.

If the service stops, reopening with layout restore enabled brings back the layout with fresh shells. The variable is gone. See [session state](/terminal/session-state/).

## 5. Check the command-line tool

```sh
seyal --ctl session.list
seyal --ctl config path
```

The first lists your live terminal sessions. The second prints the config file location, even if the file does not exist yet. If you installed the beta, the command is `seyal-beta`. Type it wherever these guides show `seyal`. On a manual install, use the full path from [Install Seyal](/start/install/#install-with-homebrew).

## 6. Optional: run a coding agent

In a pane, start a coding agent you’ve already installed and signed in to. Click the bell or press **Cmd+Shift+B** to open the inbox. Press **Cmd+J** to jump to the next blocked agent or pane with a pending request.

A finished turn appears in the inbox’s **Done** group only while its alert is unread. Core raises the alert on a Working-to-Idle transition when the idle state was reported or the preceding work lasted at least three seconds. The inbox lists an eligible unread turn alert only while its agent remains idle; seeing or clearing the alert removes it. Set `ui.toasts = "all"` to see pop-ups for finished turns when alerts are routed to the app.

**Not in release 1.0.0.** When you come back after being away (30 minutes by default; change it with `ui.away_minutes`, or set `0` to turn it off), a card lists what needs you, what failed or finished meanwhile and what is still running. Choose a row to go to that agent. **Esc** or the first key you press closes it. A task that failed shows **Try Again** in the run summary; see [while you were away](/terminal/notifications/#while-you-were-away).

Read the pane itself when the agent’s status matters. Agent status is experimental: Seyal reads it from the screen or from the agent's own reports. See [agents](/agents/).

In a Git checkout, press **Cmd+Shift+G** to see changed files and their diff beside your terminal. If the panel is closed and the right-panel button fits in the top bar, you can use that button to open Changes. The window must be wide enough to show the panel.

## If something didn’t work

- macOS blocked the app: releases are signed and notarized, so do not bypass the warning. Delete the download, get it again from the [official releases page](https://github.com/seyal-org/seyal/releases), [verify the checksum](/start/install/), and report it.
- `seyal: command not found`: Homebrew adds it. For a manual install, use the app’s full path.
- A shortcut did nothing: click into the pane first, then use **Cmd+Shift+P** and search for the action by name.
- More: [troubleshooting](/help/troubleshooting/).

You can also ask your assistant to walk you through with the [agent guide](/agents/agent-guide/) ([Markdown](/raw/agents/agent-guide.md)).

Next, [learn the workspace model](/start/concepts/), [give a task its own Git checkout](/terminal/git-review/), or [coordinate a second agent](/agents/coordination/).
