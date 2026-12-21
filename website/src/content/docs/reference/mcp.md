---
title: MCP reference
description: Register Seyal as a stdio MCP server, give a client access, and verify or revoke the grant.
---

An MCP-compatible client can call Seyal actions through a stdio server. Start the Seyal runtime that owns your sessions before testing calls. Coding agents can also run normally in panes without MCP.

## Register the server

At startup, the desktop attempts to register the server with installed clients when `integrations.auto_register` is on, which is the default. On the development branch, it also checks that `mcp.grant` is on. (**Not in release 2026.12.16**)

For a manual setup, add an MCP server named `seyal` with **stdio** transport, the absolute path to the bundled executable, and one argument, `--mcp`. For a standard macOS install the executable is `/Applications/Seyal.app/Contents/MacOS/seyal-term`. Adjust it if the app lives elsewhere.

With [Seyal Core](/reference/headless/), configure the `seyal-mcp` executable with no arguments. Core can preview its built-in registration commands.

```sh
seyalctl setup --dry-run
```

Run `seyalctl setup` to register both supported clients found on the machine, or `seyalctl setup codex` to register only Codex. See [Agent integrations](/agents/integrations/) for the individual agent setup paths.

## Grant access

Registration tells the client how to start the adapter. To allow requests, use a scoped token, an inherited Seyal pane grant, or the shared MCP profile.

### Grant access to a specific client

Use `seyal --ctl help token.issue` to inspect the installed token interface. This example previews a read-only grant that expires in 10 minutes.

```sh
seyal --ctl token.issue '{"profile":"mcp","kind":"agent","label":"My MCP client","subject":"my-mcp-client","scopes":["read"],"ttl_secs":600}'
```

Review the actions, targets, and expiration before repeating the request with `"confirm":true` and the returned `"digest"` in the same JSON object. Pass the issued secret as `SEYAL_TOKEN` through the client's server environment. Keep it out of prompts, logs, and support reports.

A client launched inside a Seyal pane can inherit `SEYAL_PANE_TOKEN`. Its pane grant can restrict the targets available to that client. A token bound to a connection is checked for expiry and revocation. See [Update Seyal](/help/updates/#before-restarting-the-service) before upgrading across policy revisions.

### Allow one MCP client to open one saved host in one pane

The shared MCP profile and the `mcp` token profile do not include `remote.open_session`. To allow this one action, issue an unprofiled custom token with exactly that action and both target IDs. (**Not in release 2026.12.16**)

| Preview command | Availability |
|---|---|
| `seyal --ctl token.issue '{"label":"Saved SSH opener","kind":"agent","subject":"saved-ssh-opener","scopes":["read","control"],"actions":["remote.open_session"],"hosts":["HOST_ID"],"panes":["PANE_ID"],"ttl_secs":600}'` | **Not in release 2026.12.16** |

Review the preview and repeat it with `"confirm":true` and the returned `"digest"`. The action needs both `read` and `control`; `core.restrict` cannot grant it, and a grant from the MCP profile remains denied. Start that MCP adapter with the issued secret as `SEYAL_TOKEN` and set `SEYAL_MCP_PROFILE=full` in its environment so discovery lists the allowed action. The discovery setting does not grant access. A narrower `SEYAL_SCOPES` may still reduce the grant. (**Not in release 2026.12.16**)

### Shared profile

In release 2026.12.16, the shared profile is off by default. On the development branch, a fresh installation enables `mcp.grant` by default. Local adapters without a token can use the shared `mcp` profile on connection, and existing installations keep their prior choice. Actions that require approval still ask. The switch is **Settings > Agents > Integrate with installed agents**. (**Not in release 2026.12.16**)

Use the following command to enable the shared profile on the running service.

```sh
seyal --ctl settings.set '{"key":"mcp.grant","value":true}'
```

The shared profile permits reading, terminal input, task actions, and session control. It does not grant approval authority, secret access, clipboard access, or remote-host targets. Terminal execution runs under your local user account. Set `SEYAL_SCOPES=read` in a client's server environment to narrow that client's connection. A scope setting cannot expand an issued grant.

## Discover tools and verify

Ask the MCP client to use `tools/list` and try a read action such as listing the recognized agents. An empty agent list is a valid result. The curated names include `seyal_agent_list` and `seyal_layout_get`. `seyal_call` can dispatch other allowed actions by name. Each call is checked against the grant.

Set `SEYAL_MCP_PROFILE=full` in the client environment to list all tools available to the caller. This changes discovery only. If calls report that the MCP profile is off, check the selected runtime, token or shared grant, and requested scope.

## Revoke access

Set `mcp.grant` to `false` to disable the shared profile. Seyal immediately invokes cleanup for jobs, agents and sessions tracked under that grant. It refuses each shared-profile connection's next call. You can also switch off **Integrate with installed agents** in **Settings > Agents** (**Not in release 2026.12.16**).

Turning the profile on again does not restart what agents scheduled or queued before. (**Not in release 2026.12.16**: there, that work continues when you turn the profile back on.)

In release 2026.12.16, a shared CLI reset that includes `mcp.grant` turns the shared profile off and can immediately stop its tracked work. The development branch enables the shared profile on the same reset (**Not in release 2026.12.16**). To reset another preference, use a [single-key reset](/configure/customize/#reset).

```sh
seyal --ctl settings.set '{"key":"mcp.grant","value":false}'
```

Revoke individually issued tokens with `token.revoke` and the token ID. Change or remove the client's server configuration if it should no longer launch the adapter.

Replace `seyal --ctl` with `seyalctl` for a Core runtime. See the [permission policy](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/mcp-permissions.md) for the complete shared profile and token behavior.
