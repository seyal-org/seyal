# another product parity: agent, pane, tab, workspace, worktree

Source: another product's own `--help` output only (read-only). Seyal does this natively; it does not call or depend on another product.
Every Seyal verb is a registry action (CLI `seyalctl`, MCP tool, in-window palette, and from inside an agent pane via `SEYAL_PANE` + `SEYAL_PANE_TOKEN`).
Status: **yes** same workflow works, **new** closed by the fix-agents task, **no** deliberately not done (reason given).

## Agent

| another product | Seyal | Status |
|---|---|---|
| `agent list` / `get` | `agent.list` / `agent.get` (state + source, tab, pane, parent) | yes |
| `agent read` (`--source`, `--lines`, ansi) | `agent.read {lines, scope: visible/history, format}` | yes |
| `agent send-keys` | `agent.keys` | yes |
| `agent prompt --wait --until` | `agent.prompt {wait, timeout_ms}` + `agent.wait {until}`; refuses while blocked or a person types | yes |
| `agent rename` | `agent.rename` (names unique, `[a-z][a-z0-9_-]{0,31}`) | yes |
| `agent focus` | `agent.focus` (activates tab and pane, marks seen) | yes |
| `agent wait` | `agent.wait {agents, until, mode, timeout_ms}` | yes |
| `agent attach --takeover` | `agent.attach` / `agent.release` | yes |
| `agent explain` | `agent.explain` | yes |
| `agent start NAME --kind K --pane ID` | `agent.start {kind\|argv, name?, placement: tab\|split\|auto, anchor?, cwd?, worktree?, prompt?, parent?}` | **new** |
| start inside an *existing* pane at a shell prompt | not offered | no: Seyal starts the program as the pane's own process (no typing into a shell, no prompt detection race); `placement: split` + `anchor` gives the same result |
| default name | kind, made unique (`claude`, `claude-2`) | **new** |
| started from a running agent | default placement is a new tab named after the agent; `parent` is the calling agent; focus is not stolen | **new** |
| hand work to another agent | `agent.handover {from, to \| new, task, context}`; `agent.handovers`; `agent.result` (receiver reports) | **new** |
| close an agent | `agent.close {confirm, detach}`; `agent.close_impact` | **new** |
| `report-agent`, `report-agent-session`, `release-agent`, `report-metadata` | `pane.report`, `agent.report {provider_session}`, `agent.release`, `agent.meta` | yes |

## Pane

| another product | Seyal | Status |
|---|---|---|
| `pane list` / `get` / `layout` | `layout.get`, `layout.rects`, `tab.get` | yes |
| `pane current` | `$SEYAL_PANE` (and `$SEYAL_SESSION`) | yes |
| `pane neighbor` / `edges` / `focus` | `pane.neighbors`, `pane.focus_directional` | yes |
| `pane resize` / `zoom` | `pane.resize*`, `pane.zoom` (`mux.zoom_focus` policy) | yes |
| `pane read` | `session.read`, `session.screen`, `pane.capture` | yes |
| `pane rename` | `pane.title` | yes |
| `pane input` (routing) | `pane.multifocus`, `pane.broadcast_text` | yes |
| `pane split` | `pane.split {dir, cwd, env}`; `pane.split_auto` (grid; `scheme`, `cwd`) | yes |
| `pane swap` / `move` | `pane.swap`, `pane.move`, `pane.break_out`, `pane.reorder` | yes |
| `pane close` | `pane.close` (undo window) / `pane.terminate`; the agent record ends with the session | **new** (record cleanup) |
| `pane send-text` / `send-keys` | `session.send_text`, `session.send_key`, `session.type_text` | yes |
| `pane wait-output` | `session.wait` | yes |
| `pane run` | `session.run`, `pane.new {argv, text}` | yes |
| `pane process-info` | `agent.get.process` (exited); pids are not exposed | no: host-local detail with no workflow use |

## Tab, workspace, worktree

| another product | Seyal | Status |
|---|---|---|
| `tab list/get/create/focus/rename/close` | `tab.list/get/create/activate/rename/close` | yes |
| `workspace list/get/create/focus/rename/close` | `workspace.*` | yes |
| `workspace report-metadata` | `workspace.defaults`, `agent.meta` | yes |
| `worktree list/create/remove` | `worktree.list/create/remove` (never touches the branch; refuses unmerged work) | yes |
| `worktree open` (existing checkout) | `tab.create {cwd}` | yes |
| agent in a fresh worktree | `agent.start {worktree: name}` creates it and starts there | **new** |
| `--machine`, `--remote`, `session` | `host.*`, `remote.*`, the service | yes (own design) |

## Lifecycle semantics

- **Open.** `placement tab` = new tab named after the agent. `split` = split the anchor right/down. `auto` = split the biggest pane along its longer side (a grid), equal shares (`layout.autobalance`), until the tab holds `agents.auto_tab_cap` panes (default 4, 0 = no cap), then a new tab. Panes opened for an agent remember the pane they came from.
- **Close.** `agent.close` ends the record and the process; a working or blocked agent needs `confirm`. `detach` ends only the record (the process stays as a plain pane). `pane.close`, `pane.terminate`, `tab.close`, `workspace.close` end sessions and the agent records on them end with them. Always: children detached (not killed), open delegations reported as orphaned (`agent.closed` event and result). `agent.close_impact` tells a client what a close would end, for its confirmation.
- **Handover.** `context.pack` (scrubbed notes, explicit files, optional git state and recap; no credentials, no history) + a delegation. The prompt is written only when the target is idle and nobody is typing there; otherwise `queued`, ending `undelivered` after `delivery_timeout_secs`. The receiver answers with `agent.result`; the result mails back to the sender.
- **From inside an agent pane.** The pane token holds `read`, `input` and `spawn`. It can open panes, tabs, detached sessions and agents in its subtree, and access those descendants. The defaults are four descendants and two levels deep. Beyond either limit, `approval_required` names a human request, and the pane can retry the exact call once approved. See [pane-token spawning](design/pane-token-scope.md).
- **Naming/focus.** Names are unique. `agent.focus` switches tab and pane. Tabs and pane headers show the agent and its state dot.

## Use

```
$SEYAL_CLI agent start --kind codex --tab --prompt "review the diff"
$SEYAL_CLI agent handover --new claude --auto --task "write the tests" --notes "see src/x.rs" --git
$SEYAL_CLI agent wait codex --timeout 600000
$SEYAL_CLI agent result --task t3 "done, 12 tests added"      # the receiver
```
