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

By default Seyal creates `worktrees/review-tests` inside the repository and uses the branch `seyal/review-tests`. **Not in release 2026.12.16:** for a bare repository Seyal creates the checkout beside it, as `<parent>/<name>`, because git keeps its own `worktrees` folder inside a bare repository. That folder must not exist yet, and it is your home folder if the bare repository sits there. `worktree.remove` takes only worktrees Seyal created in a bare repository, never your own checkouts beside it. To use a specific base or an existing branch, check `seyal --ctl help worktree.create`. You can also pass a worktree name to [agent.start](/agents/automation/#start-a-tracked-agent) to create its checkout when you launch the agent.

## Create or remove one from the command palette

**Not in release 2026.12.16.** Open the command palette and choose **New Worktree…**. The **Repository** box starts with the repository of the focused pane, so you can type only a name and press **Enter**. Under the box, Seyal lists each repository it knows once, by folder name and path: the repositories of your open local panes, and the ones where Seyal has created a worktree. A pane in a subfolder, or in another worktree of the same repository, shows as that repository. Press **Up** or **Down** in the box to move through the list, type a folder path, or choose **Choose…** to pick any other folder. A folder that is not a Git repository is refused with a message, and the form keeps what you typed.

When the worktree is created, Seyal shows its name, branch and path. It does not open a tab on its own: choose **Open** to start a tab in it, or **Done** to leave. If creating fails, the form stays open with your entries and the reason.

**Remove Worktree…** works the same way: choose the repository, then one of its worktrees. A checkout with changes asks you to type its name before removing it.

The list comes from `worktree.repositories`, so a script sees the same repositories as the window. A connection limited to particular panes, sessions or hosts is refused it.

```sh
seyal --ctl worktree.repositories
seyal --ctl worktree.repositories '{"worktrees":true}'
```

## Review changes beside the terminal

Press **Cmd+Shift+G** to open Changes for the focused pane’s checkout. Select a file to inspect its diff. Press **Enter** to open the selected diff in a pager pane, then **q** to close the pager. The development branch keeps the right panel closed by default, adds **Activity** beside **Changes** and **Files**, and lets you drag the panel’s left edge to resize it (**Not in release 2026.12.16**). If the panel does not appear in a narrow window, widen the window.

To review one agent's work instead, right-click its row in **Agents** and choose **Show Changes** (**Not in release 2026.12.16**). The view lists the agent's home repository first (its worktree, or the folder it started in), then a section for each other repository its process was seen working in. Press **Esc**, or focus another pane, to go back to the focused pane's changes. Seyal sees a repository only when the agent's process enters it, and it does not watch files. Edits the agent makes by full path in a repository it never entered are not listed. The view says so, and notes that other repositories show all their uncommitted changes, which may include work that is not the agent's. Core keeps up to eight repositories per agent and reads the agent's folder whenever anything asks for the agent, so `seyal --ctl agent.get '{"agent":"NAME"}'` shows `home` (with its `repo`), `repos` and `repos_more`, and `agent.list` shows the same for every agent. `activity.state` carries only a `repo_count`. `seyal --ctl changes.get '{"agent":"NAME"}'` returns the same per-repository changes the view shows (files only, home first); give `path` or `agent`, not both. The MCP tool `seyal_changes_get` takes the same `agent` field. The lists end with the agent.

Use **Cmd+Shift+O** to browse files. Seyal allows browsing in the focused pane’s working directory and Git root when it knows them. If a folder needs permission, press **Enter** to allow the displayed folder. Select a file and press **Enter** to insert its quoted path in your terminal.

If someone already had local edits when the task started, call `changes.begin` before the work and pass the returned baseline to `changes.get` as `begin`. This records the starting working tree so you can see changes made during the task.

## Comment on a diff and send it to an agent

**Not in release 2026.12.16.** You can comment on lines of the diff in **Changes**, collect the comments, and send them to a running agent. Comments belong to the focused pane's checkout.

**Not in release 2026.12.16.** With the pointer, drag over the lines to comment on: press on a line number, on the **+** at the left edge or on the code, hold, move, and release. The range is highlighted while you drag, stays inside one `@@` block, and the list scrolls when you drag past its top or bottom. Releasing opens the comment form; **Esc** during the drag cancels it. To comment on one line, click its **+** or its number. A click on the code only selects the line, **Shift**+click takes a range, and the **+** inside a selected range comments on all of it. Click the `@@` line to select the whole block. In the side-by-side view a drag stays on the side it started on. A selection that includes added or unchanged lines refers to the new file; a selection of only removed lines refers to the old one. In the comment form, **Return** starts a new line; press **Tab** to reach **Comment**.

With the keyboard, give the Changes panel the keyboard (open it with its shortcut, then press an arrow key) and press **M** for a line cursor. Press **Up** and **Down** to move, **Shift**+**Up** or **Down** to take a range, and **Return** to comment; on the `@@` line this comments on the hunk, and on a line that already has a comment it opens the list there. Press **M** or **Esc** to leave. A click in the panel does not turn on these keys, so letters you type after a click still go to the terminal.

A dot marks a commented line. Once a checkout has comments, a strip at the foot of the panel counts them and offers **Comments** and **Send…**. In the line cursor, **L** opens the list and **S** sends. In the list, **Up** and **Down** choose a comment, **Return** edits it, **Space** resolves or reopens it, **Delete** pressed twice removes it, and **Esc** or **L** returns to the diff. With the pointer, click a comment to choose it, use its buttons, and click it again to show its line.

**Send…** asks which running agent gets the comments; nothing is chosen for you. It sends the open comments that are not outdated and have not been sent since their last edit. An agent that has ended or waits for an approval cannot be chosen. The footer then says how many were sent, how many were left out, and whether some did not fit in one prompt (send again for the rest). If Core refuses, for example because you are typing in that agent's pane, the form stays open with the reason.

As the code changes, each comment says where its lines are now:

| State | Meaning |
|---|---|
| Current | The lines are where you commented. |
| Moved | The same lines are now elsewhere in the file. |
| Changed around it | The lines are unchanged, but the lines near them differ. |
| Outdated | The lines themselves changed or are gone. It is not sent. |

A comment can also be **Resolved** (**Resolved by an agent** when an agent did it) and shows the agent it was **Sent to**. Comments are kept across restarts.

### Add a note to the comments

**Not in release 2026.12.16.** The send form has an optional **Message** box. What you type there goes to the agent once, ahead of the comments. It is limited to 2,000 characters; if the note leaves no room for any comment in one prompt, the form stays open and says so under the box.

### Let the agent mark what it fixed

**Not in release 2026.12.16.** The message also asks the agent to run one Seyal command when it has fixed a comment. An agent can only mark comments that were sent to its own run, and not ones you have edited since; you can always resolve, reopen or edit them yourself. A marked comment reads **Resolved by an agent**. Reopening a comment that was already sent makes it count as not sent, so **Send…** takes it again. Agents reached over the structured agent protocol, and agents in panes on another machine or in a cluster, are not asked. An agent that cannot run the command says so and carries on, so check the list rather than rely on it.

A comment on removed lines whose diff base has since moved (you committed, or switched between **All** and **Since sent**) has no line to sit on. It stays in the list, labelled **Made on an earlier version**, and you can still edit and send it.

### See only what changed since you sent

**Not in release 2026.12.16.** After you send comments, the Changes header offers **All** and **Since sent**. **Since sent** shows only what changed after that send, which is mostly the agent's turn, including edits made by anyone else in the checkout. You can comment and undo in this view too. It is kept across restarts, one starting point per checkout, replaced by your next send. When nothing has changed it says **Nothing changed since you sent**.

### Review in the wide view

**Not in release 2026.12.16.** Press **Wide** above the diff, press **W** in the line cursor, or choose **Review Changes** in the command palette. The view opens over the terminal panes and the right panel. Your panes keep running and keep their sizes, and while the view is open nothing you type, paste or compose goes to a terminal. Press **Esc** or the close button to leave.

It lists the changed files (and files that only have comments) and shows each comment in full under its lines. **Unified** shows one column; **Split** shows the old lines beside the new ones and needs a wide window. **Send…** works as in the panel. In a narrow window the file list gives way to **‹** and **›** buttons.

With the keyboard: **Up** and **Down** move the line cursor (**Shift** extends), **Left** and **Right** pick a side in Split, **Return** comments, **E** edits, **Space** resolves or reopens, **Delete** twice deletes, **L** goes to the next comment, **[** and **]** change file, **S** sends, **U** switches Unified and Split, **V** switches All and Since sent, **R** undoes the change under the cursor, **Z** puts the last one back.

### Undo one change

**Not in release 2026.12.16.** Point at a `@@` line and click **Undo**, or press **R** in the line cursor or wide view. Seyal asks first, with **Cancel** focused, and names the file and lines. Only the working file changes: the commit history, the staged changes and branches stay as they are. A safety checkpoint is taken first, and the footer offers **Undo** to put the change back; from the keyboard press **Z** in the line cursor, the comment list or the wide view. Your next send clears that offer. If an agent is working in the checkout, Seyal asks a second time and names it.

Undo is offered only for a modified file. It is refused, and nothing changes, when the file has changed since the diff was read, for binary files and symbolic links, for files git converts when storing them (line-ending settings or filter attributes), and for similar cases where the change cannot be reversed exactly. Added, deleted, renamed and mode-changed files cannot be undone this way; use git or a checkpoint. Scripts use `changes.revert_hunk`, which a person with full access can call; the default agent (MCP) profile cannot.

You cannot comment on a diff cut short beyond the lines shown, in the view of one agent's repositories, or on the recorded changes of a retained run. With agent features off (`agents.mode`), comments are off and the panel says so when you try. With the Review pack off, Changes is unavailable.

## Checkpoint work in progress

Replace `/absolute/path/to/checkout` with the checkout you want to snapshot.

```sh
seyal --ctl checkpoint.create '{"path":"/absolute/path/to/checkout","label":"before-refactor"}'
seyal --ctl checkpoint.list '{"path":"/absolute/path/to/checkout"}'
```

**Not in release 2026.12.16:** `checkpoint.list` accepts `offset` and `limit` and then returns one page (`items`, `total`, `more`, `next`). `seyal --ctl` collects every page when you pass neither.

A checkpoint includes tracked and untracked work that Git does not ignore. It leaves the index and current branch in place. Use `checkpoint.diff` to compare the saved state with the current checkout, and `checkpoint.restore` with `preview:true` to see what a restore would change. Seyal creates a safety snapshot before applying a restore.

## Finish the task

Use your usual Git workflow or call `ship.preview` to review the branch, commit, remote, and pending changes before any shipping action. Seyal’s commit, push, and pull-request actions require explicit confirmation of the previewed changes or commit. See `seyal --ctl help ship.preview` and the [CLI reference](/reference/cli/).

When the work is retained and you no longer need the checkout, `worktree.remove` removes the checkout and preserves its branch. By default it refuses a checkout with uncommitted or untracked changes, or commits beyond its recorded baseline, even if those commits have been merged elsewhere. On the development branch it removes only a worktree Seyal created (with `worktree.create` or **New Agent Task**); a worktree you made yourself with `git worktree add` is refused, even with `force`, so remove it with git. If an agent started with a new worktree fails to start, Seyal removes that new, empty worktree and keeps its branch. (**Not in release 2026.12.16**)
