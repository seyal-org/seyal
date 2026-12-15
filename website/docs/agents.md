# Run coding agents

Run an installed coding agent in a Seyal pane to keep its prompt, output, and shell in the same workspace as your tests and logs.

1. Open your project in a shell and start the agent with its usual command, such as `claude` or `codex`.
2. Split the pane and use the second shell for tests, logs, or Git commands.
3. Use the pane header, sidebar, or bell to see which agent may need attention. Press **Cmd+J** to jump to a blocked agent and read its prompt before answering.

## Understand status and detection

| What you see | How to use it |
| --- | --- |
| Working | The agent appears active. Check the pane for progress. |
| Blocked | Inspect the prompt for a question or approval. |
| Done | Review the output and verify the result, such as by checking the diff or running tests. |
| Idle or no status | Check the pane directly. Detection can miss output from a changed interface or a wrapper process. |

**Observed** status comes from detection. **Claimed** status comes from an agent report. Running an agent in a shell works independently of status recognition. Use `seyal --ctl agent.list` to see the entries recognized by the running service.

Optional Claude Code and Codex hooks let the agents report state. Preview the proposed client configuration changes first:

```sh
seyal --ctl hook install claude
seyal --ctl hook install codex
```

Apply only the hook you want by repeating its command with `--yes`. The first edit keeps a backup. The Codex hook event names still need live verification. See the [hook reference](https://github.com/seyal-org/seyal/blob/main/docs/config.md#config-file-themes-and-agent-hooks).

Closing the window leaves agents running in their shells. After a service restart, the restored panes contain fresh shells. Use the agent's own resume feature if it has one.

[Let an agent use Seyal tools](mcp.md) or [read the agent guide](agent-guide.md).
