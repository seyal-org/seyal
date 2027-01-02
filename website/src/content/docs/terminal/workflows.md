---
title: "Everyday workflows"
description: "Use panes, Git worktrees, jobs, and requests together."
---

## Set up a project workspace

Put your main shell or coding agent in one pane. Split right for tests or logs, and open a new tab when you want a separate layout for the same project. Use **Cmd+Shift+G** to inspect changed files while keeping the terminal visible.

## Follow links in terminal output

Hold **Cmd** on macOS or **Ctrl** on Linux and click a link in agent output. HTTP and HTTPS links open in your browser. Local files and folders are shown in your file manager. Seyal refuses scripts, programs and bundles. It accepts plain links, OSC 8 hyperlinks, and inline Markdown links such as `[Screenshot](./artifacts/preview.png)`.

A relative path starts from the verified working directory of a local pane. An absolute path or a local `file://` URL names its own location. If a file is missing or a link uses an unsupported scheme, Seyal shows why it could not follow the link. Reference-style Markdown, destinations containing spaces, and file URLs naming another host are unsupported.

**Not in release 1.0.0.** Supported local documents, such as Rust source, text, PDFs and images, open in their default app instead of the file manager. Paths with a line number, like `src/lib.rs:42`, work when the file exists.

To search, select or record what a terminal printed, see [Search, copy and record output](/terminal/terminal-output/).

## Isolate a Git task

Use a separate Git worktree when two tasks need independent checkouts of the same repository. Check existing worktrees with `worktree.list`, create one with `worktree.create`, and use its path as the working directory for your shell or agent. Review pending changes before using `worktree.remove`. [Open a worktree and checkpoint changes](/terminal/git-review/). For a start-to-finish example with a test run and a safe cleanup, follow [Try a change in its own checkout](/terminal/test-in-a-worktree/).

## Use mouse controls in terminal apps

In terminal apps that use cell-based mouse input, small movements within the clicked cell still count as a click. Move into another cell to drag.

## Check jobs and requests

- **Jobs** run commands in the runtime. Inspect jobs with `job.list`, read output with `job.output`, and use `job.wait` when your next step depends on completion. [Run a background job](/reference/jobs/).
- **Requests** are questions and decisions that need an answer. Use `request.list` to see them and read the specific question before answering it.
- **Approvals** authorize an action. Open pending approvals with **Cmd+Shift+A**. Review the requested action and target. Press **Y** when approval is available or **N** to reject. See [request controls](/terminal/notifications/#answer-a-request-or-approval).


Use [tasks and review records](/terminal/tasks/) when you need to keep the goal, test evidence, and review decision together.

## Pick up work later

By default, closing the window keeps idle shells running in the background service, and Seyal asks what to do when work is active. Reopen Seyal to return to the same runtime.

Set `quit.behavior = "keep"` to leave shells running when you close or quit, or choose **Keep running in background and close** if prompted. With `quit.behavior = "stop"`, closing can end shells without asking. A pending request or an agent that is working, blocked or has unknown state still triggers the dialog.

See [session state and restore](/terminal/session-state/) before ending the service or rebooting.

## Run a workflow from the window

**Not in release 1.0.0.** A workflow is a few commands you keep and run again. Open the list with the play button in the title bar, with **Shift+Cmd+R** (**Ctrl+Alt+Shift+R** on Linux), or by typing part of its name or of a command in **Jump to Anything**. The list shows what you pinned, what belongs to this project and what is only on this Mac. It opens under the button, or in the middle when the button is not on screen.

- **Find one.** Type a part of its name or of any command in it. Each row says what it asks for, for example "Asks for version and where. 4 steps", on the right the last time it ran, its key, or "New, look first" for a project file nobody has looked at yet.
- **Run one that asks nothing.** Press **Return** or click the row. It runs in a new pane beside yours, and you see everything it prints as it comes, so you can search it, copy it or give it to an agent. Nothing is typed into a shell you are using.
- **More on a row.** Press **Cmd+K** (**Ctrl+K**) for Run, Pin or Unpin, Give It a Key, Copy Commands and Delete. Delete offers Undo.
- **One that asks.** A card asks for every value first, filled with the last answer, and shows the exact commands while you type: a value is always one piece of text for the shell, whatever it holds. A secret is typed hidden, is never shown, read out, saved or kept in the run, and reaches its step as a variable. **Type It, Do Not Run** puts the one line at the prompt of the pane you came from and never runs it; it refuses when a program is running there.
- **Read before it runs.** A workflow from a project file shows every line of every command, wrapped, with line breaks and hidden characters made visible, and **Run After Reading** works only after you have scrolled to the end; a change of the file starts that again. On a production place, such as a saved server, the card names it and asks again, even for a workflow that asks nothing; nothing runs by itself when you connect or start Seyal.
- **What happened.** While a run is going, and after it stopped short, a card at the bottom of its pane lists the steps: which passed, which failed and which did not start. **Stop** ends the running step and what it started. **Run Again From Step 3** goes on from the step that failed, with the same values, in a new pane. **Give to Agent…** hands the pane's text to an agent. Closing the list or the card does not end a run, and Activity keeps one line for it, without its output or any secret.
- **Save one.** **New…** (or **Cmd+N** in the list) opens Save as a workflow: a name, the steps (the newest five commands that finished in this tab, in the order they ran; a failed one starts left out), the parts to ask for each time (select a part of a command, name it and choose **Ask for Selection**; the same name is asked once), and where to keep it: only on this Mac, or in the project for everyone who has it. Nothing runs when you save.

The steps of a run use your own shell and its start files, so the tools a start file sets up are the ones the steps find.

## Save and run a workflow through Core

**Not in release 1.0.0.** These actions are available in builds that include the saved workflow action registry. Run `seyal --ctl help workflow.run` to check your build. They are what the window above uses, and what the CLI, MCP and agents use. By default a run through them uses its own child process and shows no output; you can ask for a pane of its own (below).

A workflow is a TOML definition with a name, a place and ordered steps. This example asks for one value and passes it to the command as one shell argument.

```toml
name = "Show a label"
place = "project"
pinned = false

[[prompts]]
name = "label"
kind = "text"

[[steps]]
command = "printf '%s\\n' {{label}}"
```

Project definitions live in `.seyal/workflows/<id>.toml` under the project directory. Edit that file by hand or use `workflow.save` with the project directory and the TOML as `source`. Omit `project` to save in the local Core’s private library. The ID is the filename without `.toml`. Use letters, digits, dashes or underscores. To replace a definition through the action, include its current `revision` from `workflow.get`.

- Use `workflow.list` with `query` to search names and commands. Include `project` to search the project library as well. Each item of `workflow.list` also names what the workflow asks for (`prompts`, each a name and a kind). Use `workflow.get` to read a complete saved definition. New saves are capped at 128 definitions per library. For file-backed libraries, `workflow.list` reports malformed files and library overflow in `errors`.
- Use `workflow.check` with `id` or draft `source` to validate the definition. With the required answers supplied, it returns a shell-specific preview. Secret prompts use variable references in the preview. Supported prompts include text, list, yes or no, file, folder, server, cluster, pod, and secret.
- To run, pass `id` to `workflow.run`. When supplying prompt values, include the current `revision` from `workflow.get` or `workflow.check`. Send ordinary values in `answers` and secret values in `secrets`, keyed by prompt name. A project workflow asks the person to review the exact definition before first use and after a change or rename. Pass the reviewed revision as `review_revision`. Core asks for a separate, single-use `confirm_target` and names the protected target, including a saved SSH destination or explicit Kubernetes context it can read from a simple step command. This includes SSH forwarding and simple `scp`, `sftp`, and SSH-based `rsync` transfers with a literal destination. When a command names several possible targets, Core asks about each protected one. Static detection reads simple commands with literal arguments and explicit destinations, so shell expansions, redirections, compound commands, wrappers, unsupported transfer options and implicit Kubernetes contexts can go undetected.
- With `session`, Core uses the verified local pane context. Without `session`, use `cwd` and optionally specify `shell` as bash, zsh or fish. Each step runs in its own Core-owned child and the next starts only after an exit status of zero. Steps have separate shell state. When the Core stays running, reopening a window can read the same run with `workflow.runs`.
- **Run in a pane of your own.** Only you can ask for this: pass `own_pane: true` to `workflow.run`. An agent, the CLI inside an agent pane or MCP without your own grant gets an error, and keeps the run without a pane. Core opens a new pane beside the focused one (a new tab when there is no room) and runs the steps there as one program: your own shell, started as a login, interactive shell, so the tools your start files set up are found. Everything the steps print appears in the pane as it comes, so you can read it, search it or give it to an agent. Nothing is typed into a shell you are using. Each step shows a line such as `Step 2 of 4` above its output, and the next one starts only after the one before it exited with zero. A failed run keeps its pane and its output. `workflow.resume` runs again from the failed step in a new pane. The run record and Activity list the pane ID but never its output. Each step sees only the secrets it names, but your start files and the pane's shell itself hold all of the run's secrets in their environment, and a program of your own user can read them there; they are never written to a file by Seyal or shown by it. The next step starts only when Core says so: if you press Stop, the run is no longer allowed, or Core stops following the run, the shell ends instead of going on. Limits: the run ends if a start file replaces the shell (`exec`) or exits before the steps begin, and the first step is then marked failed. A function in your start files that replaces `eval`, `printf`, `exit`, `cd`, `test`, `sleep` or `command` is removed for the run; aliases with those names are ignored. In fish a step runs in the shell itself: `exit` in a step ends the run and its status is the step's result, and later steps do not start. Ctrl+C in the pane goes to the running program, which decides: if it stops with an error the step fails and you can run again from it; if it handles the key and ends with success the step passes; if it ignores the key the step goes on. If the shell ends after a step passed and before the next one began, that next step is marked failed (could not start) only when it is certain that nothing of it ran; when that cannot be shown (the pane was closed at that moment, or Core cannot read its reports) the step is unknown and is not run again for you. Closing the pane ends the run. A live handoff is refused while a pane run is live; use a cold restart, which leaves the step unknown. Programs that start their own terminal session can outlive Stop. Changing directory in, or closing, the pane you started from does not end a step that is running.
- A run has one Activity entry with step status. `workflow.stop` stops the running step. `workflow.resume` retries the failed step with the original answers while the owner Core still holds them. After a service restart, supply the answers and secrets again. An interrupted step with an unknown result cannot be retried through the failed-step action. As with jobs, a child can survive an unexpected Core exit, and a process that detaches from the step’s process group can survive Stop.
- `workflow.run` with `type_only: true` inserts one control-free line at a verified empty local shell prompt. Type It requires a session and a workflow without secret prompts.
- Use a client that sends secret answers directly to Core. Secret values are available in the environment of the step’s process group, where your own programs can read them while the step runs. Core omits answers and command output from run records and Activity. Last non-secret answers are available while the Core stays running.
- Use `workflow.import` with explicitly identified TOML, JSON or YAML sources, or pass selected shell history lines. It returns definitions for review and save. Delete a saved workflow with `workflow.delete`, then use `edit.undo` with the returned `undo_revision` to restore it even if the library is full. Undo reports a conflict if the ID has been reused. If the file was removed but the directory could not be synced, the reply includes `durability_warning` alongside the Undo revision.

An agent can ask you to approve a save to the local library. The proposal takes the workflow ID, definition and optional current revision. Use the documented definition fields and send prompt values only when running the saved workflow. To run a workflow in a separate local child, a grant needs permission to start a local job and list its runs, along with the workflow run action. A grant limited to terminal input cannot launch a separate child. For a remote pane, the connected Core can identify that the target is unavailable for this executor. Run actions are explicit and never triggered by connecting or starting the Core.

The action registry revision changes with this feature. Reissue grants that were created under the prior revision before using them with this build.
