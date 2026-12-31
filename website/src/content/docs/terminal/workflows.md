---
title: "Everyday workflows"
description: "Use panes, Git worktrees, jobs, and requests together."
---

## Set up a project workspace

Put your main shell or coding agent in one pane. Split right for tests or logs, and open a new tab when you want a separate layout for the same project. Use **Cmd+Shift+G** to inspect changed files while keeping the terminal visible.

## Follow links in terminal output

Hold **Cmd** on macOS or **Ctrl** on Linux and click a link in agent output. HTTP and HTTPS links open in your browser. Local files and folders are shown in your file manager. Seyal refuses scripts, programs and bundles. It accepts plain links, OSC 8 hyperlinks, and inline Markdown links such as `[Screenshot](./artifacts/preview.png)`.

A relative path starts from the verified working directory of a local pane. An absolute path or a local `file://` URL names its own location. If a file is missing or a link uses an unsupported scheme, Seyal shows why it could not follow the link. Reference-style Markdown, destinations containing spaces, and file URLs naming another host are unsupported.

**Not in release 0.0.1-beta.6.** Supported local documents, such as Rust source, text, PDFs and images, open in their default app instead of the file manager. Paths with a line number, like `src/lib.rs:42`, work when the file exists.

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
