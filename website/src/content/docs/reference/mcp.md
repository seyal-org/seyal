---
title: MCP reference
description: Register Seyal as a stdio MCP server, give a client access, and verify or revoke the grant.
---

An MCP-compatible client can call Seyal actions through a stdio server. Start the Seyal runtime that owns your sessions before testing calls. Coding agents with local shell tools should use the [pane CLI](/reference/cli/#use-seyal-from-an-agent-pane) first. Use an already configured MCP connection to the same service when local execution or transport is unavailable. If either route denies an action, review the grant before trying again. If a call could have run before losing its reply, verify the current state before repeating it.

## Register the server

At startup, the desktop attempts to register the server with installed clients when `integrations.auto_register` is on, which is the default. It uses the active agent manifest, matching `seyalctl setup`; if that manifest is unavailable or invalid, it stops without using bundled profiles. On the development branch, it also checks that `mcp.grant` is on. (**Not in release 2026.12.16**)

On builds with [channel isolation](/start/install/#run-channels-side-by-side), Beta and
Dev use manual setup so starting a preview build leaves your provider settings alone.
Use the channel's command with `--ctl setup` or register its bundled executable with
`--mcp` under `seyal-dev` or `seyal-beta`.

For a manual setup, add an MCP server named `seyal` with **stdio** transport, the absolute path to the bundled executable, and one argument, `--mcp`. For a standard macOS install the executable is `/Applications/Seyal.app/Contents/MacOS/seyal-term`. Adjust it if the app lives elsewhere.

With [Seyal Core](/reference/headless/), configure the `seyal-mcp` executable with no arguments. Core can preview registration commands without running the profile’s list or add command. **Not in release 2026.12.16**

```sh
seyalctl setup --dry-run
```

With the daemon running and `mcp.grant` enabled, run `seyalctl setup` to register installed clients that have registration forms in the active manifest, or `seyalctl setup codex` to register only Codex. An agent kind is registered through the `mcp_list` and `mcp_add` forms in its manifest entry (built in for Claude and Codex), and unregistered through `mcp_remove`, so a kind you add with `agent.manifest_load` can declare its own; a kind without them is reported as not registrable, never guessed. Each installed agent gets its own result, and a failure for one is shown by name even when another registered. `seyalctl setup` also fails when the stored `seyal` registration names a different program that still exists (for example an older install) and tells you to remove it; the app's start-up registration stays silent about that. **Not in release 2026.12.16**

See [Agent integrations](/agents/integrations/) for the individual agent setup paths.

## Remove the registration

**Not in release 0.0.1-beta.6.** `seyalctl setup --remove` removes the Seyal server from agents whose profiles declare removal. Specify a kind, as in `seyalctl setup codex --remove`, to remove one registration. Add `--dry-run` to preview the command or file edit.

```sh
seyalctl setup --remove --dry-run
```

Removing needs the running service, `mcp.grant` enabled, and the `approve` scope. Run setup from a terminal outside Seyal.

For OpenCode 2.5.1, `seyalctl setup opencode --remove` edits the global `opencode.json` or `opencode.jsonc` under `$XDG_CONFIG_HOME/opencode` (default `~/.config/opencode`). It removes the entry whose local command exactly matches this Seyal installation and preserves other settings and comments. The first edit keeps a private `.before-seyal` copy beside the configuration file. If both files contain the entry, resolve the duplicate in OpenCode's configuration first.

Each agent is reported as `removed`, `not_registered`, `not_installed`, `not_removable`, `other_install` or `failed`. `--any-install` can override `other_install` for CLI removal commands. File-based removal requires an exact match to this installation.

The app registers again at its next start while `integrations.auto_register` and `mcp.grant` are both on. To stay unregistered, turn automatic registration off first, then remove. Seyal does not change either setting for you.

```sh
seyalctl settings.set '{"key":"integrations.auto_register","value":false}'
```

The `integration.unregister` action previews the removal. Pass `"confirm":true` to apply it.

## Grant access

Registration tells the client how to start the adapter. To allow requests, use a scoped token, an inherited Seyal pane grant, or the shared MCP profile.

### Grant access to a specific client

Use `seyal --ctl help token.issue` to inspect the installed token interface. This example previews a read-only grant that expires in 10 minutes.

```sh
seyal --ctl token.issue '{"profile":"mcp","kind":"agent","label":"My MCP client","subject":"my-mcp-client","scopes":["read"],"ttl_secs":600}'
```

Review the actions, targets, and expiration before repeating the request with `"confirm":true` and the returned `"digest"` in the same JSON object. Pass the issued secret as `SEYAL_TOKEN` through the client's server environment. Keep it out of prompts, logs, and support reports.

A local MCP adapter launched inside a Seyal pane can inherit the pane token (`SEYAL_PANE_TOKEN`) and the route to its own service (`SEYAL_PANE_ROUTE`). When the route is present, the adapter verifies the service before transmitting the token. Pane routing for named sessions is not in release 2026.12.16. Its pane grant can restrict the targets available to that client. A token bound to a connection is checked for expiry and revocation. See [Update Seyal](/help/updates/#before-restarting-the-service) before upgrading across policy revisions.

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

The shared profile permits reading, terminal input, task actions, and session control. It does not run a program of the caller's choosing (`job.start`, `script.exec`, `isolation.run`, `session.create`, `pane.new`, `pane.split`, `pane.split_auto`, `pane.restore`, `session.resume`, `tab.create`, `fan.start`, `fan.verify`, or an `argv` or `command` on `agent.start`, `agent.task` and `agent.handover`), close a pane, tab or session of its choosing (`pane.close`, `pane.close_others`, `pane.terminate`, `tab.close`, `tab.close_others`, `session.close`), or grant approval authority, secret access, clipboard access, or remote-host targets. Terminal execution runs under your local user account. It still starts agents by registered kind and ends them with `agent.close`. The profile preview (`token.issue` without `confirm`) lists what it leaves out as `excluded_programs` and `excluded_closing`. To allow one of these actions, issue a token that names the scopes and the actions without a profile (`token.issue` with `scopes` and `actions`); a person at the terminal or the CLI is not limited. Set `SEYAL_SCOPES=read` in a client's server environment to narrow that client's connection. A scope setting cannot expand an issued grant.

With `agent.start` and the `control` scope, a grant can start a registered kind in a split or tab where its target permissions allow it. For example, call `agent.start` with `{"kind":"codex","placement":"tab"}` for an installed Codex. A valid existing grant with these permissions works on the updated service. (**Not in release 2026.12.16**)

If a direct pane or tab creation call is denied, ask the operator to preview a token with `token.issue`, using `scopes` and `actions` to name the required scope and action. After confirming the preview, restart the MCP adapter with the issued token as `SEYAL_TOKEN`. Retrying on the same grant keeps its original permissions. (**Not in release 2026.12.16** applies to the updated denial message.)

## Discover tools and verify

Ask the MCP client to use `tools/list` and try a read action such as listing the recognized agents. An empty agent list is a valid result. The curated names include `seyal_agent_list` and `seyal_layout_get`. `seyal_call` can dispatch other allowed actions by name. **Not in release 2026.12.16:** that includes `thread.transcript`, which an agent in a pane can use to read its descendants' newest assistant messages, or its own newest messages ([coordinate agents](/agents/coordination/#read-an-agents-transcript)). Each call is checked against the grant.

Set `SEYAL_MCP_PROFILE=full` in the client environment to list all tools available to the caller. This changes discovery only. If calls report that the MCP profile is off, check the selected runtime, token or shared grant, and requested scope.

**Unreleased.** With a pane token that can delegate, use `seyal_agent_guide` with `{"workers":true}` to discover eligible profiles. Use `seyal_agent_task` to assign work in that pane’s own tree or start an authorized child. Wait with `seyal_agent_await`, then read the [reply for the assignment](/agents/coordination/#read-an-agents-reply) with `seyal_agent_reply`. Worker discovery requires a live lead or the local owner. An external client with access to `agent.presets` can use `seyal_call` with `{"action":"agent.presets","params":{}}` to get the same profiles as **New Agent Task**.

The older `seyal_agent_handover` name still accepts calls subject to the same permissions. Choose the full profile to see its schema in `tools/list`.

## Long waits and concurrent calls

**Not in release 2026.12.16.** The stdio adapter can run up to eight waits on dedicated connections. Routine calls such as reads and lists use a separate connection and run in input order, with room for eight queued calls. Wait replies can arrive out of order. Match replies by their JSON-RPC `id`. The same grant applies to every connection.

**Not in release 2026.12.16.** Presenting a token with `core.auth` binds the adapter to that token on future waits and reconnects. An adapter already bound to an environment or in-band token refuses a second presentation. If Seyal refuses the presentation or the result is uncertain, later calls require an adapter restart. Use a reusable token to authorize additional connections.

**Not in release 2026.12.16.** A ninth outstanding wait receives JSON-RPC error `-32000` while routine calls can still run. A full routine queue also returns `-32000`. Retry after a call finishes. The reader handles `initialize`, `ping`, and cancellation directly.

**Not in release 2026.12.16.** A call counts as a wait when Seyal would hold it: the waiting actions, `agent.prompt`, `agent.start` with `wait_ready: true`, `agent.delegate` with a `prompt`, and `agent.cancel` unless it passes `wait_ms: 0`. To stop an agent while every wait is busy, call `agent.cancel` with `wait_ms: 0`. It sends the cancel and returns at once without waiting for the agent to stop; read the agent's state afterwards.

**Not in release 2026.12.16.** To cancel a wait, send a `notifications/cancelled` notification with the wait's original JSON-RPC ID in `params.requestId`. A cancelled observation returns error `-32800` on its original ID. An action that may already have changed state returns `outcome_unknown`. Other waits continue.

**Not in release 2026.12.16.** When the client narrows the adapter with `core.restrict`, the adapter applies the same restriction to the connection of every later wait. It keeps up to 32 distinct restrictions for each adapter process. Repeating a restriction it already applied always works. A new one past that limit is refused with `too many distinct restrictions in one session` and is not sent. Restart the adapter to start over.

**Not in release 2026.12.16.** If Seyal refuses a restriction, the connection that asked holds no access. If the connection fails after the restriction was sent, the adapter cannot tell whether it applied. In both cases the adapter refuses later waits and reconnections with an error that ends `restart the adapter`, so no connection holds more than you asked for. A restriction that could not be sent at all changes nothing: retry it. Losing the daemon between calls is not a refusal: the adapter reconnects on the next call and applies the restrictions again.

## Revoke access

Set `mcp.grant` to `false` to disable the shared profile. Seyal immediately invokes cleanup for jobs, agents and sessions tracked under that grant. It refuses each shared-profile connection's next call. You can also switch off **Integrate with installed agents** in **Settings > Agents** (**Not in release 2026.12.16**).

Turning the profile on again does not restart what agents scheduled or queued before. (**Not in release 2026.12.16**: there, that work continues when you turn the profile back on.)

In release 2026.12.16, a shared CLI reset that includes `mcp.grant` turns the shared profile off and can immediately stop its tracked work. The development branch enables the shared profile on the same reset (**Not in release 2026.12.16**). To reset another preference, use a [single-key reset](/configure/customize/#reset).

```sh
seyal --ctl settings.set '{"key":"mcp.grant","value":false}'
```

Revoke individually issued tokens with `token.revoke` and the token ID. Work the token started after you approved a request for it stops too, as does work it started on another machine through `host.api`, and messages it left waiting are not sent. (**Not in release 2026.12.16**: there, work started through an approval or on another machine keeps running.) Change or remove the client's server configuration if it should no longer launch the adapter.

Replace `seyal --ctl` with `seyalctl` for a Core runtime. See the [permission policy](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/mcp-permissions.md) for the complete shared profile and token behavior.

**Not in release 2026.12.16.** Cancelling a wait after dispatching an action that can change state can return `outcome_unknown`. Inspect the target before retrying. For example, `agent.get` can show the submission stamp of a prompt that was already sent.
