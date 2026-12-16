# Why an agent is waiting

`State` (`idle`, `working`, `blocked`, `done`, `unknown`) says whether an agent needs you. A
`wait` object says why, and how much to trust it. It is on `agent.get`, `agent.list`, the
`agent` of each `panel.state` row, and in the data of `agent.state` events.

```json
{"kind": "approval|input|background", "source": "reported|observed",
 "confidence": "high|medium|low", "detail": "Bash", "background": {"count": 2, "types": ["bash"]},
 "since_ms": 4200}
```

| kind | goes with | meaning |
| --- | --- | --- |
| `approval` | `blocked` | a permission prompt for a tool; `detail` is the tool name |
| `input` | `blocked` | a question or dialog for you; or a screen-text guess (below) |
| `background` | `idle` | the turn is over, tasks it started were running; `background` has the count and types, `detail` a short task summary |

- `source: reported` is a claim from the agent or its hooks; `source: observed` is a guess from
  the terminal text. A screen-text guess is only ever `input`, `observed`, `low`, with no
  background and no detail.
- `detail` is masked like other output and cut to 120 bytes; background has at most 8 types of
  32 bytes and a count up to 10000.
- `agent.state` is emitted when the pair (state, wait kind) changes, so approval turning into a
  question is announced. `state` stays as it was for clients that ignore `wait`.
- `agent.wait` is unchanged: `idle` with background work still counts as settled.
- Any report expires after the report TTL (120 s by default), so a crashed agent does not show
  "working" for ever. A pending approval or question lasts longer, up to the ceiling
  `agent.wait_max_secs` (default 900, range 60 to 86400), because a person may take minutes to
  answer. It is not forever: nothing reports an answered dialog unless a hook does. It ends
  sooner when the agent reports anything else (see the hook table), when the pane's shell is
  seen back at its prompt (only where the shell sends prompt marks; otherwise unknown and not
  used), or when the agent exits. `agent.wait` uses the same rule, so it returns at once for a
  pending approval (blocked is a settled target) and stops doing so when the claim lapses.
- Alerts and outbound notices for a hook-reported approval wait about 6 s and are dropped if the
  agent has moved on (a quick answer, an auto-allow). The state and `agent.state` are immediate.

## Reporting a wait

`agent.report` and `pane.report` take an optional `wait: {kind, confidence?, detail?, background?}`.
It is validated: background only with `idle`, approval or input only with `blocked`, unknown
fields refused. `confidence` defaults to `medium`.

## Hooks

`hooks.install claude|codex` (see [config](config.md)) installs hooks that run
`$SEYAL_CLI agent hook <kind> <event>`. The hook's JSON arrives on stdin (at most 64 KiB) and a
table in `crates/seyal-core/src/hooks.rs` maps it. An event with no row changes nothing.

| agent | event | result |
| --- | --- | --- |
| claude | `Notification` `permission_prompt` | blocked, approval |
| claude | `Notification` `elicitation_dialog`, `elicitation_url_dialog` | blocked, input |
| claude | `Notification` `idle_prompt` | idle |
| claude | `Notification` `elicitation_response`, `elicitation_complete` | working |
| claude | `Notification`, any other type (for example `auth_success`) | no change |
| claude, codex | `PermissionRequest` | blocked, approval (`detail` = `tool_name`) |
| claude | `Stop` with unfinished `background_tasks` | idle, background (count, types) |
| claude, codex | `Stop` otherwise | idle |
| claude, codex | `Interrupt` (the user ends a turn; no `Stop` follows) | idle |
| claude, codex | `SessionEnd` (the agent quits to the shell) | idle |

Installing again upgrades an older install in place; uninstall removes only our entries.
`integration.hook_install` (report-file hooks) uses `PermissionRequest` for blocked and removes the
old `Notification` entry.

After an upgrade, hooks installed by an older Seyal keep working as they did, but an older
`$SEYAL_CLI` does not know `agent hook` and fails silently (the hook ends in `|| true`): update
the CLI and reinstall the hooks. Codex marks changed hooks for review and skips them until you
trust them again with `/hooks`.

## What cannot be detected

- When background work finishes. A `background` claim is not refreshed by anything, so it ends
  when the report expires (the TTL), the next report arrives, or the agent exits. The `idle_prompt`
  notification (sent some time after a turn ends) reports plain `idle` and so also
  ends a background claim.
- Codex has no question or background event: Seyal never claims `input` or `background` for it.
  Its approvals come from its `PermissionRequest` hook only.
- Text on the screen cannot tell a question from an approval, or show background work, so it is
  never more than a low-confidence `input`.
- Hook event names and payloads are the agents' own and can change; unknown types and events are
  ignored, not guessed.
- When an approval is answered and the agent keeps working. `PermissionRequest` fires before the
  dialog and nothing reports the answer (a `PostToolUse` hook would, at the cost of a process per
  tool call; it is not installed). The wait ends at the agent's next report, `Stop`, `Interrupt`
  or `SessionEnd`, or at the ceiling, so it can show for a while after it was answered.
- A `PermissionRequest` also fires when a user hook auto-allows or auto-denies; the wait then
  lasts until one of the above.
- An agent that was killed or crashed back to the shell in a pane whose shell sends no prompt
  marks: only the ceiling ends the wait.
- The `background_tasks` field of Claude's `Stop` payload and the exact `Interrupt` and
  `SessionEnd` payloads follow the agents' published hook documentation and were not checked
  against a live agent.
