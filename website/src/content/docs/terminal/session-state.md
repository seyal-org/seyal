---
title: "Session state and restore"
description: "Understand when shells stay live and when Seyal opens fresh ones."
---

## Leave work running or end it

| Action | Result |
| --- | --- |
| Close a window connected to the background service | With the default `quit.behavior = "ask"`, Seyal prompts when the running list has items, including background commands hidden from Activity by `activity.ignore`, and keeps the service running without a prompt when only idle shells remain. Use `"keep"`, or choose **Keep running in background and close** if prompted. |
| Press **Cmd+Q** on macOS | With the default `quit.behavior = "ask"`, Seyal keeps idle shells running and asks when programs, agents, or jobs are active, including background commands hidden from Activity by `activity.ignore`. Choose **Keep running in background and quit** to preserve them. If running state cannot be read, Seyal asks for explicit stop confirmation. |
| Choose **Quit** from the macOS app menu | The menu item quits the app without a Seyal quit dialog and leaves the background service and its shells running. |
| Close a pane | Press **Cmd+Shift+T** to reopen a retained pane with its shell if its tab is still open and unchanged. **Cmd+P** is also available in 1.0.0. **Not in release 1.0.0**. Linux uses **Ctrl+Alt+Shift+T**. Closing a tab’s last pane also removes that tab without a second prompt if another tab remains in the workspace. **Not in release 1.0.0.** The same shortcut brings that tab back with its pane. Closing a whole tab with **Close Tab** works the same way: the shortcut reopens the most recent close, pane or tab, while its shells are retained. Closing the last pane of a workspace’s only tab closes the workspace if another workspace remains. That also prevents undo. |
| Stop the service from the palette | Search for and choose **Quit Seyal and End All Shells** (`core.stop`), and confirm in the card even if the running list is empty. Stopping ends the shells and keeps the saved layout. |
| Restart the service or Mac | Seyal restores the saved layout and working folders. [Programs selected for automatic recovery](#choose-what-reopens-in-a-pane) can start again. Other panes open fresh shells. |

On macOS, a newly started background service stays out of the Dock and app switcher. Reopen Seyal from Finder or the Dock to return to the live shells in the default runtime. This applies after the previous service hands off or stops. If an older service still appears in the Dock, quitting that entry ends its shells.

## Confirm a pane, tab, or workspace close

A pane with running work asks with **Cancel** selected when `confirm.pane` is on. This includes background commands hidden from Activity by `activity.ignore`; that setting filters the Activity display and does not affect close confirmations. A pending request from an agent in the pane or a close that would also close the workspace still triggers confirmation. With pop-ups enabled, an eligible close notice can offer **Undo**. In that dialog, **Don’t ask again** is a checkbox: tick it and choose **Close Pane** to turn `confirm.pane` off; **Cancel** saves nothing.

A tab or workspace closes without a card if its `confirm.tab` or `confirm.workspace` setting is off and the card finds no agent or foreground program. Background work may still be running. Closing other tabs or other panes and terminating a pane always ask. If no panes remain in the layout after a close, the window exits without a separate prompt.

Seyal retains up to 16 closed panes for `mux.undo_close_secs` seconds (10 by default) so a recent close can return with its process still running. Set it to `0` to end a pane’s shell immediately on close. **Not in release 1.0.0.** A closed tab counts one per pane and is retained and reopened as one group.

A window that hosts its own runtime with `--local` ends its shells when it closes.

## Bring back a recently closed pane or tab

**Not in release 1.0.0.** Open **Recently Closed** from the History menu or command palette. Search by name or folder, use **Up** and **Down** to select a result, and press **Return** to bring it back. **Shift+Cmd+T** brings back the most recent item directly. If the item would reconnect to a saved host, Seyal asks you first. With an older service, the shortcut uses that service’s live-pane reopen and the list is unavailable.

**Not in release 1.0.0.** While the original process is still running, reopening can bring it back as it was. The list shows how much time is left. If you close both panes of a split and both processes are still held, the shortcut brings back the split. If a move or tab close removes a retained pane’s old tab, reopening the pane gives the running process its own tab. After a process ends, its pane comes back in its old tab if that tab still exists. Otherwise it gets its own tab. A whole tab restores as much of its split layout as it can. A pane can resume its saved conversation, open a fresh shell in its saved folder, or reconnect to its saved host after confirmation. If the host or agent is unavailable, Seyal opens a local shell and says why. Ended commands such as `npm run dev` stay ended.

**Not in release 1.0.0.** The list keeps up to 128 closes for seven days across service restarts, even when `mux.undo_close_secs` is `0`. It includes tabs and panes removed by **Close Other Tabs**, **Close Other Panes**, and workspace closes. It keeps names, saved folders, split layouts, saved-host references and conversation IDs. Terminal text, command arguments and environment values are excluded. If the history file is damaged, Seyal sets it aside and reports the problem. If the file cannot be written, closing still works and new entries remain available for the current service session.

**Not in release 1.0.0.** Scripts can use `closed.list`, `closed.reopen` with the item’s string `id`, or `closed.reopen_last`. A scoped restore that would make a pane smaller than the configured minimum leaves the item available to retry. Only a person’s confirmation can reconnect a saved host. Agents can see closed items only for targets their grants cover. Ask the person to reopen an ended item.

## Undo a workspace edit

**Not in release 1.0.0.** The Edit menu names the next undo and redo, for example **Undo Delete Layout**. Deleting a saved layout offers **Undo** in a notice. The service remembers your recent pane and tab moves and closes, workspace, tab and pane renames, saved layout deletions, settings changes and resets, and saved host additions, edits and deletions. A new edit clears redo. If an edit can no longer be reversed, Seyal says why and removes it from history so you can reach earlier edits. A move that created a tab removes that tab on undo and restores it on redo. Moves made by agents stay out of your history. Seyal clears edit history when the service restarts.

**Not in release 1.0.0.** Use `edit.history` to check the next available edit and `edit.undo` or `edit.redo` to apply it. The original protection and approval rules still apply when reversing a host or setting change. Undo and redo never raise access or consent that asks first when you do it yourself: they refuse to turn agent forwarding on, to turn a consent setting (for example saved run history or the MCP grant) on or to a value that asks, or to remove a host's protected label, and the message says where to make that change. Redo of **Close Pane** or **Close Tab** asks as an ordinary close does when a program or an agent has started there since the undo, and closes at once when only an idle shell is there.

**Not in release 1.0.0.** Undoing or redoing a move keeps focus and zoom changes in unrelated tabs. Use the usual broadcast controls to select panes again after a move clears the selection. Restoring a move through its `layout.move` receipt also makes that move available for redo in personal edit history.

## Separate projects into named runtimes

Named runtimes have their own service, layout, and socket. Open a named runtime with `seyal --session work` and see running and saved names with `seyal session list`. [Target a named runtime from the CLI](/reference/cli/).

## What survives

After a service restart, Seyal can restore the layout and working directories with fresh shells. You can also choose a program or an agent conversation to start automatically in a saved pane.

| Event | Shells and programs | Layout | After it |
| --- | --- | --- | --- |
| Close a window while the service runs | Keep running with the same processes. | Same. | Reopen the window and the panes are as you left them. |
| Quit with **Keep running** | Keep running. | Same. | As above. |
| Quit with **Stop everything**, or stop the service | End. | Saved. | The next start restores the layout. Programs selected for [automatic recovery](#choose-what-reopens-in-a-pane) can start again. Other panes open fresh shells. |
| The service crashes or restarts | End. | Restored from the saved layout. | Fresh shells in the saved folders. Programs you selected for [automatic recovery](#choose-what-reopens-in-a-pane) can start again. |
| Restart the Mac | End. | Restored when the service next starts. | As for a service restart. The service starts again when you next open Seyal, or from a login unit you installed yourself (`seyald --print-unit`). |
| An SSH pane when the service restarts | The connection ends. | The pane returns with its last saved location shown. | The new shell is local. Connecting again starts a new session; it never continues the old one. |
| An agent or other program that can be resumed | Ends. | Its pane returns. | Seyal offers **Resume** for a valid saved record. If you already approved automatic recovery for that pane, it can start again when the service starts. |
| `core.restore` is `"off"` | End. | Not recreated by the service. | The window starts fresh shells in saved panes that have none. If the connected service cannot confirm a shell is missing, open a new pane or update the service. |

## After a restart

An ordinary layout restore opens fresh local shells quietly. Pane strips give specific recovery information when an SSH connection ended or a program needs attention. A strip goes away when you type in its pane or choose **Dismiss**.

A pane that was an SSH location says "the SSH connection ended · this is a local shell · connecting again starts a new session". A pane whose program can be resumed says "the agent is not running · resuming is your choice".

**Not in release 1.0.0.** An agent that ran without a pane comes back in a tab of its own, with its kept lines and the offer to resume.

When the service crashes, Seyal shows an interruption banner in the open window or when you reopen it during the same system boot. The banner clears after your next key or click. Choosing to stop the service restores the layout quietly on the next launch. [Restore failures](#when-something-could-not-be-restored) have their own notice.

When a program that ended can be resumed, each window asks once while it is open, on one card per program (typing in the pane ends the offer in every window): "Restored 4 tabs. 2 programs can be resumed." **Resume** starts exactly that program, in its folder, and replaces the shell now in that pane, so anything running there ends. **Cancel** starts nothing and ends the questions. Because the card appears by itself, **Return** and **Space** answer it only after it has been up for half a second. A program can be resumed only if it reported how, through an allowlisted executable (`resume.allow`, `resume.report`) and the record has not expired. Turn the card off with `core.restore_card = false` in the config file.

A pane where you manually restart the shell or resume a program shows "Restarted here · a new process, not the original one". If Seyal could not automatically start a saved program, its pane shows "Saved program could not start · fresh shell".

Each pane's state is on `session.list` as `continuity`. An automatically started program has `origin: "recovered_program"`. A pane that fell back to a fresh shell includes `recovery_error`. `restore.summary` counts automatic starts in `recovered_programs`, panes without a shell in `failed_panes`, and reports what became of the saved layout in `layout.outcome`.

### Choose what reopens in a pane

Open the pane’s **Configure Recovery** action from the palette row menu, or find **Configure Pane Recovery** in the palette. For a command, enter its arguments as a JSON array such as `["npm", "run", "dev"]`. Leave the folder blank to use the pane’s working folder. For an agent conversation, enter a supported agent type and its conversation ID. You can also enter the ID of a trusted resume record reported for that pane. Fill in one choice, review it in the form, then choose **Save Recovery**. Opening Seyal after a service stop or reboot recreates the pane and starts the selected program. To stop automatic recovery for the pane, open the same action, enable **Turn Off**, and choose **Save Recovery**.

```sh
seyal --ctl resume.recovery '{"pane":"p1","argv":["npm","run","dev"],"cwd":"/path/to/project","confirm":true}'
seyal --ctl resume.recovery '{"pane":"p1","kind":"codex","id":"your-conversation-id","cwd":"/path/to/project","confirm":true}'
```

The program and folder are saved in private local state. Seyal rejects arguments it recognizes as credentials. Use the program’s usual sign-in or credential store for secrets. A native conversation requires a supported agent profile and its real saved ID. A pane whose agent has no saved ID can still be recovered as a shell. If a recovery start was interrupted, Seyal opens a fresh shell and offers the reason instead of trying the command again. Review and save the choice again to permit a retry.

When you enable terminal history persistence, Seyal saves redacted pane output about once a minute and on an orderly stop. After reboot, a pane restored as a fresh shell can show the last saved output. An automatically started program displays its new output.

## When something could not be restored

A line at the bottom of the window says what was lost and what to do next. It stays until the problem is fixed. When Seyal kept a damaged file, it stays until you move that file out of the [state directory](/help/troubleshooting/). After the next service restart the line for a kept file reads "A damaged state file was set aside · see Troubleshooting".

| Line in the window | What happened | What to do |
| --- | --- | --- |
| "Saved layout was damaged · older copy restored · check your tabs" | Seyal used the last good copy of the layout. The newest layout changes may be missing. | Check your tabs and panes, and add what is missing. |
| "Saved layout damaged, no good copy · open new tabs · file kept" | Seyal started with an empty layout. | Open the tabs you need. The damaged file is kept if you want to examine it. |
| "Layout is from a newer Seyal · update to use it · not saving now" | An older Seyal does not change a newer layout file. Layout changes you make now are not saved. | Update Seyal, then restart the service. |
| "Can't open saved layout · see Troubleshooting · not saving now" | The layout file exists but could not be read, so Seyal left it alone. Layout changes you make now are not saved. | See [troubleshooting](/help/troubleshooting/). |
| "1 pane could not start a shell · close it, open a new one" | The pane came back but its shell did not start, for example because the system had no free terminals. Nothing runs in it. | To keep the pane where it is in the layout, close programs you do not need, then close and reopen the window: Seyal tries to start the shell again, in your home folder. Or close the pane and open a new one. |

## Recover after a crash

Reopen the window first. If the service stayed alive, your shells should still be running. After a service crash or reboot, look for restored panes and directories, then restart the programs you need. If state appears missing, see [troubleshooting](/help/troubleshooting/) before changing state files. Developers can read the failure matrix in `docs/recovery.md` in the repository.
