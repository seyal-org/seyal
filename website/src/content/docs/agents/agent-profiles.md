---
title: Agent profiles
description: Add a coding agent to Seyal with a TOML profile file, and see which agents are fully supported and which only launch.
---

**Not in release 2026.12.16.** Profiles exist on the development branch only. In the release, agent kinds come from the JSON manifest described in [agents](/agents/).

An agent profile is a small TOML file that tells Seyal how to recognise an agent, launch it, resume it, register Seyal's MCP server with it, and read its hook reports. Supporting a new agent is a data file; Seyal's Rust code names no agent kind. The nine built-in kinds (`generic` plus eight agents) are bundled profiles of the same format.

## Add an agent

1. Save a file named after the agent's id, for example `~/.config/seyal/agents/zeta.toml` (the `agents` folder beside your configuration file). The file name must match the `id`.
2. Restart the service. Files in that folder are read at startup, after the bundled profiles and any profiles you loaded with `agent.manifest_load`. A file that is invalid is skipped; startup never fails.
3. Or load one now: `seyal --ctl agent.manifest_load '{"path":"/path/to/zeta.toml"}'`. The text can also be sent inline in the `json` field. Loading a profile that changes what a kind runs needs the `approve` scope, which agents and tokens never hold.

Check the result with `seyal --ctl agent.manifest`. A profile for an existing kind replaces the sections it names and keeps the capability sections it leaves out.

## Example

This is the made-up kind `zeta` used in Seyal's tests, with the stand-in program path replaced by `zeta`. The test runs it end to end: it is listed with its presets, launched with a model and permission, launched with a resume form, recognised by process name, reports state through the report channel, and gets a hook install plan.

```toml
id = "zeta"
version = "2026.12.23.1"
engine = 1
display = "Made-up zeta"

[detect]
process_names = ["zeta-agent"]
identify = ["zeta agent"]

[launch]
command = ["zeta"]
resume = ["zeta", "--resume", "{session}"]
model_args = ["--model", "{value}"]
models = ["m1"]
default_permission = "careful"

[[launch.permissions]]
name = "careful"
args = ["--careful"]
weakens = false

[[launch.permissions]]
name = "open"
args = ["--open"]
weakens = true

[capabilities]
queue = false

[integration]
mechanism = "json-hooks"

[integration.hooks]
settings = [".zeta", "hooks.json"]

[[integration.hooks.events]]
event = "Begin"
report = "working"

[[integration.hooks.events]]
event = "Done"
report = "hook"

[[integration.hooks.rules]]
event = "Done"
out = { state = "idle" }
```

Rules to know:

- `id` matches `[a-z][a-z0-9-]{0,31}`. `engine = 1` is the only engine this build implements.
- An unknown key is an error that names the key and line. A key Seyal cannot honour is never ignored silently.
- A profile file is at most 16 KiB. Placeholders such as `{session}` and `{value}` are whole command arguments; nothing is passed through a shell.
- `resume` must end with `{session}`. Without `resume`, the agent is not resumable; Seyal does not guess.
- `weakens = true` marks a permission that loosens the agent's own safeguards; starting with it needs `confirm_weaken`.
- Parsed and stored but **not acted on yet**: `aliases`, `[drivers.acp]`, `[instructions]`, most `[capabilities]` keys other than `queue`, and the `[integration]` keys `config`, `shape`, `authority`, `min_version`, `[[integration.events]]` and `[integration.fields]`. Detection rules accept `contains`, `last_line`, `tail`, `confidence`, `approve_keys` and `deny_keys` only.

## How an agent is recognised

Today, in this order of trust:

1. **The program.** The executable name, or for an interpreter or package launcher (such as `node` or `npx`) the script or package it runs, is matched against the profiles' `process_names`. A name that fits two kinds, or none, gives no answer: unknown is preferred to a guess.
2. **The screen.** `agent.discover` calls a process-name match `confirmed` only when the screen also shows the profile's `identify` text. A name match alone is reported as `process_name_only` and is not trusted. Screen rules then classify idle, working and blocked.
3. **A report.** Hooks and `agent.report` supply state labelled as reported by the agent. Hooks cover only the events a profile maps, so state stays screen-detected where they do not.

An agent hidden behind a wrapper (a container or remote shell) is shown as unknown unless the screen identifies it.

Planned, **not built**: a stated evidence order of process facts, then a structured protocol, then the agent's own report, with screen text last and labelled as inferred.

## Supported agents

"Full support" below means Seyal has detection rules plus hooks, resume and MCP registration for the kind. It is not a claim of live testing: Seyal's tests use stand-in agents, and live sessions with real agents have not been run. See [release status](/help/release-status/).

| Agent | Kind | Level today | What exists |
| --- | --- | --- | --- |
| Claude Code | `claude` | Full | Screen rules, hooks, resume, MCP registration, transcript reading |
| Codex | `codex` | Full | Screen rules, hooks, resume, MCP registration, transcript reading |
| Gemini CLI | `gemini` | Launch only | A launch command |
| OpenCode | `opencode` | Launch only | A launch command |
| Amp | `amp` | Launch only | A launch command |
| Pi | `pi` | Launch only | A launch command |
| Droid | `droid` | Launch only | A launch command |
| GitHub Copilot CLI | `copilot` | Launch only | A launch command |

A launch-only kind has no detection rules of its own, is not recognised by process name, and has no resume form and no hooks. Any other agent runs as an ordinary terminal program until you add a profile; a profile with only `[detect]` and `[launch]` gives it the same launch-only level.

New agents are added only with fixtures recorded from the real tool. Nothing is guessed.
