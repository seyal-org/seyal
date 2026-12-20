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

| Agent | Configuration | Reports |
| --- | --- | --- |
| Claude Code | `~/.claude/settings.json` | Prompt submission, notifications, turn stop, and sub-agent start or stop |
| Codex | `~/.codex/hooks.json` | Prompt submission, permission requests, and turn stop |

The first edit to an existing configuration keeps a `.before-seyal` backup. Installing again preserves existing Seyal entries. Apply hook changes using the agent's normal config-loading behavior. Codex's configured event names have yet to be verified against a live Codex session.

## Verify or remove a hook

Open an agent in a Seyal pane. From a second shell, run `seyal --ctl agent.list` and look for the agent's state and source while using it. To diagnose a missing report, run `seyal --ctl agent.list` and read the `source`. In release 2026.12.16 a pane does not have `SEYAL_CLI` set by default, because the app bundle contains only `seyal-term`, so a hook that calls `$SEYAL_CLI` cannot report. Agents that Seyal starts with `agent.start` report through `SEYAL_AGENT_REPORT` instead ([how](/build/agent-reporting/)). Hook-based reporting by real Claude Code or Codex sessions was not tested for this release.

To remove Seyal entries, preview `seyal --ctl hook uninstall claude` or `seyal --ctl hook uninstall codex`, then repeat with `--yes` after reviewing the changes. Uninstall preserves entries without Seyal's marker.

## Connect MCP

The desktop attempts to register its MCP server with installed Claude Code and Codex clients at startup, only while both `mcp.grant` and `integrations.auto_register` are on. (**Not in release 2026.12.16**)

MCP registration tells the client how to launch the server. A fresh installation enables `mcp.grant` by default, so a local client without a token can use the shared profile as soon as it connects. Actions that require approval still ask. Existing installations keep their earlier choice. (**Not in release 2026.12.16**) In the release the shared profile defaults to off.

For access limited to a specific client, issue a scoped token. See [MCP setup and permissions](/reference/mcp/) for manual registration, scoped tokens, and revocation.

## Resume a provider conversation

Seyal knows launch forms for Claude Code and Codex when you supply a provider session ID to `agent.start` as `resume`. Use the ID from the agent provider, which differs from Seyal's agent name, pane ID, and terminal session ID. Live provider resume is unverified. Keep the provider's own resume instructions available when recovering after a service restart.
