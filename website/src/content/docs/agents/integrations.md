---
title: Agent integrations
description: Connect Claude Code or Codex, install optional lifecycle hooks, and check provider resume support.
---

Seyal can observe an agent's terminal, accept status reports from a hook, and provide tools to an agent over MCP. Enable the parts you need for your workflow.

## Install lifecycle hooks

Claude Code and Codex can report status through their own hook configuration. With Seyal open, preview the changes for your installed agent:

```sh
seyal --ctl hook install claude
seyal --ctl hook install codex
```

Review the diff and repeat the relevant command with `--yes` to apply it. The headless equivalent uses `seyalctl hook install`.

**Not in release 2026.12.16.** If the installer prints `written` followed by the warning below, it wrote the hook configuration file. Reporting requires a `seyalctl` that Seyal can find next to the program or through the absolute path in `SEYAL_CLI`.

```text
warning: no seyalctl was found next to this program or at the path in SEYAL_CLI, so the installed hooks cannot report anything yet; install seyalctl (it ships with the app) or set SEYAL_CLI to its path
```

| Agent | Configuration | Reports |
| --- | --- | --- |
| Claude Code | `~/.claude/settings.json` | Prompt submission, notifications, turn stop, and sub-agent start or stop |
| Codex | `~/.codex/hooks.json` | Prompt submission, permission requests, and turn stop |

The first edit to an existing configuration keeps a `.before-seyal` backup. Installing again preserves existing Seyal entries. Apply hook changes using the agent's normal config-loading behavior. Codex's configured event names have yet to be verified against a live Codex session.

## Verify or remove a hook

Open an agent in a Seyal pane. From a second shell, use `seyal --ctl agent.list` to check the agent’s state and `source`. Release 2026.12.16 does not bundle `seyalctl`. Without a separately discoverable helper, `SEYAL_CLI` is unset and hooks that use it cannot report. Hook-based reporting by real Claude Code or Codex sessions was not tested for this release.

The development macOS bundle includes `seyalctl` next to `seyal-term`. When Core finds the helper, it sets `SEYAL_CLI` in new panes. (**Not in release 2026.12.16**) Agents launched through `agent.start` can report with `SEYAL_AGENT_REPORT`. See [agent reporting](/build/agent-reporting/).

To remove Seyal entries, preview `seyal --ctl hook uninstall claude` or `seyal --ctl hook uninstall codex`, then repeat with `--yes` after reviewing the changes. Uninstall preserves entries without Seyal's marker.

## Connect MCP

The desktop attempts to register its MCP server with installed clients at startup when `integrations.auto_register` is on, which is the default. On the development branch, automatic registration also requires `mcp.grant` to be on. (**Not in release 2026.12.16**)

MCP registration tells the client how to launch the server. A fresh installation enables `mcp.grant` by default, so a local client without a token can use the shared profile as soon as it connects. Actions that require approval still ask. Existing installations keep their earlier choice. (**Not in release 2026.12.16**) In the release the shared profile defaults to off.

For access limited to a specific client, issue a scoped token. See [MCP setup and permissions](/reference/mcp/) for manual registration, scoped tokens, and revocation.

## Resume a provider conversation

Seyal knows launch forms for Claude Code and Codex when you supply a provider session ID to `agent.start` as `resume`. Use the ID from the agent provider, which differs from Seyal's agent name, pane ID, and terminal session ID. Live provider resume is unverified. Keep the provider's own resume instructions available when recovering after a service restart.
