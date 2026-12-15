# CLI and headless runtime

Start Seyal, then use its bundled CLI from a shell. Replace `seyal` with the absolute path to `seyal-term` when the cask link is unavailable.

```sh
seyal --ctl actions.list
seyal --ctl layout.get
seyal --ctl session.list
seyal --ctl agent.list
```

The action list shows parameters and scopes for your running version. Commands take a JSON object when they need parameters. For example, to read output, run `seyal --ctl session.read '{"session":"SESSION_ID"}'` after replacing `SESSION_ID` with the ID from `session.list`. A workspace, pane, and terminal session have different IDs.

## Named service sessions

Use a name to keep a separate runtime and layout. Open or attach with `seyal --session work`. List running and saved service sessions with `seyal session list`. Add the session name to a CLI call to address that runtime:

```sh
seyal --ctl --session work session.list
```

## Run without a window

Where you have the separate Core package, run `seyald` in one shell and use `seyalctl` from another. The same actions work as `seyalctl actions.list` and `seyalctl session.list`. The headless MCP executable is `seyal-mcp`.

The desktop and headless runtimes can contend for the default local socket. Check which service you intend to use before starting another. See the [service reference](https://github.com/seyal-org/seyal/blob/main/docs/service.md) for named sockets and lifecycle behavior.

For scripting, inspect the result before performing the next action. On a timeout or `outcome_uncertain`, check the actual state before retrying a write.

[Connect an MCP client](mcp.md) or [troubleshoot the CLI](troubleshooting.md).
