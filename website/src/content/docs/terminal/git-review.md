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

To review one agent's work instead, right-click its row in **Agents** and choose **Show Changes**. The view lists the agent's home repository first (its worktree, or the folder it started in), then a section for each other repository its process was seen working in. Press **Esc**, or focus another pane, to go back to the focused pane's changes. Seyal sees a repository only when the agent's process enters it, and it does not watch files. Edits the agent makes by full path in a repository it never entered are not listed. The view says so, and notes that other repositories show all their uncommitted changes, which may include work that is not the agent's. Core keeps up to eight repositories per agent and reads the agent's folder whenever anything asks for the agent, so `seyal --ctl agent.get '{"agent":"NAME"}'` shows `home` (with its `repo`), `repos` and `repos_more`, and `agent.list` shows the same for every agent. `activity.state` carries only a `repo_count`. `seyal --ctl changes.get '{"agent":"NAME"}'` returns the same per-repository changes the view shows (files only, home first); give `path` or `agent`, not both. The MCP tool `seyal_changes_get` takes the same `agent` field. The lists end with the agent.

Use **Cmd+Shift+O** to browse files. Seyal allows browsing in the focused pane’s working directory and Git root when it knows them. If a folder needs permission, press **Enter** to allow the displayed folder. Select a file and press **Enter** to insert its quoted path in your terminal.

If someone already had local edits when the task started, call `changes.begin` before the work and pass the returned baseline to `changes.get` as `begin`. This records the starting working tree so you can see changes made during the task.

## Checkpoint work in progress

Replace `/absolute/path/to/checkout` with the checkout you want to snapshot.

```sh
seyal --ctl checkpoint.create '{"path":"/absolute/path/to/checkout","label":"before-refactor"}'
seyal --ctl checkpoint.list '{"path":"/absolute/path/to/checkout"}'
```

`checkpoint.list` accepts `offset` and `limit` and then returns one page (`items`, `total`, `more`, `next`). `seyal --ctl` collects every page when you pass neither.

A checkpoint includes tracked and untracked work that Git does not ignore. It leaves the index and current branch in place. Use `checkpoint.diff` to compare the saved state with the current checkout, and `checkpoint.restore` with `preview:true` to see what a restore would change. Seyal creates a safety snapshot before applying a restore.

## Finish the task

Use your usual Git workflow or call `ship.preview` to review the branch, commit, remote, and pending changes before any shipping action. Seyal’s commit, push, and pull-request actions require explicit confirmation of the previewed changes or commit. See `seyal --ctl help ship.preview` and the [CLI reference](/reference/cli/).

**Not in release 0.0.1-beta.6.** The preview lists every configured push destination, up to 16 destinations and 32 KiB of address data. If the destinations change after the preview, repeat the preview before pushing. A push can reach some destinations even if another refuses it. Check the branch at every reviewed destination before retrying when Seyal reports a partial or unverified result.

When the work is retained and you no longer need the checkout, `worktree.remove` removes the checkout and preserves its branch. By default it refuses a checkout with uncommitted or untracked changes, or commits beyond its recorded baseline, even if those commits have been merged elsewhere. Seyal removes only a worktree Seyal created (with `worktree.create` or **New Agent Task**); a worktree you made yourself with `git worktree add` is refused, even with `force`, so remove it with git. If an agent started with a new worktree fails to start, Seyal removes that new, empty worktree and keeps its branch.
