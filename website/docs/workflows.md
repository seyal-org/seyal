# Workflows

Use the [action palette](terminal.md) to look up available actions in the window. For scripts, use `seyal --ctl actions.list` to see current parameters and scopes. Availability depends on the runtime, platform, and caller's grant.

## Isolate a Git task

Use a separate Git worktree when two tasks need independent checkouts of the same repository. Check existing worktrees with `worktree.list`, create one with `worktree.create`, and use its path as the working directory for your shell or agent. Review pending changes before using `worktree.remove`.

## Check jobs and requests

- **Jobs** run commands in the runtime. Inspect jobs with `job.list`, read output with `job.output`, and use `job.wait` when your next step depends on completion.
- **Requests** are questions and decisions that need an answer. Use `request.list` to see them and read the specific question before answering it.
- **Approvals** authorize an action. Open pending approvals with **Cmd+Shift+A**. Review the requested action and target, then press **Y** to approve or **N** to reject. A question from an agent and an authorization to act are separate.

## Work with hosts and browsers

Seyal can use configured SSH hosts for remote work. `host.list` shows saved entries available to the caller. Verify the target and its SSH host identity before sending commands. A dropped connection can leave a remote operation's result uncertain. Check remote state before retrying a write.

The agent browser uses an installed Chromium-family browser. `browser.list` shows its sessions and `browser.snapshot` reads a page's accessibility structure. Use the configured browser executable if discovery fails. The browser currently has headless Linux verification. Headed operation and macOS remain unverified.

## Manage plugins

Use `plugin.list` to see installed plugins. Review a plugin's source and intended permissions before installing or activating it. Plugins can run local code. Seyal checks the recorded revision and content before use, so changed files can require reviewing and linking the plugin again.

[CLI and headless runtime](cli.md) · [Configure Seyal](configuration.md)
