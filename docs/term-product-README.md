# Seyal Terminal

Unpack the archive, run `./seyal-term`, done. No sibling binaries or package installation are needed. Seyal starts a background service that owns your shells (closing the window does not end them; reopen it to see them again), exposes its built-in MCP server, and registers with installed Claude and Codex clients by default. Registration grants nothing: the MCP server holds no permissions until you run `./seyal-term --ctl settings.set '{"key":"mcp.grant","value":true}'` or give it a token (`docs/mcp-permissions.md`). They can then open panes in the running window.

Use `./seyal-term --ctl <action> [json-params]` for the bundled command line, or `./seyal-term --mcp` as an MCP stdio server.

To connect MCP manually, configure the command as the absolute path to `seyal-term` with the single argument `--mcp`.

On macOS, `make bundle` builds an ad-hoc signed `Seyal.app` for local testing. Public downloads require verified release artifacts. The bundled CLI is `Seyal.app/Contents/MacOS/seyal-term --ctl ...`.
Sessions: `./seyal-term --session NAME` opens a named session, `./seyal-term session list` lists running and saved ones, `./seyal-term --stop-all` ends every service. Command palette: "Quit Seyal and end all shells" (`app.quit_all`).
