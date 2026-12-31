---
title: CLI reference
description: Discover actions, target the right Seyal runtime, and handle command results in scripts.
---

Use the CLI to inspect and control the same runtime that owns your terminal sessions. On desktop, open Seyal first and run `seyal --ctl`. With the separate [headless runtime](/reference/headless/), use `seyalctl`. If the desktop cask link is unavailable, substitute the absolute path to the bundled `seyal-term` executable for `seyal`.

`seyal --help` describes the app’s launch modes and `seyal --version` reports its release. Both exit with status 0. An unrecognized top-level argument exits with status 2. `seyal --ctl --version` reports the CLI package version.

## Launch options

| Command | What it does |
| --- | --- |
| `seyal` | Open the window |
| `seyal --session NAME` | Open the window of a [named service](#select-a-named-service) |
| `seyal --window-size WIDTHxHEIGHT` | Open the window at a given size |
| `seyal session list` | List running and saved services |
| `seyal session start NAME` | Start a named service |
| `seyal --service` | Run the background service without a window |
| `seyal --ctl ACTION` | Call an action |
| `seyal --mcp` | Serve [MCP](/reference/mcp/) over standard input and output |
| `seyal --local` | Open a window that runs its own shells. They end when it closes |
| `seyal --stop-all` | Stop every background service of this channel and **end all their shells** |
| `seyal --help`, `seyal --version` | Print help or the installed release |

`--service`, `--ctl` and `--mcp` also take `--session NAME`.

## Discover actions

```sh
seyal --ctl actions.list
seyal --ctl help session.read
seyal --ctl --json help session.read
```

`actions.list` describes the running service's actions, parameters, and permission scopes. `help` can read the CLI's built-in registry when a service is unavailable. `seyal --ctl skill` prints an agent guide generated for the installed CLI version. The [action reference](/reference/actions/) lists every action by what it works on.

## Call an action

Pass the action name followed by an optional JSON object as a single shell argument. Single quotes around the JSON work in Bash and Zsh.

```sh
seyal --ctl layout.get
seyal --ctl session.list
seyal --ctl agent.list '{"limit":10}'
```

The layout contains workspaces, tabs, and panes. A pane displays a terminal session. Use the session ID returned by `session.list` to read a screen.

```sh
seyal --ctl session.read '{"session":"SESSION_ID"}'
```

Replace `SESSION_ID` with the returned ID. Choose targets from the current runtime. IDs taken from another service can refer to different sessions.

Open a saved SSH profile beside a pane or in a new tab in that pane's workspace with `remote.open_session`. Pass its stable host ID from `host.list` and a live pane anchor. A saved profile's `forward_agent` value defaults to false and explicitly overrides `ForwardAgent` in SSH config for this pane; other applicable SSH config settings still apply.

| Placement | Example |
|---|---|
| Split right | `seyal --ctl remote.open_session '{"host_id":"HOST_ID","pane":"PANE_ID","placement":"split","dir":"right"}'` |
| New tab | `seyal --ctl remote.open_session '{"host_id":"HOST_ID","pane":"PANE_ID","placement":"new_tab"}'` |

## Select a named service

Open or attach to a named desktop service with `seyal --session work`. List running and saved services with `seyal session list`. Target that service with the same name in CLI mode.

```sh
seyal --ctl --session work session.list
```

Outside Seyal, set `SEYAL_SOCKET` to select a specific service. Inside a pane, `seyalctl` uses the pane’s inherited service route and scoped token. This also works for named sessions and custom socket directories. If the pane’s service cannot be reached, the command stops.

## Use Seyal from an agent pane

From an agent that can run local commands in its pane, prefer the CLI supplied by Seyal:

```sh
"$SEYAL_CLI" --json core.info
```

The CLI uses the pane's existing access. A client can use an already configured [MCP connection](/reference/mcp/) to the same service when local command execution is unavailable. After an action or credential refusal, show the reason and ask the person to review access before retrying. Keep the original connection's grant in effect.

## Use results in scripts

Use `--json` for compact JSON and check the exit status before using a result. With generic action calls, the CLI reports these exit statuses.

| Status | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Action error |
| 2 | Usage or invalid parameters |
| 3 | Service unreachable |
| 4 | Permission denied |
| 5 | Target or action missing |

Some subcommands have their own exit behavior. For example, `seyal --ctl run --wait` can return the child command's exit status or 124 on timeout.

To follow events from a running service, use `seyal --ctl events`. Pass a known event sequence number after `events` to resume from that point. If continuity is lost, read the current state again. See [Socket API](/reference/socket-api/) for event cursors.

With `--json`, generic action connection and request errors include `error.outcome` and `error.mcp_fallback`. The value `true` indicates the local socket was unavailable before the request was sent. An authorization refusal, a socket identity failure, or an incompatible service keeps this value false. If the outcome is `unknown` or the service reports `outcome_uncertain`, look up the actual state before retrying a write. See [Troubleshooting](/help/troubleshooting/) for connection and grant errors.
