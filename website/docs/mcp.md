# Connect an agent with MCP

MCP lets a compatible assistant call Seyal tools. You can run coding agents in panes without enabling MCP.

## Register the server

Seyal Terminal attempts to register with installed Claude Code and Codex clients at startup. Registration only records how to start the server. For manual setup, add a **stdio** server with:

- **Name** `seyal`
- **Command** `/Applications/Seyal.app/Contents/MacOS/seyal-term` (adjust to match the install location)
- **Argument** `--mcp`

For the separate headless product, point the client at `seyal-mcp` with no arguments. Start the intended Seyal runtime before testing.

## Choose access

For a narrowly authorized client, use a scoped MCP token and pass it through the client's `SEYAL_TOKEN` environment setting. Review the token preview for actions, targets, and expiry before confirming it. The [MCP permission reference](https://github.com/seyal-org/seyal/blob/main/docs/mcp-permissions.md) describes issuance and revocation.

For a trusted local desktop setup, you can opt in to the shared MCP profile:

```sh
seyal --ctl settings.set '{"key":"mcp.grant","value":true}'
```

The shared profile can allow terminal input and command execution under your user account. To limit a client's calls to read scope, set `SEYAL_SCOPES=read` in that client's server environment. This narrows that client alone. Use a scoped token when you want to grant access to one client without enabling the shared profile.

## Verify and revoke

Ask the client to list Seyal agents through its MCP tools. An empty list is a valid response if there are no recognized agents. If the client reports that the MCP profile is off, check its token or the grant on the runtime you meant to connect to.

To turn off the shared profile, run:

```sh
seyal --ctl settings.set '{"key":"mcp.grant","value":false}'
```

Revoke separately issued tokens through the token controls. Treat a token like a password and keep it out of prompts, terminal output, and support reports.

[Agent guide](agent-guide.md) · [Troubleshooting](troubleshooting.md)
