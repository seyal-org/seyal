## Choose a connection

Inside a Seyal pane, prefer the local shell and the CLI supplied by the pane:

    "$SEYAL_CLI" --json core.info

The CLI finds the pane's service and uses its existing grant. Do not read or copy the pane token.
Use the same CLI for actions when this route works. If shell execution or the CLI is unavailable, or
the CLI reports `error.mcp_fallback: true`, use an already configured Seyal MCP connection only
when it is known to target the same workspace and service.

Stop and show the reason if the host declines permission to run the command, Seyal denies the
action, or Seyal rejects the connection's credentials. Keep that refusal in effect across routes.
For a disabled shared MCP connection, direct the person to **Settings > Agents > Integrate with
installed agents**. For rejected pane credentials, ask them to reconnect from the owning pane.
For a restricted action or target, explain what was refused and let the person review the grant.
Never change consent yourself. Retry only after the person has addressed the refusal.

If a request might have reached Seyal but its outcome is unknown, read the current state using an
authorized connection before trying the action again.
