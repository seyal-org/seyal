---
title: "Troubleshooting"
description: "Diagnose first launch, missing panes, CLI connectivity, and configuration."
---

| Symptom | What to check |
| --- | --- |
| macOS blocks launch | The app is not notarized ([#26](https://github.com/seyal-org/seyal/issues/26)). See the signing limits in [Install Seyal](/start/install/) before deciding whether to run it. |
| `seyal: command not found` | Homebrew adds `seyal`; a manual install does not. Use `/Applications/Seyal.app/Contents/MacOS/seyal-term`, adjusting for its location. |
| A new window opened instead of an error | `seyal` has no `--version` or `--help`; an unknown option starts a window. Use `seyal --ctl help` for the CLI. Check the version with `defaults read /Applications/Seyal.app/Contents/Info CFBundleShortVersionString`. |
| CLI cannot connect | Open Seyal, check `seyal session list`, then use `--ctl --session NAME` for a named runtime. If you customized the socket, check that the client uses the same socket as the service. |
| Layout comes back but a command is gone | Check whether the service or computer restarted. The layout can return with fresh shells. |
| The window says "Can't open saved layout" | Seyal could not read its layout file, `terminal-runtime.json` in the state directory (for a named runtime, in `sessions/NAME` below it), and left it unchanged. Check that you own the state directory and can write to it, and that the layout file is a regular file you can read. If it is damaged or larger than 64 MiB, move it out of the directory. Then stop and start the service. Layout changes made before that are not saved. (**Not in release 2026.12.16**) |
| The window says "A damaged state file was set aside" | Seyal could not read one of its files and kept it as `NAME.corrupt-TIME-N` (a job log as `ID.corrupt`) in the state directory (for a named runtime, `sessions/NAME` below it) or its `ext`, `work`, `more` or `jobs` folder. `core.health` lists the names under `quarantined`. Back up any file you want to examine. Moving the listed files out of the state directory clears the message. (**Not in release 2026.12.16**) |
| A finished job has a log write failure | A `job_log` entry in `core.health` under `write_failures` means the saved log could not be written or confirmed durable. The live job status still shows the observed exit result. After a restart, the recovered log can end early or the job can appear interrupted if its exit record did not survive. (**Not in release 2026.12.16**) |
| Agent is missing or status looks wrong | Open its pane directly and read the current output. See [Run coding agents](/agents/) for detection and hooks. |
| MCP tools appear but calls fail | Check the selected runtime, token or shared grant, and allowed scope. With shared access off, open **Settings > Agents** from the notice and review **Integrate with installed agents**. If the pane credentials were rejected, reconnect the client from that pane. For a target outside the grant, ask the owner to review access. (**Not in release 2026.12.16**) See [Connect an agent with MCP](/reference/mcp/). |
| Config changes are ignored or a setting reverted to its default | Run `seyal --ctl config path` and `seyal --ctl config check`. Check effective values with `settings.list`. See [what reload applies](/configure/customize/#how-changes-apply). On the development branch, `config.issues` also lists changes held for approval. (**Not in release 2026.12.16**) |
| A new pane, tab or workspace is refused with `unavailable` | The service could not save the record that keeps its id from being reused, usually because the disk is full. Free disk space and try again; nothing was changed by the refused action. If the message says the record is corrupt or unreadable, it names the file in the state directory: back up the state directory, write into that file a number at least as high as any pane, tab or workspace id you have seen (for `p70`, at least `70`), and restart Seyal. Removing the file instead can let recently issued ids be reused. (**Not in release 2026.12.16**) |
| Sidebar or right panel is missing | Widen the window to see both panels. On the development branch, the sidebar can shrink to the rail. If both panels still cannot fit, the one you opened last takes precedence (**Not in release 2026.12.16**). |

If you suspect a state or storage problem, query `seyal --ctl core.health` while the service is available. The default state directory is `~/.local/state/seyal-next`. Service logs are named `service.log` or `service-NAME.log`. Preserve the state and logs while diagnosing the problem. See the [recovery reference](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/recovery.md) for frozen stores and quarantined files.

[Get support](/help/support/)
