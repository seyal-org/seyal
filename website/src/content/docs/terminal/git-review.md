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

With the pointer, move over a diff line and click the **+** at its left edge. Click a line to select it and **Shift**+click another line in the same hunk to take a range, then click **+**. Click the `@@` line to select the whole hunk. A selection that includes added or unchanged lines refers to the new file; a selection of only removed lines refers to the old one. In the comment form, **Return** starts a new line; press **Tab** to reach **Comment**.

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
