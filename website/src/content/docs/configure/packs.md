---
title: Packs
description: Switch groups of Seyal features on or off, and what happens to your data and to agents when one is off.
---

**Not in release 2026.12.16.** Packs exist on the development branch only.

Seyal runs as one service in one program. Inside it, six **packs** group related actions. Everything else (terminals, layout, saving and restoring, settings, permissions, events, and starting and watching a single agent) is always on and is not a pack.

All six packs are **on by default**. Nothing changes for you unless you turn one off.

## The six packs

| Pack | Setting | What it contains |
| --- | --- | --- |
| Review | `packs.review` | Work items, receipts, artifacts, verification, review comments, shipping, worktrees, checkpoints and git helpers (**Not in release 2026.12.16**) |
| Remote | `packs.remote` | Saved hosts, remote execution and files, port forwards, compose and services (**Not in release 2026.12.16**) |
| Plugins | `packs.plugins` | Plugins, the marketplace, skills, bridges, compatibility verbs, blocks and views, and every action a plugin registers (**Not in release 2026.12.16**) |
| Teamwork | `packs.teamwork` | Agent-to-agent work: delegation, handover, results, mail, fan-out, dispatch, tasks, threads and context (**Not in release 2026.12.16**) |
| Automation | `packs.automation` | Jobs, schedules, scripts, tapes, captures, background work, flows, isolation, tools and job secrets (**Not in release 2026.12.16**) |
| Browser | `packs.browser` | The agent browser (**Not in release 2026.12.16**) |

## Turn a pack on or off

Open Settings and find **Packs** on the **General** page, then choose **On** or **Off** for the pack. (**Not in release 2026.12.16**) The same choice is the setting `packs.<id>`, with the values `"on"` and `"off"`. In the configuration file:

```toml
[packs]
browser = "off"
```

Only a person can change a pack. A pack setting is a consent setting: a program or agent without the `approve` scope is refused with `denied`, and a change made by editing the configuration file is held until you approve one request. (**Not in release 2026.12.16**) See [security](/configure/security/).

Two rules protect you from a half-switched state. A pack cannot be turned off while another pack that is on needs it, and the reply names that pack. If a pack has live work (a running browser, for example), turning it off asks you to confirm and then stops that work. No pack currently needs another, so the first rule is not triggered today.

## When a pack is off

- Every action of the pack is refused with the error code `disabled`, before its parameters are read. The reply names the pack and says a person can turn it on.
- The refusal is the same for the window, `seyal --ctl`, the socket protocol, MCP tools and agents. An MCP client does not see an off pack's tools, and a direct call to one is refused.
- A command or approval created while the pack was on, and run after you turned it off, is refused too.
- Your data stays where it is. Switching a pack does not delete or migrate anything. Privacy deletion still reaches the stored data of an off pack.
- An off pack starts no timers or hooks. This is in place for Remote, Plugins, Automation and Browser. Review and Teamwork are not yet moved onto that mechanism, so turning them off refuses their actions but does not yet reduce what the service starts.
- The action palette marks the actions of an off pack as unavailable and names the pack.

Hiding a command from the window never switches it off. Every command still works from the CLI, MCP and agents while its pack is on.

## See the state of every pack

```sh
seyal --ctl packs.list
```

Each row has the pack's `id`, `title`, `description`, `setting`, `state`, `default_state`, `requires`, `live_objects` and `store_health`. `state` is `off`, `idle` (on, with nothing running) or `running`. This command is **Not in release 2026.12.16**.

## Limits

- "Only a person" is as strong as Seyal's consent mechanism, and no stronger. A program running as your own user outside a pane or job, a plugin's own hook processes, and direct edits of the settings store are not contained. See [security](/configure/security/).
- Packs are an on and off switch, not a sandbox. A pack that is on has the permissions it always had.
- No measurement yet shows that turning a pack off saves memory or wake-ups; do not turn one off for speed on that basis.
- Tests run the pack rules against a private runtime (refusal, MCP listing, held configuration edits, approvals redeemed after switching). The Settings page and the refusal in a running window have not been checked by a person on a real build.
