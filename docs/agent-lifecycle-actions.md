# Agent, pane, tab, workspace and worktree actions

Seyal implements these natively through its own action registry.
Every Seyal verb is a registry action (CLI `seyalctl`, MCP tool, in-window palette, and from inside an agent pane via `SEYAL_PANE` + `SEYAL_PANE_TOKEN`).

## Agent

| Action | Notes |
|---|---|
| `agent.list` / `agent.get` (state + source, tab, pane, parent) |  |
| `agent.read {lines, scope: visible/history, format}` |  |
| `agent.keys` |  |
| `agent.prompt {wait, timeout_ms}` + `agent.wait {until}`; refuses while blocked or a person types |  |
| `agent.rename` (names unique, `[a-z][a-z0-9_-]{0,31}`) |  |
| `agent.focus` (activates tab and pane, marks seen) |  |
| `agent.wait {agents, until, mode, timeout_ms}` |  |
| `agent.attach` / `agent.release` |  |
| `agent.explain` |  |
| `agent.start {kind\|argv, name?, placement: tab\|split\|auto, anchor?, dir?, cwd?, worktree?, prompt?, parent?}` | `cwd` is the absolute directory the agent starts in, on every placement (including a headless start with no pane); `dir` is only the split direction (`right` or `down`) and a path there is refused; `worktree` creates one and starts there, its path overriding `cwd` (which then names the repo) |
| Start inside an *existing* pane at a shell prompt | Not offered: Seyal starts the program as the pane's own process (no typing into a shell, no prompt detection race); `placement: split` + `anchor` gives the same result |
| Default name | kind, made unique (`claude`, `claude-2`) |
| Started from a running agent | default placement is a new tab named after the agent; `parent` is the calling agent; focus is not stolen |
| Hand work to another agent | `agent.handover {from, to \| new, task, context}`; `agent.handovers`; `agent.result` (receiver reports) |
| Close an agent | `agent.close {confirm, detach}`; `agent.close_impact` |
| `pane.report`, `agent.report {provider_session}`, `agent.release`, `agent.meta` |  |

## Pane

| Action | Notes |
|---|---|
| `layout.get`, `layout.rects`, `tab.get` |  |
| `$SEYAL_PANE` (and `$SEYAL_SESSION`) |  |
| `pane.neighbors`, `pane.focus_directional` |  |
| `pane.resize*`, `pane.zoom` (`mux.zoom_focus` policy) |  |
| `session.read`, `session.screen`, `pane.capture` |  |
| `pane.title` |  |
| `pane.multifocus`, `pane.broadcast_text` |  |
| `pane.split {dir, cwd, env}`; `pane.split_auto` (grid; `scheme`, `cwd`) |  |
| `pane.swap`, `pane.move`, `pane.break_out`, `pane.reorder` |  |
| `pane.close` (undo window) / `pane.terminate`; the agent record ends with the session |  |
| `session.send_text`, `session.send_key`, `session.type_text` |  |
| `session.wait` |  |
| `session.run`, `pane.new {argv, text}` |  |
| Process info for a pane | Not offered: `agent.get.process` reports exit state; pids are not exposed (host-local detail with no workflow use) |

## Tab, workspace, worktree

| Action | Notes |
|---|---|
| `tab.list/get/create/activate/rename/close` |  |
| `workspace.*` |  |
| `workspace.defaults`, `agent.meta` |  |
| `worktree.list/create/remove` (never touches the branch; refuses unmerged work) |  |
| `tab.create {cwd}` |  |
| Agent in a fresh worktree | `agent.start {worktree: name}` creates it and starts there |
| `host.*`, `remote.*`, the service | Own design. |

## Lifecycle semantics

- **Open.** `placement tab` = new tab named after the agent. `split` = split the anchor right/down. `auto` = split the biggest pane along its longer side (a grid), equal shares (`layout.autobalance`), until the tab holds `agents.auto_tab_cap` panes (default 4, 0 = no cap), then a new tab. Panes opened for an agent remember the pane they came from.
- **Close.** `agent.close` ends the record and the process; a working or blocked agent needs `confirm`. `detach` ends only the record (the process stays as a plain pane). While an approval guard remains active, `agent.close` refuses both close and detach. Use an authorized pane or session termination to end it. `pane.close`, `pane.terminate`, `tab.close`, `workspace.close` end sessions and the agent records on them end with them. Always: children detached (not killed), open delegations reported as orphaned (`agent.closed` event and result). A detected agent ends the same way when its process has ended (a suspended one keeps its record) or an `agent.start` record replaces it: its mail and delegations do not pass to a later agent of that name. `agent.close_impact` tells a client what a close would end, for its confirmation.
- **Handover.** `context.pack` (scrubbed notes, explicit files, optional git state and recap; no credentials, no history) + a delegation. The prompt is written only when the target is idle and nobody is typing there; otherwise `queued`, ending `undelivered` after `delivery_timeout_secs`. The receiver answers with `agent.result`; the result mails back to the sender.
- **From inside an agent pane.** The pane token holds `read`, `input` and `spawn`. It can open panes, tabs, detached sessions and agents in its subtree, and access those descendants. The defaults are four descendants and two levels deep. Beyond either limit, `approval_required` names a human request, and the pane can retry the exact call once approved. See [pane-token spawning](design/pane-token-scope.md).
- **Naming/focus.** Names are unique. `agent.focus` switches tab and pane. Tabs and pane headers show the agent and its state dot.

## Use

The receiving agent runs the final command to record its result.

```
$SEYAL_CLI agent start --kind codex --tab --prompt "review the diff"
$SEYAL_CLI agent handover --new claude --auto --task "write the tests" --notes "see src/x.rs" --git
$SEYAL_CLI agent wait codex --timeout 600000
$SEYAL_CLI agent result --task t3 "done, 12 tests added"
```
