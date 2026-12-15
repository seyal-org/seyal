---
title: "Troubleshooting"
description: "Diagnose first launch, missing panes, CLI connectivity, and configuration."
---

| Symptom | What to check |
| --- | --- |
| macOS blocks launch | Verify the archive source and checksum, then follow the first-launch steps in [Get started](/start/install/). |
| `seyal: command not found` | Use the app's executable at `/Applications/Seyal.app/Contents/MacOS/seyal-term`, adjusting for its location. |
| CLI cannot connect | Open Seyal, check `seyal session list`, then use `--ctl --session NAME` for a named runtime. If you customized the socket, check that the client uses the same socket as the service. |
| Layout comes back but a command is gone | Check whether the service or computer restarted. The layout can return with fresh shells. |
| Agent is missing or status looks wrong | Open its pane directly and read the current output. See [Run coding agents](/agents/) for detection and hooks. |
| MCP tools appear but calls fail | Check the selected runtime, token or shared grant, and allowed scope. See [Connect an agent with MCP](/reference/mcp/). |
| Config changes are ignored | Run `seyal --ctl config path` and `seyal --ctl config check`. Check for runtime overrides with `settings.list`. |
| Sidebar or right panel is missing | Widen the window and toggle the panel again. The sidebar needs at least 700 px and the right panel at least 980 px. |

If you suspect a state or storage problem, query `seyal --ctl core.health` while the service is available. The default state directory is `~/.local/state/seyal-next`. Service logs are named `service.log` or `service-NAME.log`. Preserve the state and logs while diagnosing the problem. See the [recovery reference](https://github.com/seyal-org/seyal/blob/main/docs/recovery.md) for frozen stores and quarantined files.

[Get support](/help/support/)
