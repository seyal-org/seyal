---
title: "Session state and restore"
description: "Understand when shells stay live and when Seyal opens fresh ones."
---

## Leave work running or end it

| Action | Result |
| --- | --- |
| Close the window | With the background service still running, reopen Seyal to return to the same shells. If the development window asks what to do, choose **Keep running in background and close**. (**Not in release 2026.12.16** applies to the dialog.) |
| Close a pane | Press **Cmd+Shift+T** within `mux.undo_close_secs` seconds (10 by default) to reopen a closed pane with its original shell. Undo before changing the tab. Seyal refuses to reopen the pane if the tab has closed or its state differs from just after the close. Set the timeout to 0 to end the shell immediately. |
| Choose **Quit Seyal and end all shells** in the palette | The service ends its shells and keeps the saved layout. On the development branch, press **Tab** to show advanced commands before choosing **Quit Seyal and End All Shells**. (**Not in release 2026.12.16** applies to the advanced palette step.) |
| Restart the service or Mac | Seyal can restore the layout and working directories with fresh shells. Restart any programs you still need. |


An idle pane usually closes immediately. With pop-ups enabled, **Undo** appears if its session can still be reopened. With the default confirmation setting, a pane running a program asks first in a centered dialog with **Cancel** selected. Closing a pane that would also close its workspace asks for confirmation and offers no undo. (**Not in release 2026.12.16**)

## Separate projects into named runtimes

Named runtimes have their own service, layout, and socket. Open a named runtime with `seyal --session work` and see running and saved names with `seyal session list`. [Target a named runtime from the CLI](/reference/cli/).

## Recover after a crash

Reopen the window first. If the service stayed alive, your shells should still be running. After a service crash or reboot, look for restored panes and directories, then restart the programs you need. If state appears missing, see [troubleshooting](/help/troubleshooting/) before changing state files.
