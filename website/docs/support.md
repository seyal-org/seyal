# Support and privacy

## Report a problem

For a reproducible non-security issue, use the [Seyal issue tracker](https://github.com/seyal-org/seyal/issues). Include the release version, platform, install method, steps to reproduce, expected result, and actual error. Redact tokens, terminal contents, project paths, and customer data from attachments and logs.

For security vulnerabilities, follow the [private reporting instructions](https://github.com/seyal-org/seyal/blob/main/SECURITY.md).

## Updates and local data

If you installed the cask, update with `brew upgrade --cask seyal-org/tap/seyal`. For manual installs, get the newer archive from [project releases](https://github.com/seyal-org/seyal/releases). Save your work before replacing the app or restarting the service. See the [upgrade notes](https://github.com/seyal-org/seyal/blob/main/docs/upgrade.md) for compatibility changes.

Seyal stores its local runtime state under `~/.local/state/seyal-next` by default and reads configuration from `~/.config/seyal/config.toml`. Seyal does not collect telemetry or analytics. Commands run in shells, agents, plugins, hooks, browser sessions, and explicitly configured integrations can make network requests. MCP access runs under your local user account. See the [security and data reference](https://github.com/seyal-org/seyal/blob/main/docs/security.md).

[Back to Seyal documentation](index.md)
