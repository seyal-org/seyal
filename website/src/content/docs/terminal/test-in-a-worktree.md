---
title: "Try a change in its own checkout"
description: "Make a Git worktree, run tests there, read a failure, and clean up safely."
---

This walkthrough keeps a risky change away from your main checkout. You create a worktree, run the tests in the background while you keep working, read a failure, and remove the checkout without losing commits. It uses only local Git and Seyal commands.

**Time:** about five minutes. **Needs:** a Git repository and a test command. The examples use a throwaway repository, so nothing real is touched.

## 1. Make a practice repository

Skip this step to use your own project.

```sh
mkdir -p ~/seyal-demo && cd ~/seyal-demo
git init -q
printf '#!/bin/sh\necho "running 3 checks"\necho "ok 1\nok 2\nok 3"\n' > test.sh
chmod +x test.sh
git add . && git commit -qm "first commit"
```

## 2. Create the worktree

```sh
seyal --ctl worktree.create '{"repo":"'"$PWD"'","name":"fix-login"}'
```

Expected result: a JSON reply with `"branch": "seyal/fix-login"` and a `"path"` ending in `worktrees/fix-login`. The checkout lives inside the repository, on a new branch named `seyal/<name>`. Add `"open":true` to also open a tab in it. For a bare repository the checkout goes beside it as `<parent>/<name>` (a folder that must not exist yet, your home folder if the bare repository sits there), and `worktree.remove` only takes worktrees Seyal created there.

Check it with `worktree.list`:

```sh
seyal --ctl worktree.list '{"repo":"'"$PWD"'"}'
```

Your original checkout is listed with `"is_base": true`. The new one is listed beside it.

## 3. Run the tests in the background

A job runs a command with no terminal, so your panes stay free. Give it the exact arguments and the worktree as its directory:

```sh
seyal --ctl job.start '{"argv":["./test.sh"],"cwd":"'"$PWD"'/worktrees/fix-login"}'
seyal --ctl job.wait '{"job":"j1","timeout_ms":5000}'
seyal --ctl job.output '{"job":"j1"}'
```

Expected result: `job.start` replies `"started": true` with a job name such as `j1`. `job.wait` returns when the job ends, with `"exit": 0` for a pass. `job.output` shows `running 3 checks` and the three `ok` lines. The job name changes if other jobs ran first, so use the name `job.start` printed.

## 4. See a failure

Break the test inside the worktree and run it again:

```sh
printf '#!/bin/sh\necho "FAIL 2"\nexit 1\n' > worktrees/fix-login/test.sh
seyal --ctl job.start '{"argv":["./test.sh"],"cwd":"'"$PWD"'/worktrees/fix-login"}'
seyal --ctl job.wait '{"job":"j2","timeout_ms":5000}'
```

Expected result: `"exit": 1`. Read the reason with `job.output`. A job's log is kept for about an hour (`expires_in_secs` counts down), so copy anything you need.

## 5. Clean up safely

Removal only deletes the checkout. It never deletes the branch.

```sh
seyal --ctl worktree.remove '{"repo":"'"$PWD"'","name":"fix-login"}'
```

- **Nothing changed in the checkout:** it is removed and the reply says `"branch_kept": true`. Step 4 left an edit to the test script, so you will not hit this case unless you first discard it with `git -C worktrees/fix-login checkout -- .`.
- **Uncommitted changes:** you get `git_failed: worktree has uncommitted or untracked changes`. Commit them, or discard them on purpose.
- **Commits made since you created it:** you get `branch seyal/fix-login has 1 commit(s) beyond its baseline`. The message suggests merging, but merging does not clear it. Add `"force":true` and the checkout is removed while the commits stay on the branch.

**Not in release 0.0.1-beta.6.** If the checkout contains another Git checkout, removal returns `nested_worktree` even with `"force":true`. Save any work in the inner checkout, remove it from its own repository, then retry the outer removal.

`"force":true` **discards uncommitted edits** in the checkout, so commit anything you want first. When you have merged the branch, delete it yourself with `git branch -d seyal/fix-login`.

## If something does not match

- **`cannot reach seyald`:** the service is not running. Open Seyal once, or see [Install](/start/install/).
- **`seyal` says an argument is not recognized:** check the spelling. `seyal --help` lists the launch options and `seyal --ctl help` lists actions.
- **The job name is not `j1`:** use the name your `job.start` printed.

## What this does not cover

Jobs here are local commands. This page does not claim remote execution or any production use. Settings and the full parameter list are in [Jobs](/reference/jobs/) and the [CLI reference](/reference/cli/).
