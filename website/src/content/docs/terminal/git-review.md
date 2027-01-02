---
title: Worktrees, diffs, and checkpoints
description: Isolate a task in its own Git checkout and review or checkpoint changes from Seyal.
---

Use a linked Git worktree when two tasks need different versions of the same files. Each task gets its own checkout, and you can keep both terminals open in Seyal.

## Open a checkout for a task

From a shell with access to the running desktop service, replace `/absolute/path/to/project` with the repository path. Use `layout.get` to find the ID of the workspace where you want the tab. Replace `WORKSPACE_ID` with that ID.

```sh
seyal --ctl layout.get
seyal --ctl worktree.list '{"repo":"/absolute/path/to/project"}'
seyal --ctl worktree.create '{"repo":"/absolute/path/to/project","name":"review-tests","workspace":"WORKSPACE_ID","open":true,"focus":true}'
```

By default Seyal creates `worktrees/review-tests` inside the repository and uses the branch `seyal/review-tests`. For a bare repository Seyal creates the checkout beside it, as `<parent>/<name>`, because git keeps its own `worktrees` folder inside a bare repository. That folder must not exist yet, and it is your home folder if the bare repository sits there. `worktree.remove` takes only worktrees Seyal created in a bare repository, never your own checkouts beside it. To use a specific base or an existing branch, check `seyal --ctl help worktree.create`. You can also pass a worktree name to [agent.start](/agents/automation/#start-a-tracked-agent) to create its checkout when you launch the agent.

## Create or remove one from the command palette

Open the command palette and choose **New Worktree…**. The **Repository** box starts with the repository of the focused pane, so you can type only a name and press **Enter**. Under the box, Seyal lists each repository it knows once, by folder name and path: the repositories of your open local panes, and the ones where Seyal has created a worktree. A pane in a subfolder, or in another worktree of the same repository, shows as that repository. Press **Up** or **Down** in the box to move through the list, type a folder path, or choose **Choose…** to pick any other folder. A folder that is not a Git repository is refused with a message, and the form keeps what you typed.

When the worktree is created, Seyal shows its name, branch and path. It does not open a tab on its own: choose **Open** to start a tab in it, or **Done** to leave. If creating fails, the form stays open with your entries and the reason.

**Remove Worktree…** works the same way: choose the repository, then one of its worktrees. A checkout with changes asks you to type its name before removing it.

The list comes from `worktree.repositories`, so a script sees the same repositories as the window. A connection limited to particular panes, sessions or hosts is refused it.

```sh
seyal --ctl worktree.repositories
seyal --ctl worktree.repositories '{"worktrees":true}'
```

## Review changes beside the terminal

Press **Cmd+Shift+G** to open Changes for the focused pane’s checkout. Select a file to inspect its diff. Press **Enter** to open the selected diff in a pager pane, then **q** to close the pager. The right panel is closed by default. It has **Activity** beside **Changes** and **Files**, and you can drag its left edge to resize it. If the panel does not appear in a narrow window, widen the window.

**Not in release 1.0.0.** **Return** opens the file inside the panel instead, and **O** opens the diff in the pager pane (see [Open a file](#open-a-file)).

To review one agent's work, right-click its row in **Agents** and choose **Show Changes**. The view lists the agent's home repository first, then the other repositories where Seyal verified that its process worked. Each section shows the checkout's current uncommitted changes. Press **Esc**, or focus another pane, to go back to the focused pane's changes.

**Not in release 1.0.0.** With **Save run history** enabled, an agent’s recorded home folder, branch and repository list survive a service restart. Open the run from **Activity** to see its home.

**Not in release 1.0.0.** Use `changes.get` from the CLI with `path`, `agent` or `run_id`. The last two return current files by repository, home first, without diff text. Opening a retained run by ID requires full local access. The MCP tool accepts `path` or `agent`. Grants see attribution only for live runs the grant can already read. Attribution from ended runs requires full local access. Repositories outside the run's recorded list are outside this view. A file can have contributions from a person, an agent, or both.

```sh
seyal --ctl changes.get '{"agent":"NAME"}'
seyal --ctl changes.get '{"run_id":"RUN_ID"}'
```

Use **Cmd+Shift+O** to browse files. Seyal allows browsing in the focused pane’s working directory and Git root when it knows them. If a folder needs permission, press **Enter** to allow the displayed folder. Select a file and press **Enter** to insert its quoted path in your terminal.

If someone already had local edits when the task started, call `changes.begin` before the work and pass the returned baseline to `changes.get` as `begin`. This records the starting working tree so you can see changes made during the task.

## Comment on a diff and send it to an agent

**Not in release 1.0.0.** You can comment on lines of the diff in **Changes**, collect the comments, and send them all to a running agent at once. Comments belong to the focused pane's checkout.

### Open a file

**Not in release 1.0.0.** **Changes** shows one thing at a time. With several changed files it lists them under folder headings, so two files with the same name sit under their own folders, with each file's added and removed lines (left out when the diff was cut short or the file is binary) and a dot and count for its comments. Click a file, or choose it with **Up** and **Down** and press **Return**, and it fills the panel: **‹ All files** goes back to the same row, **‹** and **›** (or **[** and **]**) step through the files, **⤢** opens the wide view and **O** opens the diff in a new pane that pages it (before this change **Return** did that). When only one file changed, it opens by itself.

### Write a comment

**Not in release 1.0.0.** Drag over the lines to comment on: press on a line number, on the **+** at the left edge or on the code, hold, move, and release. The range is highlighted while you drag, stays inside one block of changes, and the list scrolls when you drag past its top or bottom. **Esc** during the drag cancels it. For one line, click its **+** or its number. A click on the code only selects the line, **Shift**+click takes a range, and the **+** inside a selected range comments on all of it. Click a block's heading, such as **Lines 8–12 · fn mean**, to select the whole block. In the side-by-side view a drag stays on the side it started on. A selection that includes added or unchanged lines refers to the new file; a selection of only removed lines refers to the old one.

A box opens under the lines. **Return** starts a new line; **Cmd+Return** (**Ctrl+Return** on Linux) or **Add comment** adds it. **Tab** moves to **Cancel** and **Add comment**. **Esc** closes the box and keeps what you wrote: choose the same lines again to go on. **Cancel** throws it away. There is one unfinished comment per checkout; asking for another brings the unfinished one back first. While the box has the keys, what you type, paste or compose goes into it and never to a terminal; clicking a terminal gives the keys back.

With the keyboard, open a file, press **M** for a line cursor, move with **Up** and **Down** (**Shift** takes a range) and press **Return**. On a block heading this comments on the block. Press **M** or **Esc** to leave.

### Read, edit and track comments

**Not in release 1.0.0.** Each comment shows in full under its lines. Point at it (or reach it with the keyboard) for **Edit**, **Resolve** or **Reopen**, and **Delete** (pressed twice). Editing uses the same box, in place. A label appears only when something happened:

| Label | Meaning |
|---|---|
| Moved | The same lines are now elsewhere in the file. |
| Nearby code changed | The lines are unchanged, but the lines near them differ. |
| Code changed since | The lines themselves changed or are gone. It is not sent. |
| Sent to *agent* | It was sent and not edited since. |
| Fixed by *agent* / Resolved | The agent, or you, marked it done. |

Comments are kept across restarts. The foot of the panel counts them (after an agent's fixes, such as **2 fixed · 1 still open**). Click the count, or press **L** in the line cursor, to list the comments of every file; click one to go to its lines. In the list, **Up** and **Down** choose, **Return** goes there, **E** edits, **Space** resolves or reopens, **Delete** twice removes, and **Esc** or **L** goes back.

### Send the comments

**Not in release 1.0.0.** **Send 3…** at the foot of the panel (or **S** in the line cursor) opens a small sheet: how many comments go, **To**, an optional **Message**, **Cancel** and **Send**. **Cmd+Return** (**Ctrl+Return** on Linux) sends; **Esc** closes. Seyal preselects the agent only when it is the sole live agent in the checkout and can receive comments. With two or more live agents nothing is preselected and **Return** sends nothing until you choose; an agent that reported the file, and whose report still matches it, is listed first and marked **Reported this file**. If another agent starts before you send, nothing is sent and the sheet asks you to choose again. A worktree nested inside the checkout counts as its own. It sends the open comments that are not outdated and have not been sent since their last edit. An agent that has ended or waits for an approval cannot be chosen. The message goes once, ahead of the comments, and is limited to 2,000 characters. Afterwards the foot says how many were sent, left out, or did not fit in one prompt (send again for the rest). If Core refuses, for example because you are typing in that agent's pane, the sheet stays with the reason.

**Not in release 1.0.0.** If a send fails or its answer is lost, Seyal reads the comments again before it can send, and never types a comment a second time. A file with a name Seyal cannot pass on exactly (for example one holding invisible or control characters, or starting with `-`) is listed escaped, and you can read its changes but not comment on, undo or open it.

### Let the agent mark what it fixed

**Not in release 1.0.0.** The message also asks the agent to run one Seyal command when it has fixed a comment. An agent can only mark comments that were sent to its own run, and not ones you have edited since; you can always resolve, reopen or edit them yourself. A marked comment reads **Fixed by** and the agent's name. Reopening a comment that was already sent makes it count as not sent, so **Send** takes it again. Agents reached over the structured agent protocol, and agents in panes on another machine or in a cluster, are not asked. An agent that cannot run the command says so and carries on, so check the list rather than rely on it.

A comment on removed lines whose diff base has since moved (you committed, or switched between **All changes** and **New since I sent**) has no line to sit on. It shows above the diff, labelled **Made on an earlier version**, and you can still edit and send it.

### See only what changed since you sent

**Not in release 1.0.0.** After you send comments, **Changes** offers **All changes** and **New since I sent**. The second shows only what changed after that send, which is mostly the agent's turn, including edits made by anyone else in the checkout. You can comment and undo there too. It is kept across restarts, one starting point per checkout, replaced by your next send. When nothing has changed it says **Nothing changed since you sent**.

### Review in the wide view

**Not in release 1.0.0.** Click **⤢** above an open file, press **W** in the line cursor, or choose **Review Changes** in the command palette. It opens as a tab named **Review**, with the project and its number of files under the name, one for each project; asking again goes to it. The tab covers the terminal panes and the right panel, which are there again with the tab before. Your panes keep running and keep their sizes, and while the tab is in front nothing you type, paste or compose goes to a terminal. Comments you have not sent and the one you are writing are kept when you go to another tab or close Review. **Cmd+W** or the tab’s close button closes it; **Esc** only ends a selection.

It lists the changed files (and files that only have comments) beside the diff. **Unified** shows one column; **Side by side** shows the old lines beside the new ones and needs a wide window. Dragging, the comment box and **Send** work as in the panel. In a narrow window the file list gives way to **‹** and **›** buttons.

**Not in release 1.0.0.** When at least two agents have recorded edits among the listed files, Review follows the order shown in **Agents**. Retained agents absent from that list follow by name. A file reported by two agents appears under both with **Two agents**. Files with no report appear under **You, or not known**. In a narrow grouped Review, the file header shows the contributor or the corresponding unknown or shared label. **Changed since** means the current content differs from the last recorded version of every contributing run. With zero or one contributing agent the file list keeps its usual layout.

Today only Claude Code reports the files it edits. For every other agent a changed file shows as **You, or not known**, so with several agents you choose who gets a comment. File evidence comes from a supported agent reporting a completed edit. Core records the checkout, HEAD branch and review base, with a bounded content fingerprint, path and time. Evidence is kept in a separate versioned file beside each saved run. Old or damaged evidence and a different checkout, branch or base leave the contributor unknown. Edits through unreported tools or outside the recorded repositories can be missed.

With one live agent in the checkout, **Send** selects that agent when it can receive comments. With several, you choose. Core checks the automatic selection again when you send. If it changed, the sheet asks you to choose and sends nothing.


With the keyboard: **Up** and **Down** move the line cursor (**Shift** extends), **Left** and **Right** pick a side, **Return** comments, **E** edits, **Space** resolves or reopens, **Delete** twice deletes, **L** goes to the next comment, **[** and **]** change file, **S** sends, **U** switches Unified and Side by side, **V** switches All changes and New since I sent, **R** undoes the change under the cursor, **Z** puts the last one back.

### Undo one change

**Not in release 1.0.0.** Point at a block heading and click **Undo change**, or press **R** in the line cursor or wide view. Seyal asks first, with **Cancel** focused, and names the file and lines. Only the working file changes: the commit history, the staged changes and branches stay as they are. A safety checkpoint is taken first, and the footer offers **Undo** to put the change back; from the keyboard press **Z** in the line cursor, the comment list or the wide view. Your next send clears that offer. If an agent is working in the checkout, Seyal asks a second time and names it.

Undo is offered only for a modified file. It is refused, and nothing changes, when the file has changed since the diff was read, for binary files and symbolic links, for files git converts when storing them (line-ending settings or filter attributes), and for similar cases where the change cannot be reversed exactly. Added, deleted, renamed and mode-changed files cannot be undone this way; use git or a checkpoint. Scripts use `changes.revert_hunk`, which a person with full access can call; the default agent (MCP) profile cannot.

You cannot comment on a diff cut short beyond the lines shown, in the view of one agent's repositories, or on the recorded changes of a retained run. With agent features off (`agents.mode`), comments are off and the panel says so when you try. With the Review pack off, Changes is unavailable.

**Not in release 1.0.0.** In **Open Diff in Pane**, choose the repository folder. Leave **Changed file** blank for **All changes**, or enter a file path.

## Checkpoint work in progress

Replace `/absolute/path/to/checkout` with the checkout you want to snapshot. In the palette, **Save a Restore Point** does the same as `checkpoint.create`.

```sh
seyal --ctl checkpoint.create '{"path":"/absolute/path/to/checkout","label":"before-refactor"}'
seyal --ctl checkpoint.list '{"path":"/absolute/path/to/checkout"}'
```

`checkpoint.list` accepts `offset` and `limit` and then returns one page (`items`, `total`, `more`, `next`). `seyal --ctl` collects every page when you pass neither.

A checkpoint includes tracked and untracked work that Git does not ignore. It leaves the index and current branch in place. Use `checkpoint.diff` to compare the saved state with the current checkout, and `checkpoint.restore` with `preview:true` to see what a restore would change. Seyal creates a safety snapshot before applying a restore.

**Not in release 1.0.0.** **Go Back to a Restore Point…** (search “checkpoint” to find it) accepts the repository folder and the full checkpoint ID.

## Finish the task

Use your usual Git workflow or call `ship.preview` to review the branch, commit, remote, and pending changes before any shipping action. Seyal’s commit, push, and pull-request actions require explicit confirmation of the previewed changes or commit. See `seyal --ctl help ship.preview` and the [CLI reference](/reference/cli/).

**Not in release 1.0.0.** The preview lists every configured push destination, up to 16 destinations and 32 KiB of address data. If the destinations change after the preview, repeat the preview before pushing. A push can reach some destinations even if another refuses it. Check the branch at every reviewed destination before retrying when Seyal reports a partial or unverified result.

When the work is retained and you no longer need the checkout, `worktree.remove` removes the checkout and preserves its branch. By default it refuses a checkout with uncommitted or untracked changes, or commits beyond its recorded baseline, even if those commits have been merged elsewhere. Seyal removes only a worktree Seyal created (with `worktree.create` or **New Agent Task**); a worktree you made yourself with `git worktree add` is refused, even with `force`, so remove it with git. If an agent started with a new worktree fails to start, Seyal removes that new, empty worktree and keeps its branch.
