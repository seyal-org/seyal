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

## Find and run a workflow

**Not in release 1.0.0.** Press **Cmd+Shift+R** on macOS or **Ctrl+Alt+Shift+R** on Linux, or press the play button in the title bar between Search and Bell, to open your workflows. The list shows what you pinned, what this project keeps, and what is only on this Mac. Type to find one by its name or by a command in it. The same search also shows workflows in **Jump to Anything**, and **Run a Workflow…** in the palette opens the list.

Press **Return** or click a row. A workflow that asks for nothing runs at once, in this pane when the shell is at a prompt, and in a new pane to the right when a program is running there. Nothing is typed into a running program. The second line of a row names what it asks for, and **Last run** shows when it last ran.

A workflow that asks for values opens a card. Each value has a field, filled with your last answer (never for a secret); a choice is a set of buttons, and a yes or no has two. **What will run** lists the exact commands as Core renders them, and changes as you type. A value is always put in as one piece of text, so spaces, quotes, `;` and `$( )` never start a second command. What is wrong is named beside its field. A secret is typed hidden and handed to the command as a variable: it is not shown, saved, read out by a screen reader, or put in Activity. **Tab** moves between fields, **Return** runs, and **Option+Return** (**Alt+Return** on Linux) is **Type It, Do Not Run**, which puts the one command at the prompt without pressing Return. Type It is offered only for a single-step workflow without a secret. The **Run** button says what will happen: **Run After Reading** for a project file that is new or has changed since you looked, and **Run on** the server's name on a protected place, where Seyal asks once more before it runs.

**Not in release 1.0.0.** Started in a pane, the steps run in that pane's shell, one after the other, as if you typed them, and their output stays in the pane. Starting a run shows its card at the bottom of that pane, never over the line you are typing or the last output line; when the pane has no room for it, the card is one line in the pane header that opens it. The card lists each step with a tick, a cross or **Not started**, how long each took, and how far it got. The next step starts only when the one before succeeded. After a failure, **Run Again From Step 3** keeps the same values, and **Stop** ends the running step. Closing the window does not lose a run; open the list again, or press its line in the Activity panel, to see it. Each run is one line in Activity with its name and how far it got, never its output or a value. The window reads runs when Core reports a change, not on a timer. A step is typed only when Seyal is certain of the prompt: the shell itself is in front, the cursor is exactly where the prompt's input begins, and nothing is half typed, recalled with the up arrow or continued on a second prompt line such as `rm -f \`. Anything else, including your own typing, a running program or another workflow in the same pane, shows **Waiting for the prompt**; the run goes on when the pane is free, stops after five minutes, and never mixes with what you type. Only one workflow runs in a pane at a time; starting a second is refused with the reason. While a run is going, every key you press goes to the pane, Control-C too, so you can answer `read`, `sudo` or a [y/N] question; click the card to give it the keys (Escape closes it, Return runs again, the primary key and a full stop stop the step), and press Control-C to give them back to the pane. **Stop** sends Control-C to the command the step started, and only while the shell reports that command running, again and again until the shell takes it; the shell stays. If the shell never takes it, the card says the step is still running in the pane. The steps follow your own `cd`: a step that changes folder does not end the run. If the pane is closed or the shell ends, the run ends and says so, and nothing runs again by itself. Steps run visibly in zsh, and in another local shell only once it has shown that it reports the text of its commands. Every other case, including bash with its integration off, a shell without a prompt mark and bash 3.2, gets all steps as one line in which the shell itself stops at the first failure; the card says that Seyal cannot see the single steps. That line is refused, with the reason, for a step with several lines, a comment, a here-document, a secret, or a `#` or `!` an interactive shell would read differently. A line-reading program such as `read -s` in the foreground is never taken for a free prompt. A step runs outside the pane, in a private process and from the folder the run started in, and the card marks it, when it uses a secret (its value is never typed and its output is not shown, only its result), or when an interactive shell would read it differently from a script: an unquoted `#` (a comment for one, an argument for the other), or a `!` outside single quotes (history expansion). Your aliases and functions do apply to the steps typed in the pane, as they do to anything you type. A run started without a pane, from the command line or by an agent, keeps running each step in a private process without output.

Press **Cmd+K** (**Ctrl+K** on Linux) on a row for **Run**, **Pin** or **Unpin**, **Give It a Key…**, **Copy Commands** and **Delete**. **Give It a Key…** opens the shortcut form with the workflow already chosen. **Delete** removes the workflow and offers **Undo**; **Cmd+Z** does the same while the offer shows.

## Save and run a workflow through Core

**Not in release 1.0.0.** These actions are available in builds that include the saved workflow action registry. Run `seyal --ctl help workflow.run` to check your build. Workflows are reached through the CLI, MCP and agents only. The window has no workflow list, picker or run card yet, and a run always uses its own child process, never your pane.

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

- Use `workflow.list` with `query` to search names and commands. Include `project` to search the project library as well. Use `workflow.get` to read a complete saved definition. New saves are capped at 128 definitions per library. For file-backed libraries, `workflow.list` reports malformed files and library overflow in `errors`.
- Use `workflow.check` with `id` or draft `source` to validate the definition. With the required answers supplied, it returns a shell-specific preview. Secret prompts use variable references in the preview. Supported prompts include text, list, yes or no, file, folder, server, cluster, pod, and secret.
- To run, pass `id` to `workflow.run`. When supplying prompt values, include the current `revision` from `workflow.get` or `workflow.check`. Send ordinary values in `answers` and secret values in `secrets`, keyed by prompt name. A project workflow asks the person to review the exact definition before first use and after a change or rename. Pass the reviewed revision as `review_revision`. Core asks for a separate, single-use `confirm_target` and names the protected target, including a saved SSH destination or explicit Kubernetes context it can read from a simple step command. This includes SSH forwarding and simple `scp`, `sftp`, and SSH-based `rsync` transfers with a literal destination. When a command names several possible targets, Core asks about each protected one. Static detection reads simple commands with literal arguments and explicit destinations, so shell expansions, redirections, compound commands, wrappers, unsupported transfer options and implicit Kubernetes contexts can go undetected.
- With `session`, Core uses the verified local pane context. Without `session`, use `cwd` and optionally specify `shell` as bash, zsh or fish. Without `session`, each step runs in its own Core-owned child and the next starts only after an exit status of zero; steps have separate shell state. **Not in release 1.0.0.** With a `session` that is a local login shell at an empty prompt, the steps are typed into that pane one by one through the same checked input as other automation, and their end and exit status come from the shell's own command reports (`mode` is `pane`), or as one joined line when the shell is not zsh and has not shown that it reports command text (`mode` is `joined`); a start is refused while another workflow runs in the same pane or the prompt is not empty. Run records add `mode`, `durations_ms`, `outside`, `waiting` and `ended`, never output. When the Core stays running, reopening a window can read the same run with `workflow.runs`.
- A run has one Activity entry with step status. `workflow.stop` stops the running step. `workflow.resume` retries the failed step with the original answers while the owner Core still holds them. After a service restart, supply the answers and secrets again. An interrupted step with an unknown result cannot be retried through the failed-step action. As with jobs, a child can survive an unexpected Core exit, and a process that detaches from the step’s process group can survive Stop.
- `workflow.run` with `type_only: true` inserts one control-free line at a verified empty local shell prompt. Type It requires a session and a workflow without secret prompts.
- Use a client that sends secret answers directly to Core. Secret values are available in the environment of the step’s process group, where your own programs can read them while the step runs. Core omits answers and command output from run records and Activity. Last non-secret answers are available while the Core stays running.
- Use `workflow.import` with explicitly identified TOML, JSON or YAML sources, or pass selected shell history lines. It returns definitions for review and save. Delete a saved workflow with `workflow.delete`, then use `edit.undo` with the returned `undo_revision` to restore it even if the library is full. Undo reports a conflict if the ID has been reused. If the file was removed but the directory could not be synced, the reply includes `durability_warning` alongside the Undo revision.

An agent can ask you to approve a save to the local library. The proposal takes the workflow ID, definition and optional current revision. Use the documented definition fields and send prompt values only when running the saved workflow. To run a workflow in a separate local child, a grant needs permission to start a local job and list its runs, along with the workflow run action. A grant limited to terminal input cannot launch a separate child. For a remote pane, the connected Core can identify that the target is unavailable for this executor. Run actions are explicit and never triggered by connecting or starting the Core.

The action registry revision changes with this feature. Reissue grants that were created under the prior revision before using them with this build.
