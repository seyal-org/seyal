---
title: Add Seyal support to an agent
description: Report agent lifecycle changes from a process running in a Seyal pane.
---

An agent can report its state from inside a Seyal-managed terminal. Use the pane's supplied CLI and identity so the report applies to the same terminal the user sees.

## Report state from a pane

In release 2026.12.16 every agent that Seyal starts gets environment variables including `SEYAL_AGENT_NAME`, `SEYAL_AGENT_TOKEN` and `SEYAL_AGENT_REPORT`. Append one JSON line per change to the report file:

```sh
printf '{"token":"%s","seq":%s,"state":"%s","message":"%s"}\n' \
  "$SEYAL_AGENT_TOKEN" 1 working "writing the change" >> "$SEYAL_AGENT_REPORT"
```

Use a rising `seq`. Report `blocked` when you need input or approval, `done` when the work finishes, and `idle` when ready for another prompt. The token identifies your agent only, so never print or log it. A runnable example is [Run two agents side by side](/agents/side-by-side/).

`SEYAL_CLI` is **not** set in this release, so an example that depends on it does nothing. Without the file channel you can still call `seyal --ctl agent.report '{"agent":"NAME","state":"working"}'` from the same machine, as yourself at the terminal.

Seyal accepts a state only from the agent itself or from you. A script, MCP client or scoped token that is neither the agent's own pane nor you must pass the agent's own token as `agent_token` (the value of `SEYAL_AGENT_TOKEN`), or `agent.report` is refused with `denied`. A hook written for the older behaviour, which sent no token, stops working: add `"agent_token"` to its call, or install Seyal's own hooks again with `seyal --ctl hook install <agent> --yes`.

Seyal shows what it observes as well as what you report. A question still visible on screen keeps the pane marked as needing the user until the screen changes.

## Correlate a report with a run

**Development builds.** Core assigns a new `run_id` when an agent starts. The child receives it in `SEYAL_RUN`. The ID stays with the agent through a rename or a successful live handoff. A new agent with the same name gets a different ID. Use `parent_run_id` and `root_run_id` to follow its original delegation tree after a parent closes.

Include `run_id` with a file report or an `agent.report` call to reject a delayed report for a replaced agent. The ID grants no permissions. Keep using your private reporting channel and include the exact submission session and generation for a turn result.

## Add an agent with a profile file

**Not in release 2026.12.16.** On the development branch a new agent is a data file, not a code change. Save one TOML file per agent as `agents/<id>.toml` in your Seyal config folder (next to `config.toml`; it follows `$SEYAL_CONFIG` and `$XDG_CONFIG_HOME`). The file name must match `id`. Seyal reads the folder at startup.

```toml
id = "example"
version = "1"
engine = 1
display = "Example Agent"

[detect]
process_names = ["example"]        # the program name; `npx example` and `node .../example/cli.js` count too
identify = ["example agent"]       # screen text that confirms it

[launch]
command = ["example"]
resume = ["example", "--resume", "{session}"]   # leave out when the agent cannot resume
model_args = ["--model", "{value}"]
models = ["small", "large"]
default_permission = "default"

[[launch.permissions]]
name = "default"
args = []
weakens = false
```

An unknown key is an error that names the key and its line, so a misspelling never silently weakens a rule. A file that is not accepted is listed in `agent.manifest` under `problems`, and the rest still load. A file you write for a built-in agent replaces only the sections you name; the others keep their built-in values.

You can also send a profile to a running Seyal with `agent.manifest_load` (a path, or the file's text in the `json` field). A profile that changes what runs needs the approve scope. A profile loaded that way is kept across restarts in `agent-profiles.json` in the state folder; a file in your config folder wins over it. `agent.manifest_rollback` undoes the last load.

An agent is recognized by its program name, by the script an interpreter such as `node` runs, or by the package a launcher such as `npx` starts. If nothing matches, or two agents match, Seyal leaves it unidentified instead of guessing.

## Verify in the user interface

Run the agent in a pane, trigger a lifecycle transition, and run `seyal --ctl agent.list` from a separate shell. Confirm that the state and source apply to the intended agent. A reported state is a claim. The user can open the pane to inspect the actual prompt or result.

If you want Seyal to recognize the agent without a reporter, see [detection manifests](/agents/#detection-manifests-and-labels). For scoped tool access in the other direction, see [MCP](/reference/mcp/).

**Not in release 2026.12.16.** Append reports to the plain file in Seyal’s private report directory. If the path points to a link, a FIFO or a file owned by another user, Seyal closes the file channel for that agent. In-band reports and screen observation still apply. The `message` field holds status text. Seyal masks recognized secrets, strips control characters and limits it to 1000 bytes. Use `reply` on a stamped report for the turn’s answer.
