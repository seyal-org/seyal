---
title: "Quick start"
description: "Run a command, split a pane, find an action, and return to a live shell after closing the window."
---

This takes about five minutes once Seyal opens after [installing it](/start/install/); the current build may not open on a downloaded copy. Each step says what you should see.

## 1. Open Seyal and run a command

Open Seyal and run this in a pane:

```sh
printf 'Seyal is ready\n'
```

You should see `Seyal is ready` in the pane.

## 2. Split the pane

Press **Cmd+D** to split right, or **Cmd+Shift+D** to split down. Click the new pane and run `pwd`. Each pane is its own shell. Press **Cmd+T**, or the **+** next to the tabs, for a new tab.

## 3. Find an action by name

In release 2026.12.16, press **Cmd+Shift+P**, type `pane.split`, and press **Enter** on that row. Type the pane ID, then the direction (`right` or `down`, for example), pressing **Enter** after each. Press **Enter** at each remaining optional prompt to use its default. Find the pane ID with `seyal --ctl layout.get`. Use the shortcuts in step 2 for an immediate split, or press **Esc** to leave the palette.

On the development branch, **Split Pane** and **Split Pane Down** run at once. Press **Tab** in the palette to include advanced commands. (**Not in release 2026.12.16**) See [keyboard shortcuts](/start/keyboard/).

## 4. Close the window and come back

In either pane, run:

```sh
export SEYAL_QUICKSTART=ready
```

On the development branch, set `quit.behavior = "keep"` to keep shells running when you close or quit the window, or choose **Keep running in background and close** if prompted on close. (**Not in release 2026.12.16**)

Close the window with the red close button, then open Seyal again. In the same pane, run:

```sh
printf '%s\n' "$SEYAL_QUICKSTART"
```

Seeing `ready` means you returned to the same live shell. In release 2026.12.16, closing the window leaves the shells running in the background service. **Cmd+W** closes a pane. You can usually undo that briefly if the tab stays open and its layout is unchanged.

If the service stops, reopening with layout restore enabled brings back the layout with fresh shells. The variable is gone. See [session state](/terminal/session-state/).

## 5. Check the command-line tool

```sh
seyal --ctl session.list
seyal --ctl config path
```

The first lists your live terminal sessions. The second prints the config file location, even if the file does not exist yet. On a manual install, use the full path from [Install Seyal](/start/install/#option-2-download-the-archive).

## 6. Optional: run a coding agent

In a pane, start a coding agent you’ve already installed and signed in to. In release 2026.12.16, the bell opens an eligible pending request first. Otherwise it lists recognized agents that are blocked or finished. Press **Cmd+J** to jump to the next blocked agent.

On the development branch, a finished turn appears in the inbox’s **Done** group only while its alert is unread. Core raises the alert on a Working-to-Idle transition when the idle state was reported or the preceding work lasted at least three seconds. The inbox lists an eligible unread turn alert only while its agent remains idle; seeing or clearing the alert removes it. Set `ui.toasts = "all"` to see pop-ups for finished turns when alerts are routed to the app. (**Not in release 2026.12.16**)

Read the pane itself when the agent’s status matters. Live sessions with Claude Code and Codex have not been verified in this release. See [agents](/agents/).

In a Git checkout, press **Cmd+Shift+G** to see changed files and their diff beside your terminal. If the panel is closed and the right-panel button fits in the top bar, you can use that button to open Changes. The window must be wide enough to show the panel.

## If something didn’t work

- macOS blocked the app: the build is not notarized. See the signing limits in [Install Seyal](/start/install/).
- `seyal: command not found`: Homebrew adds it. For a manual install, use the app’s full path.
- A shortcut did nothing: click into the pane first, then use **Cmd+Shift+P** and search for the action by name.
- More: [troubleshooting](/help/troubleshooting/).

You can also ask your assistant to walk you through with the [agent guide](/agents/agent-guide/) ([Markdown](/raw/agents/agent-guide.md)).

Next, [learn the workspace model](/start/concepts/), [give a task its own Git checkout](/terminal/git-review/), or [coordinate a second agent](/agents/coordination/).
