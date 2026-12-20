# Pane timeline

**Not in release 2026.12.16.** A bounded, in-memory record of what happened in a pane. It exists so a person or an agent can ask "when did this pane start needing me, and what did it show?" without a scrollback search. It is part of Core; a client view is separate and does not exist yet (no Term indicator that recording is on).

## What is kept

- **State segments** (`timeline.states`, on by default; no screen content): `{start_ms, end_ms, state, source}` (`end_ms` is null for the open one). `state` is `working`, `needs_you`, `failed`, `done`, `idle`, `background` or `unknown`. The state is the pane header's status (`panel_api::lifecycle_status`, the same function), so the two agree: `source` is the header's evidence (`agent_report`, `shell_integration`, `runtime_approval`, `session_exit`). `background` is an agent that reports idle with a `background` wait (the header shows that in the row's `wait`). When the header shows nothing (a stale report, a foreground job with no shell integration) the open segment ends and an `unknown` segment (source `none`) starts, so the timeline never shows a state the header does not. A pane that leaves the scope (its agent was removed under `timeline.scope` `agents`) is no longer looked at, so its open segment ends as `unknown` once. A report ended by the screen can show in the timeline one 500 ms check after the header (the check reads the report as the header's agent read has set it aside). Up to 512 segments per pane.
- **Screen snapshots** (`timeline.snapshots`, **off by default**, a person opts in): the screen as the compact rows `screen.sync` uses, taken when the state changes (the screen before and after), when the program exits, and at most every `timeline.snapshot_interval_secs` while the screen changes. Nothing is taken while the live view is scrolled back.
- `timeline.scope` is `agents` (default: panes with an agent) or `all`. A record lasts as long as its session; it is dropped when the session goes.

Never written to disk: a restart leaves it empty. It never appears in events, `diagnostics.bundle` or `privacy.export`, and there is no event type for it. Intervals and expiry use a monotonic clock; only the returned times are wall time.

## Who can read it, and what that means

- Any caller that may read the pane (`read` scope on its session, which includes an MCP profile that has the opt-in and no target limit) can read every snapshot still held, up to `timeline.max_age_mins`: **screens from the past, including a secret that was on screen and has since been cleared**. Keep `timeline.snapshots` off if that is not acceptable.
- Echo-off prompts (a password typed with no echo) are not captured because they are never on screen, but Seyal has no secure-input concept: a secret a program prints, or an agent's screen shows, is on screen.
- **Clearing and the settings are for a person.** `pane.timeline_clear` and `privacy.delete {what:["timeline"]}` (one shared rule) need a caller with no grant token or one holding the `approve` scope, so an agent's grant cannot erase the record of its own pane even though it can supply `confirm` itself. `all:true` is refused to a target-limited connection. Every `timeline.*` setting is a consent key like `mcp.grant`: `settings.set`, `settings.reset`, `privacy.delete {what:["settings"]}` (refused whole if any stored consent key is set) and `config.reload` (every changed key is checked before any is applied) of any of them need `approve` (a person's connection, the CLI, the settings UI and the config file have it). All seven are covered, not just the switches, because each changes what is recorded or how long it is kept: turning snapshots on exposes past screens, and turning states off, narrowing the scope, shrinking the caps or the age erases records.

## Masking (best effort)

Every snapshot row goes through the masking exports use (credential shapes and `privacy.config` patterns; the patterns are read once per check, not per line). Three passes: each soft-wrapped line as a whole; each row with frame characters (box drawing, `|`) removed; and runs of two or three adjacent rows joined without their frames, for full-screen programs that wrap and frame text themselves. A line the masking changes is stored as masked plain text in the screen's default colours; a row that only hides a secret across rows is replaced by `[redacted]`; image placements are dropped; the title and directory are masked. Limits: a secret in a shape nobody configured, spelt with look-alike characters, or split over more than three rows or around other text is not recognised.

## Bounds

`timeline.pane_bytes` (4 MiB) per pane, `timeline.total_bytes` (32 MiB) overall (both are dropdowns of preset sizes in the settings window, under Advanced), `timeline.max_age_mins` (60). A pane's count includes its state segments (about 48 bytes each) and the last live screen it holds so it can save the screen from before a state change; that screen is counted at an estimate of its heap size (a 24x80 screen about 93 KB, 50x200 about 481 KB, in the worst case of distinct text in every cell) and is dropped when it would not fit. Over a cap, the oldest snapshots go first, then held screens, then the oldest segments of the pane with most (every pane keeps one). Identical rows are one allocation and count once. One snapshot is at most 2 MiB encoded. Settings are in [config](config.md); budgets in [limits](limits.md).

## Actions

| Action | Scope | |
|---|---|---|
| `pane.timeline {pane, since_ms?, limit?}` | read | `{session, recording:{states, snapshots, scope, memory_only}, since_ms, now_ms, segments:[{start_ms, end_ms, state, source}], snapshots:[{id, at_ms, cause, state}], truncated}`. `recording` tells whether this pane is being recorded right now (settings on and the pane in scope: `all`, or an agent on this pane), so recording is never invisible (SCRIPT-025). |
| `pane.snapshot_at {pane, at_ms\|id}` | read | The snapshot at or before the time, as `{id, at_ms, exact:false, redacted:true, frame}`; `frame` is an ordinary full `screen.sync` frame (`Mirror::apply` decodes it). Needs the access `session.read` of that pane's session needs. |
| `pane.timeline_clear {pane\|all, confirm:"clear"}` | control | Discards the recording (see above for who). |

## Cost (measured)

`cargo test --release -p seyal-core --lib snapshot_cost -- --nocapture` runs the real masking path (credential shapes plus a configured literal, with the window passes). Apple silicon, release, screens with distinct coloured text in every cell:

| Screen | Bytes kept per snapshot | CPU per snapshot | Held screen (estimate) |
|---|---|---|---|
| 24x80 | 21 140 | about 190 us | 92 960 |
| 50x200 | 103 630 | about 470 us | 481 450 |

An identical screen again adds no row bytes (about 1 KiB of bookkeeping per snapshot). The check runs on the supervisor's existing 500 ms tick and returns at once with both settings off; no thread or timer is added. With four agents, the per-check agent read is 1.9 us (it was the full `agent.list`, 40 us, which observes every agent's screen); the whole check is 16.5 us (`the_check_is_cheap_next_to_the_agent_list_it_replaced`).

## Known limits

Snapshot encoding and masking run while the recorder's lock is held (the supervisor thread, up to about 0.5 ms for a large screen), so a concurrent `pane.timeline` read can wait that long. The recorder is read by pane id and session; two agents on one pane resolve by name order, as the panel row does.
