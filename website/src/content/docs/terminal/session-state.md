---
title: "Session state and restore"
description: "Understand when shells stay live and when Seyal opens fresh ones."
---

## Leave work running or end it

| Action | Result |
| --- | --- |
| Close a window connected to the background service | Release 2026.12.16 leaves the service and its shells running. On the development branch, the default `quit.behavior = "ask"` prompts when the running list has items and keeps the service running without a prompt when it is empty. Use `"keep"` or choose **Keep running in background and close** if prompted. (**Not in release 2026.12.16**) |
| Press **Cmd+Q** on macOS | Release 2026.12.16 quits the app and leaves the background service and its shells running. On the development branch, the default `quit.behavior = "ask"` shows a dialog when `session.running` lists programs, agents, or jobs. An empty list makes **Cmd+Q** stop the service without asking. The list filters background commands matched by `activity.ignore`. A foreground program hidden from Activity can still trigger the dialog. If the query fails, Seyal closes the window and leaves the service running. Set `quit.behavior = "keep"` to leave the service and shells running when you quit. (**Not in release 2026.12.16** applies to `quit.behavior` and its dialog.) |
| Choose **Quit** from the macOS app menu | In both versions, the menu item quits the app without a Seyal quit dialog and leaves the background service and its shells running. |
| Close a pane | Press **Cmd+Shift+T** or **Cmd+P** to reopen a retained pane with its shell if its tab is still open and unchanged. Closing a tab’s last pane also removes that tab without a second prompt if another tab remains in the workspace. Undo is unavailable in that case. On the development branch, closing the last pane of a workspace’s only tab closes the workspace if another workspace remains. That also prevents undo. (**Not in release 2026.12.16** applies to closing the workspace.) |
| Stop the service from the palette | In release 2026.12.16, select `app.quit_all` and confirm. On the development branch, press **Tab** to show advanced commands, choose **Quit Seyal and End All Shells** (`core.stop`), and confirm in the card even if the running list is empty. (**Not in release 2026.12.16** applies to the development command.) Stopping ends the shells and keeps the saved layout. |
| Restart the service or Mac | Seyal can restore the layout and working directories with fresh shells. Restart any programs you still need. |


## Confirm a pane, tab, or workspace close

In release 2026.12.16, `confirm.pane` controls whether a pane asks before closing when the card finds no agent or foreground program. A detected agent or foreground program still triggers confirmation. Background work alone does not count as a foreground program.

On the development branch, a pane listed as running asks with **Cancel** selected when `confirm.pane` is on. The list applies `activity.ignore` only to background commands. A pane running only those commands can close without asking even with `confirm.pane` on. A foreground program hidden from Activity can still trigger the prompt. A pending request from an agent in the pane or a close that would also close the workspace still triggers confirmation. With pop-ups enabled, an eligible close notice can offer **Undo**. (**Not in release 2026.12.16**)

In both versions, a tab or workspace closes without a card if its `confirm.tab` or `confirm.workspace` setting is off and the card finds no agent or foreground program. Background work may still be running. Closing other tabs or other panes and terminating a pane always ask. If no panes remain in the layout after a close, the window exits without a separate prompt.

Seyal retains up to 16 closed panes for `mux.undo_close_secs` seconds (10 by default). Set it to `0` to end a pane’s shell immediately on close.

A window that hosts its own runtime with `--local` ends its shells when it closes, in both versions.

## Separate projects into named runtimes

Named runtimes have their own service, layout, and socket. Open a named runtime with `seyal --session work` and see running and saved names with `seyal session list`. [Target a named runtime from the CLI](/reference/cli/).

## Recover after a crash

Reopen the window first. If the service stayed alive, your shells should still be running. After a service crash or reboot, look for restored panes and directories, then restart the programs you need. If state appears missing, see [troubleshooting](/help/troubleshooting/) before changing state files.
