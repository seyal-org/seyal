# Pane timeline

A bounded, in-memory record of what happened in a pane. It exists so a person or an agent can ask "when did this pane start needing me, and what did it show?" without a scrollback search. It is part of Core; a client view is separate.

## What is kept

- **State segments** (`timeline.states`, on by default; no screen content): `{start_ms, state, source}`, with `state` one of `working`, `needs_you`, `failed`, `done`, `idle`, `background` and `source` the evidence the pane header shows (`agent_report`, `shell_integration`, `runtime_approval`, `session_exit`). The state is the pane header's status (`panel_api::lifecycle_status`), so the two cannot disagree. Up to 512 segments per pane.
- **Screen snapshots** (`timeline.snapshots`, **off by default**, a person opts in): the screen as the compact rows `screen.sync` uses, taken when the state changes (the screen before and after), when the program exits, and at most every `timeline.snapshot_interval_secs` while the screen changes. Nothing is taken while the live view is scrolled back.
- `timeline.scope` is `agents` (default: panes with an agent) or `all`.

Never written to disk: a restart leaves it empty. It never appears in events, `diagnostics.bundle` or `privacy.export`, and there is no event type for it.

## Masking

Every snapshot row goes through the same masking as exports (credential shapes and `privacy.config` patterns). A wrapped line is masked as a whole, so a secret that wraps over two rows is still one match. A line the masking changes is stored as masked plain text in the screen's default colours; image placements are dropped; the title and directory are masked. Masking is best effort: a secret in a shape nobody configured, or spelt across look-alike characters, is not recognised.

## Bounds

`timeline.pane_bytes` (4 MiB) per pane, `timeline.total_bytes` (32 MiB) overall, `timeline.max_age_mins` (60). The oldest snapshots go first; identical rows are one allocation and count once. One snapshot is at most 2 MiB encoded. Settings are in [config](config.md); budgets in [limits](limits.md).

## Actions

| Action | Scope | |
|---|---|---|
| `pane.timeline {pane, since_ms?, limit?}` | read | `{session, recording:{states, snapshots, scope, memory_only}, since_ms, now_ms, segments, snapshots:[{id, at_ms, cause, state}], truncated}`. `recording` tells whether this pane is being recorded right now, so recording is never invisible. |
| `pane.snapshot_at {pane, at_ms\|id}` | read | The snapshot at or before the time, as `{id, at_ms, exact:false, redacted:true, frame}`; `frame` is an ordinary full `screen.sync` frame (`Mirror::apply` decodes it). Reading it needs the same access as `session.read` of that pane's session. |
| `pane.timeline_clear {pane\|all, confirm:"clear"}` | control | Discards the recording; `privacy.delete {what:["timeline"]}` does too. |

## Cost (measured)

Run `cargo test --release -p seyal-core --lib snapshot_cost -- --nocapture`. On the development machine (Apple silicon, release build) one snapshot of a screen with distinct coloured text on every cell, which is the worst case:

| Screen | Bytes kept | CPU |
|---|---|---|
| 24x80 | 21 140 | about 70 us |
| 50x200 | 103 630 | about 155 us |

An identical screen again adds no row bytes (about 0.9 KiB of bookkeeping per snapshot). The check runs on the supervisor's existing 500 ms tick; with both settings off it returns at once, and no thread or timer is added.
