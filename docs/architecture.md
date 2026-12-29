# Architecture and dependency rules (F05, F06)

For agent orchestration specifically, see [current packaging and logical component diagrams](design/agent-orchestration-completion.md#architecture-diagrams--audited-packaging-and-intended-runtime-boundaries) and amended [ADR-0005](adr/0005-agents-crate.md). The current pack boundaries and Core effect authority remain as implemented; the logical target is not a claim of compile-time Teamwork independence. The orchestration completion sequence does not require a new crate or service.

Observed from code at `foundation/engineering` 1b4b692 (the SHA this file was last checked against; update it when you re-verify). Anything not seen in code is marked **open**. Companion docs: [baseline](baseline.md), [Rust standards](rust-standards.md), [engineering checks](engineering.md). Entry-point tables are machine-checked: `scripts/check-boundaries.py` fails if a listed file or symbol disappears.

## 1. Crates and runtime modes

Five Cargo packages (`Cargo.toml` workspace, a dev convenience): `seyal-protocol` (the wire contract, F06), `seyal-client` (typed client, F06), `seyal-browser` (the agent browser engine, an optional dependency of `seyal-core` behind `runtime`; no Seyal dependency), `seyal-core`, `seyal-term`. Features: `crates/seyal-core/runtime` (default) and `crates/seyal-term/embedded` (default; pulls in the optional `seyal-core` dependency). `seyal-term` always depends on `seyal-client` and `seyal-protocol`.

```
                       one wire contract: the seyal-protocol crate, length-prefixed JSON frames, owner-only Unix socket
 seyal-term (client)  <------------------------------------------------>  service process
 winit + wgpu + AccessKit                                                  seyald  OR  seyal-term --service
 App (volatile UI state)                                                   Runtime = the only owner of
   Backend::Remote ---- Client + ScreenFollower (screen.sync mirrors) -->    sessions, layout, settings,
   Backend::Local  ---- Arc<Runtime> in the same process (embedded) ----+    work, agents, jobs, files
        [feature embedded]                                              |    Session = PTY + VT engine thread
                                                                        +--> same Runtime::call(action) either way
 seyalctl / seyal-mcp / --ctl / --mcp: other clients of the same socket (agents, scripts)
```

| Mode | How it starts | Who owns state |
| --- | --- | --- |
| Service (normal) | window runs `service::ensure`, which spawns `seyal-term --service`; or `seyald` | the service's `Runtime`; windows are clients |
| Embedded | `seyal-term --local`, `--snapshot`, `--bench`, tests: `Backend::Local(Arc<Runtime>)` | the window's own `Runtime` (it also serves the default socket, `app/events.rs`) |
| Standalone CLI | `standalone.rs` (no daemon, never binds the user socket) | the calling process |

Must stay identical in all modes: every capability is an action reached through `Runtime::call` (ADR-0002), so the embedded adapter and the socket client expose one contract; `Backend` has no mode-specific actions. Preserved: the embedded adapter is unchanged (`Backend::Local`).

**Service-only build (F05 criterion closed by F06).** `cargo build -p seyal-term --no-default-features` (`cargo check --no-default-features --all-targets` fails by design: tests need the runtime) links `seyal-client` and `seyal-protocol` only: **the `seyal-core` package is not in the tree** (`cargo tree -p seyal-term --no-default-features` lists no `seyal-core`, libghostty-vt, portable-pty, regex, toml or sha2; png remains a direct `seyal-term` dependency; both checked by `scripts/check-independence.sh`). It connects to a running service and cannot host one; the `--local/--service/--snapshot/--bench/--ctl/--mcp` modes, the window-to-service bridge (`ui.screenshot` forwarding, focus reports) and MCP auto-registration are compiled out. The default build keeps the embedded adapter (`seyal-core` as an optional dependency behind `embedded`); both builds pass `make check`, and `make test` and `make test-full` run the default one.

## 2. State authorities and mutation paths

One writer per resource; the owner is always a `Runtime` (`Arc`, interior `Mutex` fields). Clients hold only copies.

| State | Authority (created) | Mutated by | Observed by |
| --- | --- | --- | --- |
| Terminal grid, scrollback, modes | `Session` engine thread (`seyal-engine`), the non-`Send` VT engine never leaves it | PTY output (reader thread via bounded channel), `Session::key/write_raw/resize/...` messages | `Session::snapshot` (`Arc<Screen>` + generation); `screen.sync` diffs for remote windows |
| Child process, PTY fds | `pty::spawn` / `pty::adopt`, owned by `Session` | `Session` only (resize, kill, exit) | exit flag in the snapshot |
| Layout (workspaces, tabs, splits, panes) | `Runtime.model: Mutex<Model>` | layout actions through `Runtime::call` | `layout.get` actions; `events.poll` |
| Persistence | `Runtime::save_layout` -> `persistence::persist::write` (write, fsync, rename, keep previous) | layout changes; shell cwd changes | restore at `Runtime::with_state` |
| Settings, work items, jobs, plugins, remote/script state | own `Mutex` fields of `Runtime`, files beside the layout file | their actions only | actions, events |
| Agent lifecycle and activity | `Runtime.agents` (reported state from hooks, observed state from the screen, `agent.rs`); `activity.state` is a pure read over agents, jobs, processes | agent/hook/job actions; `activity.seen` is the only clearing write | sidebar, CLI, MCP through one action |
| Protocol/service state | `server.rs` (socket, connection cap), `Runtime.log` (events, bounded history), `screens: ScreenSync` (per-session row generations) | connections via `Runtime::call`; `Runtime::emit` | `events.poll`, `screen.sync` |
| UI state (overlays, focus, selection, drags, scene, GPU atlases) | `App` in `seyal-term` | window events on the event-loop thread only | the renderer; discarded and rebuilt from `layout.get` + screens on reconnect (`App::sync`) |
| Window sizing authority | service: one window per terminal (`session.resize_owner`) | `App::take_over_sizing` | all windows |

Synchronization rules stated in code: engine ownership by thread confinement; clients never touch the engine (`session.rs` module doc); layout writes are ordered by a snapshot ticket, not by holding the model lock; state files are never overwritten when newer-format (`persist.frozen`); one daemon per user (`server::migrate_legacy`, `lock_start`).

Closed (F19, ARCH-F19-03): (a) one writer per state directory. A runtime holds an exclusive `flock` on `state.lock` in its state directory (`statelock.rs`) for its lifetime; `Runtime::try_with_state` returns a typed `busy` error naming the owner's pid when another live process holds it (`Runtime::with_state`, used by embedders and tests that model a restart in one process, takes no lock). `seyald`, the term service and `seyal-term --local` use it and exit 2 with that message, so a window cannot open the default state while the service owns it, and a second service is refused. The OS drops the lock when its owner dies (a crash leaves a file, never a lock). A live handoff or restart releases the lock just before the successor starts and takes it back if the handoff fails. If `state.lock` cannot be created (read-only directory) or the filesystem has no locks (some network filesystems), the runtime starts as before without one, prints a warning on stderr and reports `core.health.state_lock: "unavailable: ..."`. Known window: a live handoff or restart releases the lock just before the successor starts, so for that moment a third process could take it; the successor then exits with the `busy` message, and the old daemon (which retries to take the lock back; if it cannot, `core.health.state_lock` says `lost`) keeps running, at worst beside the intruder. The current versioned live-handoff protocol stops admission before snapshot and transfer, keeps one state owner through the successor claim, and requires explicit PTY ownership release before resumed I/O. A refusal before socket takeover leaves the incumbent serving; after takeover, the successor cannot resume PTYs without the final release. See [ADR-0004](adr/0004-live-handoff.md). This protocol has bounded snapshot and message limits and does not claim recovery from arbitrary filesystem failure. The "remains in local mode" notice in `app/events.rs` now only appears for a window that owns its state: a service owning the state stops `--local` before it opens. (b) closed by F07: lock order, bounded work classes and shutdown are in [runtime](runtime.md). (c) closed by F07: `save_layout` copies the model and writes after releasing its lock.

## 3. Hot paths

| Path | Route | Constraints seen in code |
| --- | --- | --- |
| Input to PTY | `WindowEvent::KeyboardInput` -> `App::key_pressed` -> `Backend::call("session.send_key")` -> `Runtime::call` -> `Session::key` -> `Msg::Key` -> engine thread encodes and `write_all` to the PTY | `Runtime::call` validates schema and authorizes per call; request/reply into the engine thread has no timeout (open, listed in Rust standards) |
| PTY output to grid | `seyal-pty-read` thread reads 64 KiB -> `sync_channel(32)` -> `seyal-engine` thread feeds the VT engine -> publishes `Arc<Screen>` at most every `WATCHED_GAP` (8 ms) while a client reads the session, every `UNWATCHED_GAP` (100 ms) after 2 s with no read and no waiter (`session/interest.rs`; the supervisor's own reads do not count), `wake()` | bounded queue is the back-pressure; the reader copies each chunk (`to_vec`) once; each publish builds a full `Screen` (cost unmeasured: **open**); a synchronized-update hold is bounded (`SYNC_MAX`) |
| Screen to window | `UserEvent::SessionOutput` -> `App::sync` -> `Backend::screen` (local: `Arc` clone; remote: `ScreenFollower` mirror) -> `App::draw` -> GPU | readers share `Arc<Screen>`, no grid copy; remote is a pull protocol (`screen.sync`), a slow client cannot grow the service; wakes coalesced per `WATCHED_GAP` |
| UI updates | `Runtime::emit` -> `events.poll` batches (<=128) -> `UserEvent::RuntimeEvents` -> `refresh_layout` | proxy queue is unbounded; stalled UI thread lets batches accumulate (open, Rust standards) |

Entry points (checked by the script):

| File | Symbol |
| --- | --- |
| `crates/seyal-term/src/app/events.rs` | `window_event` |
| `crates/seyal-term/src/app/keyboard.rs` | `key_pressed` |
| `crates/seyal-term/src/app/compose.rs` | `sync` |
| `crates/seyal-term/src/app/compose.rs` | `draw` |
| `crates/seyal-term/src/app.rs` | `take_over_sizing` |
| `crates/seyal-term/src/backend.rs` | `Backend` |
| `crates/seyal-core/src/runtime/call.rs` | `call` |
| `crates/seyal-core/src/runtime/mod.rs` | `Runtime` |
| `crates/seyal-core/src/runtime/mod.rs` | `save_layout` |
| `crates/seyal-core/src/session.rs` | `spawn` |
| `crates/seyal-core/src/session/interest.rs` | `WATCHED_GAP` |
| `crates/seyal-core/src/pty.rs` | `adopt` |
| `crates/seyal-core/src/persistence/persist.rs` | `write` |
| `crates/seyal-core/src/server.rs` | `serve_listener` |
| `crates/seyal-core/src/server.rs` | `migrate_legacy` |
| `crates/seyal-protocol/src/screen_sync.rs` | `Mirror` |
| `crates/seyal-client/src/screen_client.rs` | `ScreenFollower` |
| `crates/seyal-core/src/screen_sync.rs` | `ScreenSync` |
| `crates/seyal-core/src/daemon.rs` | `run` |
| `crates/seyal-core/src/agent.rs` | `Agent` |
| `crates/seyal-core/src/activity.rs` | `handles` |

## 4. Target roles and current mapping

Target (conceptual, no migration required): **protocol** (wire contract and shared screen types) <- **terminal** (PTY + VT session) and **client** (GUI, CLI, MCP) <- both depend on protocol only; **core** (runtime, state, actions, agents) depends on protocol and terminal. Client never depends on core or terminal.

| Role | Current location |
| --- | --- |
| protocol | `seyal-protocol` (frames, errors, negotiation, events; `proto.rs` re-exports it), `screen` (Screen, Cell, Key types) and `screen_sync` (row codec, `Mirror`) in `seyal-protocol`; `engine::api` re-exports `screen`; in core `schema.rs`, `api_schema.rs` |
| terminal | `engine/` (VT: only `engine/vt` names libghostty-vt), `pty.rs`, `childenv.rs`, `session.rs`, `shell_integ.rs` |
| client | all of `seyal-term`; `seyal-client` (`Client`, `Calls`, `EventSubscription`, socket discovery; `client.rs`, `socket.rs` re-export it); also `screen_client` (`ScreenFollower`), `lru` and `sync` there; in core: `embedded.rs` (adapter implementing `Calls`), `seyalctl.rs`, `agent_cli.rs`, `work_cli.rs`, `mcp*.rs`, `bin/*` |
| core | `runtime/`, `layout/`, `settings`, `work*`, `jobs`, `agent*`, `agents/`, `activity`, `access`, `requests`, `approvals`, `plugins`, `hooks`, `integrations`, `events/`, `persistence/`, `workspace/`, `terminal/`, `security/`, `remote*`, `vcs*`, `server.rs`, `daemon.rs`, `standalone.rs` |

Deviation today: `server.rs` mixes the socket server with the connection gate (service role); `screen_sync.rs` in core is now the service half only (`ScreenSync`, `Tracker`, the `screen.sync` action), the wire codec and `Mirror` are in `seyal-protocol`.

## 5. Decision: `seyal-exec` stays a module

A fifth crate needs evidence that PTY/OS unsafe lifecycle code cannot be isolated and tested as a module. Observed instead: PTY and child lifecycle sit behind `pty.rs` (5 `unsafe` blocks, all in `pty.rs` adapters for `ioctl`, `tcgetpgrp`, `kill`; public surface `spawn`, `adopt`, `Pty`, `login_shell`); `session.rs` has no `unsafe` and uses only that surface; `pty.rs` depends on `childenv.rs` alone; `portable_pty` is named only in `pty.rs` and `childenv.rs` (now checked by the script); session tests spawn real PTYs in-module (`session::tests`). No isolation failure was found, so no crate and no speculative rule. Open: other child spawn and signal sites (`jobs.rs`, `work/tools.rs`, `vcs/worktree.rs`) are separate small leaf calls, not one lifecycle owner; revisit only if a concrete failure appears.

## 6. Dependency-direction rules and enforcement

| Rule | Enforced by |
| --- | --- |
| Core depends on no sibling but `seyal-protocol`, `seyal-client` and `seyal-browser`; never names `seyal-term`, GUI or GPU crates | `scripts/check-independence.sh` (manifest, `cargo tree`), `scripts/check-boundaries.py` (source) |
| `seyal-term` reaches `seyal-core` only through exact allowlisted paths (`runtime::Runtime`, `server::serve`, `session::Session`, `daemon::run`, `seyalctl::run`, `integrations::...`; embedded adapter, gated by feature `embedded`), never a whole module or a glob; the client slice comes from `seyal-client` and `seyal-protocol` | `scripts/check-boundaries.py` (exact-path allowlist in `EMBEDDED`, stale or bare-module entries and globs fail; a new module such as `state_ext`, or the old `client`/`proto`/`engine::api`/`screen_client` paths, fail) |
| `seyal-browser` depends on no Seyal crate and names none; its direct dependencies are exactly `libc`, `rustix` and `serde_json` | `scripts/check-boundaries.py` (self-test failure cases), `scripts/check-independence.sh` (builds and tests alone) |
| `seyal-client` depends on `seyal-protocol` only and never names core or term | `scripts/check-boundaries.py` (self-test failure cases), `scripts/check-independence.sh` (direct deps allowlisted, builds and tests alone) |
| `seyal-protocol` depends on no Seyal crate and names no transport (sockets, network) or authority type (callers, scopes) | `scripts/check-boundaries.py` (with a self-test failure case), `scripts/check-independence.sh` (builds and tests it alone) |
| VT library only in `engine/vt`; PTY library only in `pty.rs`, `childenv.rs` | `scripts/check-boundaries.py` |
| Service-only `seyal-term` has no `seyal-core` and no runtime dependencies | `scripts/check-independence.sh` (`cargo tree --no-default-features` must list no `seyal-core`, libghostty-vt or portable-pty; its Seyal packages are exactly `seyal-client` and `seyal-protocol`) and the compile check `cargo check -p seyal-term --no-default-features` |
| Entry points above exist | `scripts/check-boundaries.py` |

`make check` runs all of them. Adding a Core module to the allowed list is a reviewed change to the script and this document, with a reason.

## 7. Wire contract (F06)

```
seyal-protocol  frames, Request/Response/Event, ErrorBody + codes, Hello negotiation, EventPoll + Cursor (no transport, no authority)
      ^   ^
      |   +-- seyal-core: server.rs (socket, gate, scopes), Runtime::call (embedded adapter), events window, client.rs
      +------ seyal-client (Client, Calls, ScreenFollower) <- seyal-term (default build also links seyal-core)
```

- **Framing:** u32 big-endian length, JSON body; the limit is per class, not one number: 64 KiB control, 512 KiB metadata, 4 MiB screen (F10, [limits](limits.md)), applied identically by sender and receiver. Oversized headers allocate nothing; truncated, malformed or ill-shaped frames are `FrameError`s with a stable code (`too_large`, `invalid_params`). The daemon answers once with id 0 and closes.
- **Version selection is the service's.** A client sends `core.hello {protocol, min_protocol?, require?}`; the service picks the highest common major or fails with `incompatible_protocol` / `missing_feature`, and closes the connection on an incompatible major. The client checks the selection against its own range (`HelloReply::selected_for`). Without hello, a connection is the current major. Every shipped client sends it once, as the first request on each connection: the window, `seyalctl`, `seyal-mcp` and `seyald --stop/--reload/--status` (`seyal_core::client::connect_negotiated`). An incompatible service is refused with a plain message naming the side to upgrade (`incompatible_protocol`: newer service, upgrade the client; older, upgrade `seyald`; `missing_feature`), `seyalctl` exits **6** (`0` ok, `1` action error, `2` usage, `3` daemon unreachable, `4` denied, `5` not found, `6` incompatible service; stable), and `seyal-mcp` returns the message as the tool error. A service too old to know `core.hello` is used as the implicit current major. The hook entry points (`seyalctl agent hook`, `agent report`, `agent subagent`) do not negotiate: they must never delay an agent, keep their existing 2 s hook deadline, and fail open as before. A minor (additive) change adds optional fields, methods, event kinds or features; readers ignore unknown fields in envelopes, results and events, and a client that needs an addition lists it in `require`. Request *params* stay strict: an unknown parameter is `invalid_params` at both boundaries, including for the actions that declare no parameters (`{}`: until F19 those accepted and ignored anything, so a misspelt filter on `task.reap` or `artifact.prune` silently ran unfiltered). Ambient keys (`client`, `token`, `origin`, ...) are not parameters.
- **Events:** sequence numbers are per service boot. A consumer keeps a `Cursor {last, boot}` (serializable) and polls `events.poll {after, boot}`. The service replays exactly the events after `after`, or answers an explicit gap (`restarted`, `ahead`, `evicted`) with no events and a resync hint. The cursor drops duplicates, flags holes in unfiltered streams, and refuses any result that would move it backwards without a gap.
- **Both boundaries, one contract:** `Runtime::call` (embedded) and the daemon run the same action and the same parameter check (`events.poll` now validates like every action). One difference remains by design: embedded `events.poll` returns the bare list, the daemon the `EventPoll` object; `EventPoll::from_wire` reads both. `crates/seyal-core/tests/contract_consistency.rs` runs the checked-in corpus (`crates/seyal-protocol/tests/fixtures`) against both. **Request limits hold at both, in one order:** the daemon reads a request under `CONTROL_FRAME_BYTES` and `MAX_JSON_DEPTH`. Before a request leaves the caller, the socket client and the embedded entry points (`Embedded`, `Runtime::call_within_class`, the window's local backend) run the same `seyal_protocol::screen_request`, in the order the daemon applies its checks: a body over the control frame (`CONTROL_FRAME_BYTES`) is `ClientError::Frame(TooLarge)` (`too_large` from `call_within_class`), then nesting too deep is `invalid_params` (`bad frame: ...`, the daemon's own refusal), then one user-input message over `INPUT_MESSAGE_BYTES` is `too_large` with the `bulk.transfer` hint. Nothing refused is sent or run, so the connection keeps serving. `check_request` measures the frame with the widest id (`u32::MAX`), so a raw peer numbering from 1 may send up to 9 bytes more than a typed caller. What stays socket-only is byte framing (bad length headers, truncated or non-JSON bodies, stalls): the embedded adapter receives a value, not bytes. Corpus: `bad_requests.json`, run at both boundaries by `typed_client_consistency`, against the frame reader by `seyal-protocol`'s `contract` test, and as raw bytes against a live daemon by `request_parity` (the typed client never sends these, so only the raw test shows the daemon refuses them the same way).
- **Typed client (step 2):** `seyal_client::Calls` is the one typed surface (`info`, `hello`, `events_poll`, `call_typed`, and `call_checked` as the escape hatch for actions or fields newer than the build); `Client` (socket) and `seyal_core::embedded::Embedded` (in-process) both implement it, and `events_poll` hides the bare-list/object difference. `ClientError` separates link, frame, malformed, service (stable code via `kind()`), negotiation and refused-cursor failures. `EventSubscription` owns a `Cursor`, negotiates on every (re)connect, and resumes from the acknowledged sequence; a failed negotiation is never polled. The typed suite is `crates/seyal-core/tests/typed_client_consistency.rs`; scripted-service tests are `crates/seyal-client/tests/client.rs`.
- **Migration notes:** `seyal_core::proto` and `events::poll::{Cursor, Applied}` remain as re-exports so current CLI/UI callers compile unchanged; new code imports `seyal_protocol`. `seyal_core::client` and `socket` re-export `seyal-client`; `Client::call`/`call_checked` keep working without importing `Calls`. `seyal-term` no longer names `seyal_core::{proto, client, socket, engine::api, screen_client, lru}`; the screen types, `screen_sync` codec/`Mirror`, `screen_client`, `lru` and `sync` moved (core keeps re-exports, the service half of `screen_sync`).

Independent F19 review: findings and dispositions in [review/f19-architecture.md](review/f19-architecture.md).
