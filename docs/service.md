# Service and window

`seyal-term` has two roles in one binary.

- **Service** (`--service [--session NAME]`): headless runtime. Owns the shells, serves the
  per-user socket (the same socket `seyalctl`, `seyal-mcp` and `--ctl` use), restores the saved
  layout at start (fresh shells, saved working directories), saves it as it changes, raises
  system notifications for agents that are blocked or done, and keeps running with no window.
  It detaches from the launching terminal (own session, ignores hangup).
- **Window** (default): finds the service for its session name, starts it if absent
  (log: `service[-NAME].log` in the state dir), and attaches as a client. Closing or crashing the
  window changes nothing in the service. A window that finds its service gone restarts it when it
  crashed (stale socket) and exits when it was stopped on purpose.

## Lifecycle

| | |
|---|---|
| Socket | default session: the per-user socket (`core.sock`); named: `core-NAME.sock`; protocol bump N>1: `core-vN[-NAME].sock`. `SEYAL_SOCKET` moves the directory. |
| One service per name | exclusive `flock` on `<socket>.lock` before the stale-socket check; a second service exits. The default session also refuses to start beside another live daemon of the same user (old in-window runtime, `seyald`). |
| macOS Dock | The app bundle runs the service from a signed helper with its own app identity and `LSUIElement` set. Finder and the Dock open the window bundle even while the helper owns live shells. An older service that remains running keeps its original identity until it hands off or stops. |
| Stale socket | a connect that fails means leftover; it is removed on the next start. |
| Older service after an app update | Stable macOS releases reject live handoff and use an explicit cold service restart. If the window can attach to a compatible service, use the palette's **Quit Seyal and End All Shells**, confirm, then relaunch to activate the updated Core. The saved layout returns with fresh shells, and old shell processes and jobs end when the service stops. If an older service prevents the window from opening, its alert leaves the service running and gives a targeted stop command. Stopping ends that service's shell processes and jobs. Outside stable macOS releases, automatic startup handoff is narrowly triggered when a new window inspects `workspace.create` through `api.schema` and sees that the service still requires `name`. The window then asks the service to hand off to the current embedded executable on the same socket. This schema check is a legacy compatibility trigger, not the general update policy. Both services must support version 4 of the live-handoff protocol. On eligible builds, `/4` transfers live PTY ownership, bounded screen-history evidence and bracketed-paste mode when supplied by the outgoing service. Full scrollback, mouse mode and adopted child exit status are outside the transfer contract; output is not guaranteed lossless. Transfer is refused above 200 PTYs or a 16 MiB envelope, for an older handoff envelope, running jobs or saved-host SSH panes. The host label of `remote.session` panes is not carried. 2026.12.16 and 2026.12.17 services also refuse handoff when they have no live terminals. A refusal before public socket takeover leaves the old service serving, and the window does not open. A failure to receive final PTY ownership release after takeover reports an error and leaves the successor's terminal I/O paused. A schema check failure or unrecognised answer is ignored and the window connects as before. See [session restore behavior](../website/src/content/docs/terminal/session-state.md). The app never cold-stops a service automatically. |
| Protocol bump | the new window talks to a new socket; the old service keeps its shells until stopped. `seyal-term --stop-all` stops every service. |
| Stop the service and end all shells | In release 2026.12.16, select `app.quit_all` from the palette and confirm. On the development branch, search the palette for and choose **Quit Seyal and End All Shells** (`core.stop`), and confirm in the card. (**Not in release 2026.12.16** applies to the development command.) These palette commands keep the saved layout. A direct `core.stop` call needs a confirmation argument only when it deletes the saved layout (`discard:true` requires `confirm:"discard"`). |
| Close or quit the window | In release 2026.12.16, macOS Cmd+Q quits the app and leaves the background service running. The app menu’s Quit item does that in both versions. On the development branch, with `quit.behavior = "ask"` and an empty `session.running` list, closing and quitting both keep the service running quietly. With work in the list, choose whether to keep or stop it. (**Not in release 2026.12.16** applies to `quit.behavior`.) See [keyboard bindings](term-keys.md). |
| Named sessions | `--session NAME`, `session start NAME`, `session list` (running and saved), `--ctl --session NAME ...`. |
| `--local` | old behaviour: the window hosts its own runtime (shells end with it). Used by tests, `--bench`, `--snapshot`. |

The window's first screen epoch establishes the connection. A later epoch change invalidates
screen caches. After a same-boot service crash, Core detects the stale socket and records the
interruption. The window acknowledges it through `notice.claim` after presenting the banner.
An orderly service stop removes the socket. A reboot or a live handoff also needs no restart banner.
Automatic pane recovery checks that the expected shell is still missing under Core's layout
mutation lock. Older services without that guard can still serve live panes.

## Screen sync (`screen.sync`, version 1)

Pull protocol, so nothing queues per client. The client sends the generation it holds per
session (and the service `epoch`); the service answers with a full frame or only the rows that
changed after that generation (each row carries the generation it last changed at), and waits up
to `wait_ms` when nothing changed. Resize, an unknown generation, or another epoch (service
restart) give a full frame; a frame whose `base` the client does not hold is rejected and the
client asks from 0. `max_bytes` bounds one answer; `pending:true` means call again at once.
Rows are run-length encoded binary (base64 in the JSON frame); cursor, title, scroll and the
rest of the screen travel as a small `meta` object every frame. Input, resize, mouse and paste
are the existing `session.*` actions. `core::screen_client::ScreenFollower` is the client side.

### Inline images

Frames carry image *placements* in `meta.images` (at most 64: id, generation, cell, pixel size,
source crop, z), never pixels. A client fetches pixels once per `(session, image id)` with
`screen.image {session, image}` (base64 RGBA, refused over 32 MiB; the engine already bounds
decoded size and total storage) and keeps them in a byte LRU (128 MiB, `core::lru`); a placement
with a newer generation fetches again. Failures are remembered until the generation changes.
`session.resize` takes `cell_w`/`cell_h` (pixels) so the engine sizes images in the window's own
pixels. The window uploads textures lazily (`images_gpu.rs`, 128 MiB LRU, older generations freed
at once), draws below-text images between cell backgrounds and glyphs and above-text ones after
the cursor, scissored to the pane's text area; images wait while panes animate. Limits: an image
larger than the GPU's texture size is not shown; "below background" is drawn with "below text".

One window sizes a terminal at a time (`session.resize` with `client`); a window takes over when
it gains focus. Measured key-to-echo (cat, 60 samples, M5 Pro): in-process 11.19 ms, via screen
sync 11.23 ms median.

## Windows and notifications

Windows report `{id, socket, focused, session}` (`window.report`, every 3 s and on change; 10 s
TTL, so a killed window is forgotten). The service raises a notification for a new blocked/done
agent state unless a focused window shows that agent's terminal. `ui.screenshot` on the service
forwards to the focused window, which serves it on a private socket.

## Measured (Apple M5 Pro, release `seyald`/service, 64 MiB of text through one PTY)

Throughput with the service draining the PTY and no window: 87.2 MiB/s (same run on the
previous commit: 84.1 MiB/s); target >= 70. Key-to-echo: see above. Debug builds are far slower
and are not a measure.

## Verified live (isolated socket and state dir, real window and GPU)

A window created panes and ran `sleep 300` and 3,000 lines of output. Killing the window left
both shells running, and reopening it showed the same panes and scrollback. Killing the service
with the window open restarted it and restored titles, split sizes, and working directories with
fresh shells. `core.stop` closed the window, and `core.stop {restart:true}` kept it open.
`ui.screenshot`, `--ctl`, and `window.list` worked against the service.
