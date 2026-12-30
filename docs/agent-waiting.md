# Why an agent is waiting

**Not in release 2026.12.16.** This page describes the development wait-reason fields, including `agent.wait_max_secs` and `agent.hook_post_tool`.

`State` (`idle`, `working`, `blocked`, `done`, `failed`, `unknown`) says whether an agent needs you. A
`wait` object says why, and how much to trust it. It is on `agent.get`, `agent.list`, the
`agent` of each `panel.state` row, and in the data of `agent.state` events.

```json
{"kind": "approval|input|background|error", "source": "reported|observed",
 "confidence": "high|medium|low", "detail": "Bash", "background": {"count": 2, "types": ["bash"]},
 "since_ms": 4200}
```

| kind | goes with | meaning |
| --- | --- | --- |
| `approval` | `blocked` | a permission prompt for a tool; `detail` is the tool name |
| `input` | `blocked` | a question or dialog for you; or a screen-text guess (below) |
| `background` | `idle` | the turn is over, tasks it started were running; `background` has the count and types, `detail` a short task summary |
| `error` | `failed` | the agent's turn ended in an error, or its process exited non-zero; `detail` is the error text or `exit <code>` |

- `source: reported` is a claim from the agent or its hooks; `source: observed` is a guess from
  the terminal text. A screen-text guess is only ever `input`, `observed`, `low`, with no
  background and no detail.
- `detail` is masked like other output and cut to 120 bytes; background has at most 8 types of
  32 bytes and a count up to 10000.
- `agent.state` is emitted when the pair (state, wait kind) changes, so approval turning into a
  question is announced. `state` stays as it was for clients that ignore `wait`.
- **Not in release 2026.12.16.** Each entry of `agent.wait`'s `agents` says where its state came from: `{agent, state, source}` with `source` `reported` (the agent or its hooks said so) or `observed` (read from the terminal, or the process exit). No reply text is in a wait entry; to read what an agent said, use `thread.get {role:"reply"}` (reply text Seyal accepted) or `thread.transcript` (a bounded read of the provider's own transcript file; [design](design/agent-transcript-read.md)).
- **Not in release 2026.12.16.** Unrecognised output stays `unknown` even after the screen stops changing. Readiness requires a recognised idle prompt held for `agent.settle_ms` (default 1500, range 200 to 30000) or a correlated `idle` report. Launch readiness, automated prompt delivery and `agent.wait` use that lifecycle state. An agent without stamped reports that shows its idle prompt, with no busy marker, and stays still for the whole window in the middle of a turn reads as idle: its screen is that of a finished turn ([measurements](performance.md#linux-results-2026-12-30)).
- **Not in release 2026.12.16.** `agent.prompt` stamps each submission with a session and increasing generation. A reporting integration captures the `submission` object from the send response or `agent.get` when it receives the prompt and echoes the same object with its reports. An earlier or unstamped report cannot settle the prompt or publish a reply. Observed work followed by a settled prompt can also finish a prompt wait.
- Any report expires after the report TTL (120 s by default), so a crashed agent does not show
  "working" for ever. A pending approval or question lasts longer, up to the ceiling
  `agent.wait_max_secs` (default 900, range 60 to 86400), because a person may take minutes to
  answer. Nothing reports an answer by itself, so what ends a pending approval or question is:
  - **the screen** (approvals only): after 6 s, a screen newer than the report that `observe`
    reads as working (work marks, no prompt text) ends it. The report is then set aside for good:
    it counts as stale, the state is the observed one and the wait is gone, and it does not come
    back when the screen later reads idle. A report that arrives afterwards is a new one. The screen is read by the tracker about every 500 ms, so a working stretch shorter than one tick after the grace can be missed (the approval then holds until a hook or the ceiling). A screen
    that still shows the prompt, or nothing, does not end it. A question is not ended by the
    screen (a spinner can sit beside its dialog); its own hook ends it;
  - **the next hook**: any other report (working, idle) replaces it, including `PostToolUse`
    when `agent.hook_post_tool` is on, `Stop`, `Interrupt`, `SessionEnd` and elicitation answers;
  - **the shell**: the pane's login shell (zsh, bash or fish with shell integration) seen back
    at its prompt with no foreground job, from its own prompt marks. The report is set aside for
    good, so a program started in the shell later does not bring the dead agent's claim back. Not
    used when the pane's program is not a login shell, or the shell sends no marks;
  - **exit** of the agent's session, or **the ceiling**.
  `agent.wait` uses the same rule, so it returns at once for a pending approval (blocked is a
  settled target) and stops doing so when the claim lapses. The pane row's `process_status`
  follows the same rule as `agent.state`.
- Alerts and outbound notices for a hook-reported approval wait about 6 s, look at the agent
  again, and are dropped if it has moved on (a quick answer that shows as work on the screen).
  The state and `agent.state` are immediate.

**Not in release 2026.12.16.** An unstamped working report received after a correlated terminal report starts a new generation and revokes readiness until an idle report carries the new stamp. A done or failed report with the new stamp settles the worker for its parent and fan slot, also after that report expires, while new input still waits for the stamped idle report.

**Not in release 2026.12.16.** A stamped `agent.report` with `idle`, `done`, or `failed` needs a positive `seq` greater than every sequence accepted through that action for the current submission. A foreign stamp is rejected as `stale submission` before updating state or metadata.

**Not in release 2026.12.16.** Completion emits one `agent.state` event per submission with `turn_finished: true` and the `submission` stamp. A correlated terminal report can trigger it as soon as Seyal accepts the report, even when nobody reads the agent state or waits for the turn.

**Not in release 2026.12.16.** Live fan workers hold their slots, and live children keep the group unsettled, until Seyal accepts a terminal report stamped for the current submission and a look at the live screen shows no work or question. That result still counts after the report TTL, until a new submission or reported work starts. Work or a question recognised after it counted withdraws it for the rest of the submission, even if the screen goes quiet again: a question at any time, and work once the report TTL has passed. Only a newer terminal report stamped for the same submission restores it. A working state that only holds input back while Seyal waits for a report or for new output does not withdraw it. A worker whose pane shows scrollback stays unsettled until the live screen returns. Process exit also settles a worker or child.

**Not in release 2026.12.16.** Reinstall legacy hooks to order work and approval reports by their append positions in the report file. Both reports can be applied in order when the hooks run in the same second.

## Failed

`failed` is a terminal state like `done`: something went wrong and the agent is not working on it.
It is additive. A client that does not know `failed` should treat it as `unknown` (the Term
does; its `process_status` for the pane row is `failed`, which older Terms already show), and an
older Core refuses `failed` as a reported state. Three sources:

- **a hook**: Claude's `StopFailure` (a turn ends on an API error) is `failed`; `detail` is the
  payload's `error_details`, else `error`, cleaned and cut like other details. Codex has no such
  event, so no row. The table in `crates/seyal-core/src/hooks.rs` is data: add a row with
  `Out::Failed` for another event.
- **a report**: `agent.report` / `pane.report` with `state: "failed"`, optionally with
  `wait: {kind: "error", detail}`. `error` is refused with any other state.
- **the process**: an agent whose session exits abnormally, while the last state seen was
  `working`, `blocked` or `failed`, is `failed` (observed, high confidence). The last state is the
  one recorded when the last report arrived, so a crash right after `working` counts. `detail` is
  `exit <code>`, or `signal <n>` when a signal ended the process. Not a failure, and still `done`:
  exit 0, an unknown code, an exit from `idle` or `done`, and an **interrupt**: SIGINT, SIGTERM or
  SIGHUP, or a wrapper exiting 129, 130 or 143 (128 plus that signal). Any other code or signal,
  including SIGKILL, is `failed`. The PTY library reports a signalled child as exit code 1 plus
  the C library's text for the signal, so Core compares that text exactly with this system's own
  text for SIGHUP, SIGINT and SIGTERM (`strsignal`); any other text is a failure, labelled
  `signal <n>` only when the text states the number (`Bus error: 10`, `Signal 10`), otherwise with
  the text itself. The signal mapping was verified on macOS only; the glibc and musl wordings are
  covered by unit tests of the text, not by a run on Linux. This is the agent's own session: an
  agent that quits to its shell in a pane leaves the shell running and reports through
  `SessionEnd`.

It is cleared by a new prompt (`agent.prompt`, which sets the failed report aside for good, so a
later idle screen does not bring it back), by any later report (working or a hook), or by starting
a new agent. A failed report lasts past the report TTL, up to the same ceiling as a pending
approval (`agent.wait_max_secs`, default 900), then the screen decides again; a failure from a
process exit lasts as long as the session. It does not turn into `working` by itself.

**Not in release 2026.12.16.** A failed agent can receive automated work once it shows a recognised settled idle prompt or reports correlated idle. A failure report on its own provides status evidence.
An agent whose process has exited is ended: a
queued reply to it is refused with "agent has exited" and queued ones are dropped, a delegated
task to it shows `child_finished_without_result`, and screen detection no longer turns its last
screen into `blocked`.

`agent.state` is emitted once when the state changes to `failed`. `agent.wait` treats `failed` as
settled, in its default `until` (idle, blocked, done, failed). **Compatibility:** a caller that
passes its own `until` without `failed` (for example `["blocked","done","idle"]`) does not return
for a failed agent and times out; add `failed`. `agent.prompt` with `wait` ends when a started turn
reaches `failed`. A failure raises a non-blocking alert (kind `failed`, "X failed", no approval
grace, the finish sound `notify.sound_done`) like `done` does, and an outbound `agent_failed`
notice when that type is enabled. It is not "needs you": it does not count as blocked in the
activity counts. The indicator is `cross` / `failed`.

**Notices.** Before `failed` existed, a failed turn read as `idle` and a crashed agent as `done`,
so a crash raised `agent_done`. Now it raises `agent_failed`; a user who enabled only `agent_done`
no longer hears of failures and should add `agent_failed` to the notice types (`notify.config`).

## Reporting a wait

`agent.report` and `pane.report` take an optional `wait: {kind, confidence?, detail?, background?}`.
It is validated: background only with `idle`, approval or input only with `blocked`, unknown
fields refused. `confidence` defaults to `medium`.

## Hooks

`hooks.install claude|codex` (see [config](config.md)) installs hooks that run
`$SEYAL_CLI agent hook <kind> <event>`. The hook's JSON arrives on stdin (at most 1 MiB) and a
table in `crates/seyal-core/src/hooks.rs` maps it. An event with no row changes nothing.

| agent | event | result |
| --- | --- | --- |
| claude | `Notification` `permission_prompt` | blocked, approval |
| claude | `Notification` `elicitation_dialog`, `elicitation_url_dialog` | blocked, input |
| claude | `Notification` `idle_prompt` | idle |
| claude | `StopFailure` (a turn ends on an API error) | failed (`detail` from `error_details` or `error`) |
| claude | `PermissionDenied` (auto mode refused a tool call; no dialog follows) | working |
| claude | `Notification` `elicitation_response`, `elicitation_complete` | working |
| claude | `Notification`, any other type (for example `auth_success`) | no change |
| claude, codex | `PermissionRequest` | blocked, approval (`detail` = `tool_name`) |
| claude | `Stop` with unfinished `background_tasks` | idle, background (count, types) |
| claude, codex | `Stop` otherwise | idle |

**Not in release 2026.12.16.** A report for the current submission can carry `reply` with `idle`, `done` or `failed`. Seyal masks it, clips it to 8 KiB, records it in the thread and returns it when the report ends a prompt wait. Built-in hooks send unstamped status hints. After a managed prompt, any reply text on those hints is discarded. Before the first managed submission, the current pane occupant's hook can record an initial reply. If no reply arrives, use the wait outcome and read assistant text with `thread.transcript` when available. A report’s `message` is a status line on every channel. Seyal masks secrets, strips control characters and limits it to 1000 bytes. Use the stamped `reply` field for the turn’s answer.

| claude, codex | `PostToolUse` (only with `agent.hook_post_tool`) | working |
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
- That an approval was answered. `PermissionRequest` fires before the dialog and nothing reports
  the answer. `agent.hook_post_tool` (default off) installs a `PostToolUse` hook that does, at the
  cost of one process per tool call (reinstall hooks after changing it). It does not say which
  tool finished, so a parallel read-only tool, or a subagent's tool, finishing while the main
  dialog is still open also ends the wait early. Without it, an answer
  ends the wait only when the screen shows work (6 s or more later; not if the agent's output
  looks idle or unknown), at the next report, or at the ceiling.
- A `PermissionRequest` also fires when a user hook auto-allows or auto-denies; the wait then
  lasts until one of the above.
- An agent that was killed or crashed back to the shell in a pane whose shell sends no prompt
  marks: only the ceiling ends the wait.
- The `background_tasks` field of Claude's `Stop` payload, the `error` and `error_details` fields of
  its `StopFailure` payload and the exact `Interrupt` and
  `SessionEnd` payloads follow the agents' published hook documentation and were not checked
  against a live agent.
