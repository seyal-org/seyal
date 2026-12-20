---
title: Agents
description: Run coding agents in panes, understand their status, and find the ones that need your attention.
---

Run your coding agent in a Seyal pane to keep its conversation beside your editor, tests, or logs. The pane stays connected to the agent's terminal process when you close the window and reopen it while the service is running.

## Start an agent

1. Open your project directory in a pane and start the installed agent as you normally would.
2. Press **Cmd+D** to split right. Use the new pane for tests or logs while the agent works.
3. Look in the pane header or sidebar for an agent status. Click an entry in the bell to jump to that pane, or press **Cmd+J** to cycle through blocked agents.

For agents you launch regularly, search the command palette for agent actions. The installed agent's own sign-in and permissions still apply.

When one agent is ready for a second opinion, [hand off a review](/agents/coordination/) with the relevant notes and track its reply. For changes in parallel, put each writer in its own [Git worktree](/terminal/git-review/).

## Supported agents

| How you use Seyal | Agents |
| --- | --- |
| Built-in detection rules | Claude Code and Codex |
| Known launch commands | Claude Code, Codex, Gemini CLI, OpenCode, Amp, Pi, Droid, GitHub Copilot CLI, and Bob Shell (`bob`; launch only). **Not in release 2026.12.16** |
| Optional hooks and automatic MCP registration | Claude Code and Codex |

Other agents can run as ordinary terminal programs. To launch one as a tracked agent, supply its command and arguments through [agent automation](/agents/automation/). The detection rules, launch commands, and hooks each serve a different purpose. Check the rules available on your running version with `seyal --ctl agent.manifest`.

## How status works

| State | What to check |
| --- | --- |
| Idle | The agent appears ready for input. Read its current screen before submitting a prompt. |
| Working | The agent appears active. Review its output for progress. |
| Blocked | The agent may need input or approval. Open the pane and read the exact request. |
| Done | Review the result and verify it in your project. |
| Unknown | Seyal has no reliable state yet. Open the pane to see what's happening. |

**Observed** indicates that Seyal inferred the state from terminal output. **Claimed** indicates that the agent or a hook reported it. The API calls the latter source `reported`. A status is a navigation cue. Verify completion through evidence such as a test result or diff.

If you expect a prompt but see no blocked state, inspect the pane directly. A new agent version, unusual prompt, or wrapper can change what Seyal can detect. `agent.explain` shows the rule and evidence for a tracked agent, while `agent.discover` shows what Seyal sees in its process tree.

## Detection manifests and labels

Detection manifests describe process names and terminal patterns for particular agent kinds. Inspect the active manifest with `agent.manifest`. If you maintain custom rules, use `agent.manifest_load` to merge a local manifest, and `agent.manifest_rollback` to restore the previous one. Invalid manifests leave the active rules in place. A load that changes what an existing agent kind launches (its command, resume form, or model, effort and permission arguments) or which hooks it installs (its `hooks` profile, see [agent integrations](/agents/integrations/)) needs the `approve` scope, so a token or MCP grant can tune detection rules but cannot swap the program a kind runs. **Not in release 2026.12.16**

A manifest kind that names a `command` is listed by `integration.inventory` with `"source": "manifest"` (a built-in kind reports `"builtin"` until you override its command), and `agent.start` launches it from that command when you give no `argv`. The same command is used by presets and fan-out. **Not in release 2026.12.16**

Use a descriptive name when [starting a tracked agent](/agents/automation/). To add a display alias or labels to an existing agent, run `agent.label` with its registered name. For example, after finding an agent named `review` with `agent.list`:

```sh
seyal --ctl agent.label '{"agent":"review","alias":"Review test failures","labels":{"project":"example"}}'
```

## Reopen or resume

Closing the window keeps the local service and its agents running. Open the same named runtime to reattach to it. After a service restart, expect fresh shells in restored panes. If your provider supports resuming a saved conversation, use its resume command with the corresponding provider session ID. See [integrations](/agents/integrations/) for how reporters and known provider resume forms fit together.
