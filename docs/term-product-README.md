# Seyal Terminal

Unpack the archive, run `./seyal-term`, done. No sibling binaries or package installation are needed. Seyal starts a background service that owns your shells. If you keep it running, reopen the window to return to the same shells. The service exposes its built-in MCP server and registers with installed clients by default. Fresh installs enable the scoped shared MCP profile; existing installations retain their saved choice. It is shown in Settings > Agents as Integrate with installed agents; turn it off there or with `./seyal-term --ctl settings.set '{"key":"mcp.grant","value":false}'`. Anything that needs approval still asks you. See `docs/mcp-permissions.md`. (Not in release 2026.12.16)

Use `./seyal-term --ctl <action> [json-params]` for the bundled command line, or `./seyal-term --mcp` as an MCP stdio server.

To connect MCP manually, configure the command as the absolute path to `seyal-term` with the single argument `--mcp`.

### Run channels side by side on macOS

| Use | Local build and launch | App in `target/` | Installed command |
| --- | --- | --- | --- |
| Daily terminal | `make run CHANNEL=release` | `Seyal.app` | `seyal` |
| Test a beta candidate | `make run CHANNEL=beta` | `Seyal Beta.app` | `seyal-beta` |
| Test source changes | `make run` | `Seyal-Dev.app` | `seyal-dev` |

For a daily terminal, prefer the installed production app once a stable release is available.
Local builds are ad-hoc signed. `make bundle CHANNEL=beta` builds without opening a window.
`make install-cli CHANNEL=beta` offers to link that bundle to `~/.local/bin/seyal-beta`.
Run the equivalent command for another channel to install its own CLI link. Each command
can take `--ctl` for service actions, including from outside a Seyal pane.

The three apps use the same logo with green, blue and amber accents respectively. Each has its
own helper service, socket, configuration, state and MCP registration. Production keeps the
paths used by earlier releases. Betas that still ship as `Seyal.app` use those legacy paths.
The first isolated beta starts with a fresh layout and does not move sockets, live shells,
credentials or saved data. You can copy settings from the old config file if needed.
`make run` uses the selected channel’s default paths. It also respects explicit socket,
state and config overrides, so give each channel separate override paths if using them.
Use the target channel’s CLI from outside Seyal or from that channel’s own pane.
Explicit sockets require a same-channel service. Each channel owns its Git checkpoints,
generated worktree locations, and saved paste images. Git projects, shell home files,
and provider settings explicitly modified by integrations remain normal user resources.

Sessions: `./seyal-term --session NAME` opens a named session, `./seyal-term session list` lists running and saved ones, `./seyal-term --stop-all` ends every service. In the release palette, select `app.quit_all` and confirm. On the development branch, search for and select **Quit Seyal and End All Shells** (`core.stop`), and confirm in the card. (**Not in release 2026.12.16** applies to the development command.) See [service behavior](service.md).
