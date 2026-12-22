# Resource limits (F10)

Every serialized boundary has a named byte budget in [`crates/seyal-protocol/src/limits.rs`](../crates/seyal-protocol/src/limits.rs). Sender and receiver use the same constants; the service budgets (`crates/seyal-core/src/limits.rs`) and the client apply them symmetrically. Measured with `cargo test --release -p seyal-core --test payload_census -- --nocapture` (macOS arm64, release).

## Budgets

| Name | Value | Applies to | Enforced by |
|---|---|---|---|
| `CONTROL_FRAME_BYTES` | 64 KiB | every request; every reply not listed below | server reads requests under it (header check, before the body); client sends under it and the embedded adapter refuses the same requests (`screen_request`); both reply sides |
| `METADATA_FRAME_BYTES` | 512 KiB | replies of `events.poll`, `actions.list`, `api.schema`, `capability.list`, `help`, `layout.get`, `session.list`, every `*.list` and `*.search`, and a few reviewed others (`task.board`, `config.print`, `keys.export`, `skill.get`, ...) | server on send, client on receive |
| `SCREEN_FRAME_BYTES` | 4 MiB | replies of `screen.sync`, `screen.image`, `session.screen` and the content readers (`session.read`, `agent.read`, `pane.capture`, `files.preview`, `job.output`, `attachment.get`, `remote.read_file`, `changes.get`, `checkpoint.diff`, `compat.read`, `history.get`, `thread.get`, `thread.transcript` (Not in release 2026.12.16), `handoff.snapshot`, `review.summary`, `ship.preview`, `agent.mail_read`) | same; also the contract ceiling `MAX_FRAME_BYTES` (was 64 MiB) |
| `INPUT_MESSAGE_BYTES` | 16 KiB | `text` of `session.send_text`, `session.type_text`, `session.paste` | socket client before sending, and the embedded adapter before `Runtime::call` (`screen_request`); `Runtime::call` after authorization (the socket daemon's order). The embedded adapter checks size before authorization, so a restricted embedded caller sending oversized input gets `too_large`, where the daemon gives `denied` |
| `EVENT_BATCH_BYTES`, `MAX_EVENTS_PER_POLL`, `EVENT_DATA_BYTES` | 256 KiB, 128, 64 KiB | one `events.poll` batch; one event's `data` (a bigger one is stored as `{truncated, bytes}`) | `bound_batch`, `Runtime::emit` |
| `MAX_JSON_DEPTH` | 64 | every frame, checked on bytes before parsing | frame reader; `screen_request` before a typed client or the embedded adapter sends |
| `BULK_CHUNK_BYTES`, paste total | 32 KiB, 1 MiB | `bulk.transfer` chunk (base64 in a control frame); a paste transfer | `crates/seyal-core/src/bulk.rs` |
| `IMAGE_CHUNK_BYTES`, `MAX_IMAGE_BYTES` | 1 MiB of pixels, 32 MiB | `screen.image` chunk; one whole image | service, `fetch_image` |
| agent `wait` | `detail` 120 bytes; 8 background types of 32 bytes; count 10000; hook stdin 64 KiB (1 MiB, `reply` 8 KiB and `message` 1000 bytes are **Not in release 2026.12.16**) | `agent.report`, `pane.report`, `seyalctl agent hook` | `agent::WaitIn::into_wait`, `read_hook_stdin` |
| pane timeline (**Not in release 2026.12.16**) | 512 segments and 512 snapshots per pane; one snapshot 2 MiB; `timeline.pane_bytes` 4 MiB, `timeline.total_bytes` 32 MiB (a dropdown of presets in the settings window; both count segments and the held last screen, estimated), `timeline.max_age_mins` 60; `pane.timeline` lists at most 512 entries | `timeline.rs` recorder; `pane.timeline` (metadata class), `pane.snapshot_at` (screen class) | `Recorder::observe`, `enforce_total` |
| MCP stdio | 128 KiB request line, 16 MiB reply line | `mcp::read_line_bounded`, `serve_lines` | the adapter |
| `thread.transcript` | 1 MiB read, 20 messages, 8 KiB a message, 64 KiB a reply | **Not in release 2026.12.16.** the provider transcript file of an agent (only its last 1 MiB is read; lines over 256 KiB are skipped; `limit` is clamped to 1 to 20) | `agents/transcript.rs` (constants `TAIL_BYTES`, `MAX_LINE`, `MAX_MESSAGES`, `MAX_ENTRY`, `MAX_TOTAL`); the reply is screen class but is at most 64 KiB of text |

These ten listings can outgrow 512 KiB and accept pagination (F19, [upgrade](upgrade.md)): the work stores hold up to 4096 records each, which is about 2.3 MB of `task.list` with 200-character prompts. `offset?`/`limit?` give `{items, total, offset, more, next}` (`limit` 1..500, a page is also cut at 256 KiB but always holds one item); paged calls for the nine other listings return this object, while `inbox.list` preserves its `counts` and `hosts` fields alongside the page fields. Without pagination, the nine other calls return their original arrays and `inbox.list` keeps its original object shape; an oversized reply returns `too_large`. These results are consistent over the socket, in process (`Embedded`) and in the window's local backend (`Runtime::call_within_class`). Paged: `work.list`, `task.list`, `receipt.list`, `artifact.list`, `attachment.list`, `inbox.list`, `request.list` (also `status?`), `agent.list`, `checkpoint.list` (git holds the checkpoints, so their number has no cap in Seyal) and `plugin.list` (at most 64 staged plugins, `plugins::MAX_STAGED`; one more is refused with `busy` before its approval request exists, and a new revision of a staged plugin replaces it; one manifest can be up to a control frame, so 64 do not fit one reply). `seyalctl` walks all ten when no page is asked for. The window asks only for what it shows (`inbox.list` limit 30, `request.list {status: pending, limit: 20}`). Pages are positional, not snapshots: an item added or removed during a walk shifts later pages, so a walk can repeat or skip one item (`inbox.list` is newest first, so new items push the rest down; `artifact.prune`, `attachment.gc` and receipt eviction shrink the store). Walk again when exactness matters.

Other listings have separate documented bounds, where verified: `session.list` 256 sessions; `job.list` 256 jobs; `token.list` can retain 256 authenticatable grants (including pane credentials), up to 256 inactive history entries, and separately retained ambiguous legacy entries; `schedule.list` 64; `compose.list` 64; `tool.list` 64; `resume.list` 128; `review.list` 256 comments; `market.list` 500 entries; `agent.view_list` 32; `task.draft_list` 32; `files.list` 500 rows; `settings.list` (one row per registered setting); `alert.list`, `capability.list`, `actions.search` and `work.search` take `limit`; `actions.list`, `theme.list` and `layout.template.list` are fixed registries (measured by `every_argumentless_read_action_reply_fits_its_class`). Also capped: `worktree.list` 200 (`MAX_LIST`), `secret.list` 64, `host.list` 64 (`MAX_PROFILES`); `layout.get` is bounded by tab and workspace names (128 bytes), pane titles (256 bytes) and the number of panes, which is the session cap (256): each tab and pane holds a live or restored session. The workspace count has no cap here (an empty workspace is small). Names and titles over those limits in an older layout file are shortened when it loads. Verified for #58: `script.list` at most 64 subscriptions (each with at most 16 event kinds of 64 bytes and a registered action name) and the `script:` schedules among the 64 schedules (under 200 KB); `buffer.list` 64 named buffers and 20 unnamed ones, each row with a name of at most 32 bytes, an owner of at most 128 bytes (`MAX_OWNER`, refused with `invalid_params` over it) and a 40-character preview (about 30 KB); `connection.list` one row per open connection (at most 128) and the last 64 closed ones, with subjects of at most 128 bytes and scopes from the five grantable names (under 200 KB).

On the development branch, `settings.list` is about 75 KB with `presentation:true`. On a paginated request using `offset` and `limit`, a short page is the last. (**Not in release 2026.12.16** applies to those arguments.)

Adjusted from the provisional targets, with the measurement: metadata 256 -> 512 KiB because the registry's own documentation is big and grows with it: `capability.list` 350 KiB, `api.schema` 297 KiB, `actions.list` 331 KiB, 383 KiB with `presentation:true` in development (**Not in release 2026.12.16**), `help` 144 KiB (the 256 KiB figure is kept for an event batch). `every_argumentless_read_action_reply_fits_its_class` calls the 85 read actions that need no argument and fails if one passes its class. `job.log` replies are cut at 48 KiB (`more: true`; resume with `after_seq`); `session.screen` (the JSON dump of a screen: 54 KiB at 80x24, 331 KiB at 200x60, 1.3 MiB at 400x120) is a screen-class reply, not control.

On the development branch, `actions.list` accepts `presentation:true`, `offset` and `limit`, and `actions.search` adds `offset` to its existing `limit`. (**Not in release 2026.12.16** applies to those additions.)

## Measured payloads (bytes; n = samples; one sample means p50 = p95 = p99 = max)

| Workload | n | p50 | p95 | p99 | max | Class |
|---|---|---|---|---|---|---|
| `core.info` | 20 | 4,392 | 4,392 | 4,392 | 4,392 | control |
| `settings.get` (`ui.sidebar`; 711 bytes with `presentation:true` in development. **Not in release 2026.12.16** applies to that argument.) | 20 | 380 | 380 | 380 | 380 | control |
| `actions.list` | 5 | 349,523; 391,946 with development presentation (not re-measured, **Not in release 2026.12.16**) | | | | metadata |
| `api.schema`, `help` | 3 each | 335,803; 164,830 | | | | metadata |
| `capability.list` (historical; no longer in the census table, covered by `every_argumentless_read_action_reply_fits_its_class`) | 1 | 357,963 | | | | metadata |
| `layout.get` (1, 12, 50 panes) | 3 | 6,450 | 26,255 | 26,255 | 26,255 | metadata |
| `session.list` (1, 12, 50) | 3 | 2,452 | 10,242 | 10,242 | 10,242 | metadata |
| `session.read` (80x24, 200x60, 400x120, coloured; historical census) | 3 | 9,075 | 11,362 | 11,362 | 11,362 | screen |
| `session.screen` (same grids) | 3 | 336,720 | 1,344,840 | 1,344,840 | 1,344,840 | screen |
| `screen.sync` full frame (same grids, attributed cells) | 3 | 17,867 | 66,868 | 66,868 | 66,868 | screen |
| `events.poll` after a 500-event burst | 1 | 12,058 (128 events; was 136,519 for all 500) | | | | metadata |
| MCP `tools/list` (curated) line | 1 | 17,473 | | | | MCP |
| `bulk.transfer` chunk (32 KiB raw) | - | about 43,700 on the wire | | | | control |
| kitty image 1000x900 (3.6 MB of pixels) | 1 | 4 replies, largest 1,398,223 | | | | screen |
| paste at the 1 MiB ceiling | 1 | 33 chunk requests of about 43.7 KiB, then one `session.paste` | | | | control |

The `session.read` payload figures preserve the original census. Its current reply class is screen, as listed in the budget table above. On the 2026-12-22 run the same filled grids gave 472, 546 and 667 bytes, far below the screen text they hold (`session.screen` of the same screens is unchanged); that drop is recorded, not explained here.

Re-measured 2026-12-22 for #30 (macOS arm64, release; capability, kitty image, bulk and paste rows are from the original census). Test process peak RSS for the census alone: 74 MiB (67 MiB originally); 91 MiB for the whole `payload_census` binary. Screens beyond about 150k cells (`session.screen`) are refused with a typed `too_large`; `screen.sync` carries about 20 bytes per attributed cell and keeps the same grids far under the limit. A full 4M-cell frame would not fit; that is the explicit result, not a drop.

## What happens at a limit

- Request header over the control limit: the service replies once `too_large` (id 0) and closes. No body is read or allocated; nothing is dispatched, approved, emitted or changed (`tests/limits.rs`).
- Malformed, truncated, deeper than 64: `invalid_params`, close. A frame that stalls part-way is dropped at the frame deadline (15 s, one deadline for the whole frame, so trickling bytes does not extend it).
- Reply over its class: the service sends a typed `too_large` instead and keeps the connection. A client that sees an oversize header closes the link and uses a new one.
- Input over one message: `too_large` after authorization (a caller without the scope is told `denied`), before any effect. Larger input goes through `bulk.transfer` (begin, numbered chunks, end; then `session.paste {bulk}`); `seyal_client::bulk::paste` does it. Wrong order is `duplicate_chunk` or `missing_chunk`, short is `incomplete`, over the declared total discards the transfer. At most 4 open per client and 32 MiB declared in the process; a transfer belongs to its connection, is dropped when it closes or after 120 s idle, and a finished one is consumed once.
- Images: `screen.image {offset, length}` returns at most 1 MiB of pixels with `total`; `seyal_protocol::screen_sync::fetch_image` reassembles and refuses reordering, a changed generation or a total over 32 MiB.

## Classification is enforced

`crates/seyal-core/tests/payload_census.rs` fails until every registry action is decided: every action whose params look like content has a reviewed bound (`CONTENT_ACTIONS`); every `scope: read` action is content, a listing/metadata/screen-class reply, or in `FITS_CONTROL` (a small answer of fixed shape); an action whose description says it returns a diff, log, file or output cannot sit in the control class unreviewed (a made-up `{path}` action is the test's mutation); every action that mentions `timeout_ms`, `wait_ms` or `wait` is in `WAITING_METHODS` or a reviewed exclusion. `history.get` and `attachment.get` are paged (`offset`, `limit`/`length`, `total`, `more`); `job.output` and `job.match` report the tail they used (`tail_bytes`, `truncated`). Plugin and extension actions registered at run time are not in the registry: they are control class, take a control slot, and their reply deadline is the 120 s base plus any explicit `timeout_ms`/`wait_ms`. `agent.prompt` text is at most 32 KiB (it is stated in the MCP tool description); longer prompts are refused before anything is sent.

The guard is a measurement: `every_fits_control_action_stays_under_the_control_limit_on_a_large_state` builds a large state (200 tabs, 55 agents with threads, queues and mail, 300 tasks, drafts and works, 200 jobs, 300 requests of 200 options, a full-block 400x120 screen with scrollback, a repository with 400 staged and 400 untracked files), calls every `FITS_CONTROL` action over the socket and fails if one is `too_large` (the largest is `activity.state` at about 33 KiB on the 2026-12-22 run; 16 KiB originally). Putting `session.wait` back into `FITS_CONTROL` makes it fail at 73 KiB (checked by hand). `FITS_CONTROL` actions the test cannot call (a host, a provider, a record it does not create) are in a reviewed `UNMEASURED` list. A second test lists every source file that blocks on a wait (`pool::wait`, `recv_timeout`, `wait_timeout`) with the actions it holds a caller in; a new file fails until reviewed, and each listed action must be in `WAITING_METHODS` (this is how `schedule.tick` and `tool.call` were found). `agent.wait_regex` has a handler but no registry entry (an embedded caller only); its wait is capped at `MAX_WAIT_MS`.

## Service budgets and fairness (`ServerLimits`, reported by `core.health.limits`)

| Budget | Default | Over it |
|---|---|---|
| Connections | 128 (the F07 connection cap) | one typed `busy` frame, then close |
| Requests served at once, not waiting | 32 | `busy` reply, connection stays |
| Requests served at once that wait (the methods in `WAITING_METHODS`: event and screen waits, `*.wait`, `agent.prompt`, `agent.cancel`, `session.run`, `remote.*`, `host.*` network calls, `script.invoke`/`exec`, `gate.run`, `fan.verify`; chosen by method, plus three parameters (`request_waits`): `agent.start` with `wait_ready: true` and `agent.delegate` with a `prompt` wait for readiness here, and `agent.cancel` with `wait_ms: 0` is a control request) | 96, a separate pool | `busy` reply |
| Request and reply bytes held at once, all connections | 64 MiB | request: `busy` and close; reply: `busy` reply |
| In flight per connection | 1 (requests are read and answered in order) | later requests wait in the socket |

A slow reader holds only its own thread and its encoded reply bytes (the parsed result is released first); the reply counts against the byte budget while it waits and its write ends at the frame deadline. PTY output and other clients do not wait on it: replies are written after every runtime lock is released. The MCP adapter (`seyal-mcp`) decides with the same `request_waits`: a call that waits gets one of its 8 wait lanes and its own service connection, and every other call is served in order on one routine connection, so a list or read never queues behind a wait on either side. An immediate cancel (`agent.cancel {wait_ms: 0}`) is answered and reaches the agent while every wait slot or lane is held; a cancel that also waits to see the agent stop needs a free one (`routine_reads_and_an_immediate_cancel_are_served_while_readiness_waits_hold_every_wait_slot`, `a_list_and_an_immediate_cancel_are_answered_while_agent_waits_hold_every_lane`). `agent.prompt` is always a wait lane, as the service has always counted it: it holds its caller while the prompt is submitted. Idle connections and long polls are not timed out: only a frame in progress and a reply in progress have deadlines. Client side: a call may take 120 s plus the wait it asks for (`timeout_ms`/`wait_ms`, at most 60 s); `set_reply_timeout` overrides.

Counters (`core.health` -> `limits`): connections open and refused, failed accepts (`accept_errors`; see [failure injection](failure-injection.md)), in-flight now and refused, bytes in use, high water and refused, frames too large, malformed, truncated, read and write timeouts, replies too large, inputs too large; `bulk_transfers` open.

## Waits end when the caller is gone (#66, #89)

An observing wait ends when its caller is gone: `events.poll`, `screen.sync`, `session.wait`, `job.wait`, `job.match`, `request.wait`, `agent.wait`, `agent.wait_regex` and the wait after `agent.prompt` sent its text (`limits::CANCELLED_WITH_CALLER`). While it waits, the connection thread looks up every 200 ms (`lifecycle::WAIT_SLICE`, with no runtime lock held): has the peer **closed** the connection (macOS: kqueue `EV_EOF` on the write filter; Linux: `POLLHUP`; anything else: end of stream on a peek) and is the token still active. The wait then ends through the same `lifecycle::cancelled()` that shutdown uses; the slot, thread, connection and byte budget go back. What the caller gets: nothing (a closed peer reads nothing); a revoked or expired token gets `auth_failed` (also for an `agent.prompt` whose text was already sent: the prompt is not undone) and the connection stays closed to further requests; shutdown keeps its existing codes (`shutting_down`; `events.poll`/`screen.sync` end with an ordinary short result). No new error code. A peer that only **half-closes** (shuts down its writing side after sending, as `socat` and `nc -N` do) is not gone and gets its answer, as for every other call (`fault_ipc`); a pipelined next request is left unread and counts as alive. Only a full close, or a client that dies (the kernel closes its end), cancels. The Linux check follows `unix_poll` semantics and is not verified on Linux here.

Mutations are never cancelled by their caller: `remote.*`, `host.*`, `script.*`, `gate.run`, `fan.verify`, `schedule.tick`, `tool.call` and the other waiting methods run to completion or to their own `timeout_ms` when the client leaves (`a_remote_mutation_runs_to_completion_when_its_caller_leaves`). Their slot is held until then (at most 60 s).

A cursor ahead of the service (`events.poll {after > last_seq}`) over the socket is answered at once with `gap_reason: ahead`. An in-process caller gets a bare list with no gap flag, so its `events_after` still waits for such a cursor (no spinning loop).

| Case (60 s wait, client closes) | Before | After (macOS arm64, debug) |
|---|---|---|
| `events.poll`, `screen.sync`, `session.wait`, `job.wait`: slot, connection, bytes released | 60 s (own timeout) | about 0.2 s |
| 96 abandoned waits (the whole waiting pool) | pool full for 60 s | empty in under 1 s |
| `events.poll` with `after` 2^40 | 60 s, then the gap | immediate gap (`ahead`) |
| revoked token, in-flight `events.poll` | runs to its timeout | `auth_failed` in about 0.2 s |

Linux aarch64 evidence from [#185's native soak](fuzzing.md): 40 abandoned long polls, unread replies and half frames each left the service in under 0.1 s. Abandoned non-waiting calls such as `actions.list` still run to completion and occupy an in-flight slot; the soak driver now holds new abandoned requests back when the service reports 16 or more in flight.

Tests: `crates/seyal-core/tests/waits_cancel.rs`.

## Stress: 128 slow clients

```sh
cargo test --release -p seyal-core --test limits_stress -- --nocapture
```

128 clients each ask for `actions.list` (about 341 KiB) four times and never read. With a 2 MiB byte budget: queued-bytes high water 2,074,932 (never above the budget), 128 replies refused for want of budget (typed `busy`), the 129th connection refused, peak RSS 4.9 -> 107 MiB (+102 MiB; macOS arm64). Re-run 2026-12-22 (release): high water 1,749,892, 109 replies refused for bytes, peak RSS 5.9 -> 117 MiB (+111 MiB). The RSS is not the queue: it is the parsed results of at most 32 concurrently served requests (each `actions.list` result is about 3 MiB as a value), which `max_inflight` bounds. Lower `max_inflight` to trade throughput for that figure.

## Not covered here

Calls that wait for a terminal-engine reply use a per-call five-second deadline covering queue admission and the reply. This includes history/search and image reads; `session.read` returns the latest published snapshot without a request/reply round trip. The `click_move` side effect is claimed atomically: if it has not started when the deadline expires, it will not run later; if already claimed, the caller waits for its result rather than returning a timeout. Fire-and-forget messages still use bounded-queue backpressure. PTY input is written on its own thread behind a bounded queue (64 chunks): when a child reads its input slower than it arrives (or never), input beyond the queue is dropped silently, whatever its kind (keys, paste, mouse, wheel, terminal replies), instead of stalling the session. `actions.list` takes `offset`/`limit`; a short page is the last. Memory beyond the frame, byte and in-flight budgets (a runtime's own state) is out of scope. The full performance matrix is run at milestone close.
