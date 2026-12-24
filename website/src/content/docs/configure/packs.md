---
title: Feature packs
description: Six groups of features you can switch off, what each covers, and what a refused call looks like.
---

A pack is a named group of Seyal's actions with its own stored data. Seyal has six, and all are on by default. Terminals, tabs, panes, layout, save and restore, settings, permissions, events, alerts and basic agent control are core, not part of any pack, and always work. (**Not in release 2026.12.16**)

## The six packs

| Pack | Setting | Covers |
|---|---|---|
| Review | `packs.review` | Work items, receipts, artifacts, verification, review comments, shipping, worktrees, checkpoints and git helpers (`work.*`, `receipt.*`, `artifact.*`, `verify.*`, `review.*`, `ship.*`, `worktree.*`, `checkpoint.*`, `git.*`, `diff.*` and others) |
| Remote | `packs.remote` | Saved hosts, remote execution and files, port forwards, compose and services (`host.*`, `remote.*`, `forward.*`, `compose.*`, `service.*`, `kube.*`, `sshkey.*`) |
| Plugins | `packs.plugins` | Plugins, the marketplace, skills, bridges, compatibility verbs, blocks and views, and every action a plugin registers (`plugin.*`, `market.*`, `skill.*`, `bridge.*`, `compat.*`, `block.*`, `view.*`) |
| Teamwork | `packs.teamwork` | Agent-to-agent work: delegation, handover, results, mail, fan-out, dispatch, tasks, threads and context (`agent.delegate`, `agent.handover`, `agent.mail_*`, `fan.*`, `dispatch.*`, `task.*`, `thread.*`, `context.*`) |
| Automation | `packs.automation` | Jobs, schedules, scripts, tapes, captures, background work, flows, isolation, tools and job secrets (`job.*`, `schedule.*`, `script.*`, `tape.*`, `capture.*`, `flow.*`, `isolation.*`, `tool.*`, `secret.job`) |
| Browser | `packs.browser` | The agent browser (`browser.*`) |

Run `seyal --ctl packs.list` to see each pack's state and whether it is running work now.

## Turn a pack off or on

Open **Settings > General > Packs** and choose **On** or **Off** for the pack. Each pack is one switch. Only you can change it: a caller without the `approve` scope, such as an agent or an MCP client, is refused. A change made in the configuration file is held until you approve it. See [what Seyal protects](/configure/security/).

You can also set it from a terminal outside Seyal:

```sh
seyal --ctl settings.set '{"key":"packs.remote","value":"off"}'
```

In the configuration file the keys sit in `[packs]` (`remote = "off"`). See the [configuration reference](/configure/config-reference/#packs).

- Turning a pack off keeps its stored data. Nothing is deleted. Turning it on again restores it.
- If the pack is running work (jobs, forwards, browser instances), Seyal lists it and asks you to confirm, then stops that work.
- A pack cannot be turned off while another pack that is on needs it.
- An administrator can lock a pack off with a device policy file; the switch then cannot be changed in the window.

## What a caller sees when a pack is off

Every action of an off pack is refused with the error code `disabled`. The message names the pack and the setting, and ends with a JSON object:

```json
{"pack": "remote", "reason": "pack_off", "can_enable_by": "person"}
```

For example: `the Remote pack is off; a person can turn it on (setting packs.remote)`. An agent should report this to you and not try to turn the pack on; it cannot. The MCP tool list leaves out the tools of an off pack. The window shows the same actions as unavailable and says why. A request approved or a schedule that fires after the pack was turned off is refused the same way.

## What is not affected

- Core terminal work, and every other pack that is on.
- Commands removed from the window still work from the CLI, by MCP grant and for agents, as long as their pack is on.
- Your stored data, which `privacy.delete` still reaches while a pack is off.
