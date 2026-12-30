---
title: "Troubleshooting"
description: "Diagnose first launch, missing panes, CLI connectivity, and configuration."
---

| Symptom | What to check |
| --- | --- |
| macOS blocks launch | Releases are signed and notarized, so macOS should open them. Delete the app, download it again from the official [releases page](https://github.com/seyal-org/seyal/releases), and check it as described in [Install Seyal](/start/install/#install-from-a-zip). If macOS still refuses, [report it](/help/support/). A build you made from source is not notarized. |
| `seyal: command not found` | Homebrew adds `seyal` (stable) or `seyal-beta` (beta); a manual install does not. Use `/Applications/Seyal.app/Contents/MacOS/seyal-term`, adjusting for its location. |
| `seyal` exits with status 2 after an unrecognized flag | Run `seyal --help` for launch options and `seyal --version` for the installed release. These commands exit before the window or background service starts. |
| CLI cannot connect | Open Seyal, check `seyal session list`, then use `--ctl --session NAME` for a named runtime. If you customized the socket, check that the client uses the same socket as the service. |
| Layout comes back but a command is gone | Check whether the service or computer restarted. The layout can return with fresh shells. |
| The window says "Can't open saved layout" | Seyal could not read its layout file, `terminal-runtime.json` in the state directory (for a named runtime, in `sessions/NAME` below it), and left it unchanged. Check that you own the state directory and can write to it, and that the layout file is a regular file you can read. If it is damaged or larger than 64 MiB, move it out of the directory. Then stop and start the service. Layout changes made before that are not saved. |
| The window says "A damaged state file was set aside" | Seyal could not read one of its files and kept it as `NAME.corrupt-TIME-N` (a job log as `ID.corrupt`) in the state directory (for a named runtime, `sessions/NAME` below it) or its `ext`, `work`, `more` or `jobs` folder. `core.health` lists the names under `quarantined`. Back up any file you want to examine. Moving the listed files out of the state directory clears the message. |
| A finished job has a log write failure | A `job_log` entry in `core.health` under `write_failures` means the saved log could not be written or confirmed durable. The live job status still shows the observed exit result. After a restart, the recovered log can end early or the job can appear interrupted if its exit record did not survive. |
| Agent is missing or status looks wrong | Open its pane directly and read the current output. See [Run coding agents](/agents/) for detection and hooks. |
| MCP tools appear but calls fail | Check the selected runtime, token or shared grant, and allowed scope. With shared access off, open **Settings > Agents** from the notice and review **Integrate with installed agents**. If the pane credentials were rejected, reconnect the client from that pane. For a target outside the grant, ask the owner to review access. See [Connect an agent with MCP](/reference/mcp/). |
| Config changes are ignored or a setting reverted to its default | Run `seyal --ctl config path` and `seyal --ctl config check`. Check effective values with `settings.list`. See [what reload applies](/configure/customize/#how-changes-apply). `config.issues` also lists changes held for approval. |
| A new pane, tab or workspace is refused with `unavailable` | The service could not save the record that keeps its id from being reused, usually because the disk is full. Free disk space and try again; nothing was changed by the refused action. If the message says the record is corrupt or unreadable, it names the file in the state directory: back up the state directory, write into that file a number at least as high as any pane, tab or workspace id you have seen (for `p70`, at least `70`), and restart Seyal. Removing the file instead can let recently issued ids be reused. |
| A pane turned black, or its colors differ from a new pane | A program can set its pane's colors. At the shell prompt, run `printf '\033]110\007\033]111\007'` to return that pane to your theme without ending its shell. If that does not help, [report the pane's colors](/help/support/#report-wrong-terminal-colors) while it still looks wrong. |
| Homebrew installs an older version | Homebrew keeps a copy of the release list and refreshes it about once a day. Run `brew update`, then upgrade again. |
| Sidebar or right panel is missing | Widen the window to see both panels. The sidebar can shrink to the rail. If both panels still cannot fit, the one you opened last takes precedence. |

If you suspect a state or storage problem, query `seyal --ctl core.health` while the service is available. The default state directory is `~/.local/state/seyal-next`. Service logs are named `service.log` or `service-NAME.log`. Preserve the state and logs while diagnosing the problem. See the [recovery reference](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/recovery.md) for frozen stores and quarantined files.

[Get support](/help/support/)
