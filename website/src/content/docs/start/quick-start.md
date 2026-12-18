---
title: "Quick start"
description: "Run a command, split a pane, find an action, and return to a live shell after closing the window."
---

This takes about five minutes once Seyal opens after [installing it](/start/install/); the current build may not open on a downloaded copy. Each step says what you should see.

## 1. Open Seyal and run a command

Open Seyal. It starts a shell in your home folder. Run:

```sh
printf 'Seyal is ready\n'
```

You should see `Seyal is ready` in the pane.

## 2. Split the pane

Press **Cmd+D** to split right, or **Cmd+Shift+D** to split down. Click the new pane and run `pwd`. Each pane is its own shell. Press **Cmd+T**, or the **+** in the tab strip, for a new tab.

## 3. Find an action by name

Press **Cmd+Shift+P** (the **Jump to anything** bar at the top shows the shortcut), type `split`, and press **Enter** to run a match, or **Esc** to leave. Every Seyal action is listed here, including ones without a shortcut. See [keyboard shortcuts](/start/keyboard/).

## 4. Close the window and come back

In either pane, run:

```sh
export SEYAL_QUICKSTART=ready
```

Close the window with the red close button, then open Seyal again. In the same pane, run:

```sh
printf '%s\n' "$SEYAL_QUICKSTART"
```

Seeing `ready` means you returned to the same live shell. **Cmd+W** closes a *pane* after asking, and that ends its shell. Use the window close button to leave shells running.

If the service stops, for example after a restart, the layout returns with fresh shells and the variable is gone. [Session state](/terminal/session-state/) explains each case.

## 5. Check the command-line tool

```sh
seyal --ctl session.list
seyal --ctl config path
```

The first lists your live terminal sessions. The second prints the config file location; the file doesn’t exist until you run `seyal --ctl config init`. On a manual install, use the full path from [Install Seyal](/start/install/#option-2-download-the-archive).

## 6. Optional: run a coding agent

In a pane, start a coding agent you have already installed, the way you normally would. Seyal doesn’t install or sign in to agents for you. When it recognizes an agent waiting for input, the tab list, the pane header and the bell's inbox show it, and **Cmd+J** jumps to it, switching to its tab. When it finishes a turn it shows in the inbox, and with `ui.toasts = "all"` as a toast. Status can be wrong or missing for an agent Seyal doesn’t recognize, so read the pane itself when it matters. Live sessions with Claude Code and Codex have not been verified in this release. See [agents](/agents/).

In a Git checkout, press **Cmd+Shift+G**, or use the right-panel button in the top bar, to see changed files and their diff beside your terminal. The window must be wide enough to show the panel.

## If something didn’t work

- macOS blocked the app: the build is not notarized. See the signing limits in [Install Seyal](/start/install/).
- `seyal: command not found`: Homebrew adds it. For a manual install, use the app’s full path.
- A shortcut did nothing: click into the pane first, then use **Cmd+Shift+P** and search for the action by name.
- More: [troubleshooting](/help/troubleshooting/).

You can also ask your assistant to walk you through with the [agent guide](/agents/agent-guide/) ([Markdown](/raw/agents/agent-guide.md)).

Next, [learn the workspace model](/start/concepts/), [give a task its own Git checkout](/terminal/git-review/), or [coordinate a second agent](/agents/coordination/).
