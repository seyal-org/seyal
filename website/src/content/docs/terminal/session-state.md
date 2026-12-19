---
title: "Session state and restore"
description: "Understand when shells stay live and when Seyal opens fresh ones."
---

## Leave work running or end it

| Action | Result |
| --- | --- |
| Close the window | The background service keeps shells running. Reopen Seyal to return to them. |
| Close a pane and confirm | The pane's shell ends. Reopening that pane starts a fresh shell in its directory. An idle pane closes at once with an **Undo** toast; **Cmd+Shift+T** reopens it for `mux.undo_close_secs` seconds (10 by default). A pane running a program asks first in a dialog centred over the window, with **Cancel** selected and **Close Pane** in red (**Not in release 2026.12.16**). |
| Choose **Quit Seyal and end all shells** in the palette | The service ends its shells and keeps the saved layout. |
| Restart the service or Mac | Seyal can restore the layout and working directories with fresh shells. Restart any programs you still need. |


## Separate projects into named runtimes

Named runtimes have their own service, layout, and socket. Open a named runtime with `seyal --session work` and see running and saved names with `seyal session list`. [Target a named runtime from the CLI](/reference/cli/).

## Recover after a crash

Reopen the window first. If the service stayed alive, your shells should still be running. After a service crash or reboot, look for restored panes and directories, then restart the programs you need. If state appears missing, see [troubleshooting](/help/troubleshooting/) before changing state files.
