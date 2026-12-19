# Seyal Terminal

Unpack the archive, run `./seyal-term`, done. No sibling binaries or package installation are needed. Seyal starts a background service that owns your shells (closing the window does not end them; reopen it to see them again), exposes its built-in MCP server, and registers with installed clients by default. Fresh installs enable the scoped shared MCP profile; existing installations retain their saved choice. It is shown in Settings > Agents as Integrate with installed agents; turn it off there or with `./seyal-term --ctl settings.set '{"key":"mcp.grant","value":false}'`. Anything that needs approval still asks you. See `docs/mcp-permissions.md`. (Not in release 2026.12.16)

Use `./seyal-term --ctl <action> [json-params]` for the bundled command line, or `./seyal-term --mcp` as an MCP stdio server.

To connect MCP manually, configure the command as the absolute path to `seyal-term` with the single argument `--mcp`.

On macOS, `make bundle` builds an ad-hoc signed `Seyal.app` for local testing. Public downloads require verified release artifacts. The bundled CLI is `Seyal.app/Contents/MacOS/seyal-term --ctl ...`.
Sessions: `./seyal-term --session NAME` opens a named session, `./seyal-term session list` lists running and saved ones, `./seyal-term --stop-all` ends every service. Command palette: "Quit Seyal and end all shells" (`app.quit_all`).
