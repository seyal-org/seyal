# Rust standards

Short rules, enforced by `make check` where a tool can enforce them. Tool-neutral: any editor, shell or agent may follow them. Part of [engineering checks](engineering.md).

## Lints and formatting

- `cargo fmt --check` and `cargo clippy --workspace --all-targets -D warnings` run in `make check`. Fix a warning or narrow it with `#[allow(lint, reason = "...")]` on the item; every allow carries a `reason`. Crate-level allows are limited to three documented cases, each with a reason: `dead_code` in `crates/seyal-term/src/main.rs` for the service-only build (`--no-default-features`; snapshot and bench code is used only by embedded modes), `dead_code` in `crates/seyal-term/src/perf.rs` (staged profiler hooks; remove once wired) and `dead_code` in each `tests/common/mod.rs` (each test binary uses a subset of the helpers).
- Policy lives in the root `[workspace.lints]`; each crate adopts it with `[lints] workspace = true`. `scripts/check-independence.sh` inlines the table so a crate copied out still builds. Today: `unsafe_op_in_unsafe_fn = deny`, `clippy::undocumented_unsafe_blocks = deny`.
- Shipped code (`--lib --bins`) also denies `unreachable_pub`, and each crate root denies `clippy::unwrap_used` and `clippy::expect_used` outside `cfg(test)`.

## Unsafe

Unsafe is for OS FFI only, and only where no safe wrapper (`rustix`, `nix`, std) covers the call. Every `unsafe` block carries a `// SAFETY:` comment directly above it that names the invariant (valid fd, buffer length, no preconditions, ...); clippy fails the build otherwise. Keep blocks to one call where possible. In `src` there is no `unsafe fn`, `extern` block or (outside that one marker) `unsafe impl`; adding one needs the invariant in its doc comment and a review note. Tests have these non-block forms: `unsafe extern "C"` in `crates/seyal-core/tests/final.rs`, `unsafe(link_section)` statics in each `tests/common/mod.rs` (a test-binary constructor), and in `crates/seyal-core/tests/fuzz_protocol.rs` an `unsafe impl GlobalAlloc` with three `unsafe fn` (a counting allocator that forwards to the system one).

The numbers also live in `scripts/standards-baseline.txt`; raising one needs a new `growth-approved: <reason>` line in that file in the same change (the check compares with `origin/foundation/engineering`), so a count cannot grow by editing this document alone.

Inventory (checked by `scripts/check-standards-counts.py` in `make check`): 23 blocks in shipped code of `crates/seyal-*/src` <!-- count:unsafe-blocks=23 -->, all documented; everything else goes through safe wrappers (`rustix` for uid, signals, `flock`, `openat`/`statat`, PTY size and descriptor passing; `nix` for peer credentials, `kqueue`, `sysconf`, `getrusage` and `setsid`). The remaining blocks have no safe equivalent: `Command::pre_exec` placing the agent browser's DevTools pipe on descriptors 3 and 4 with `fcntl`/`dup2` (`crates/seyal-browser/src/launch.rs`), `BorrowedFd::borrow_raw` on the raw PTY master descriptors that `portable-pty` exposes, for descriptor passing in a live handoff (`persistence/live.rs`), macOS `proc_pidinfo` and `proc_pidpath` (`platform/process.rs`), and `signal(SIGHUP, SIG_IGN)` at service start (`crates/seyal-term/src/service.rs`). The other 18 are the opt-in `seyal-latency-bench` helper (cargo feature `latency-bench`, macOS only, `crates/seyal-term/src/latency_bench/mac/`): ScreenCaptureKit, CGEvent, CoreVideo pixel locking, an AppKit window and the Accessibility prompt of its `request` command, which objc2 exposes only as unsafe calls. Its `define_class!` frame sink needs two `unsafe impl` protocol conformances, allowed only by the `+impl:FrameSink` marker in `scripts/unsafe-allowlist.txt` (exactly `unsafe impl <Protocol> for FrameSink` in that one file; never `Send` or `Sync`). A further 55 blocks in `tests/` <!-- count:unsafe-in-tests=55 --> change the process environment, read the uid or signal a pid; they carry the same comments. List the shipped ones per file with `python3 -I scripts/check-standards-counts.py --list` (a plain grep over `src` also counts test modules).

## Panics: `unwrap()` and `expect()`

Not on fallible runtime paths: return a typed error. Allowed where an invariant holds and a panic is the intended consequence, with a one-line `reason` on an item-level allow (today: `themes.rs` and `redact.rs`, both compile a literal pattern). Tests and construction-time invariants may use them. A poisoned lock is recovered (`LockExt`), never unwrapped.

## Errors, naming, API

Errors are explicit values: `ErrorBody { code, message }` at the protocol edge and a typed error (or `anyhow` in `seyal-core`) elsewhere. New code must not add `Result<_, String>`. Debt: 153 named functions return `Result<_, String>` (or `std::string::String`, or a local alias `type R<T> = Result<T, String>`) in shipped code <!-- count:result-string=153 -->. Closures, `dyn Fn` types, comments, test-only files and `#[cfg(test)]` items are not counted. `scripts/check-standards-counts.py` measures it and fails on growth and on a stale number (for example `mcp_tools.rs` `call_curated`, `gpu.rs` `new`; `seyal-term` has no `anyhow`); convert them when touched, not in bulk. Messages say what failed and which input, never a secret. Names are full words; a function name says what it returns or does. A `pub` item needs a caller in another crate. Everything else is private or `pub(crate)`; `unreachable_pub` enforces this for shipped code. Unit tests sit in the module (`#[cfg(test)]`); integration tests live in `tests/`, use `mod common;`, and run against private state.

## Secrets in diagnostics

Do not log or format secret values. A type that holds a secret does not derive `Debug` (for example `Per.token`) or stores only a hash (`token::Grant`). Errors name the failure, not the presented credential. Representative evidence: `security::token::tests::secret_never_reaches_debug_or_errors` covers that a verify error never echoes the presented secret and that a grant (hash only) never contains it; the `Per.token` no-`Debug` rule is by review, not by test. Text captured from terminals is masked best-effort by `redact`, which is not a guarantee.

## Hot paths and queues

Hot paths: the PTY reader and engine thread (`session.rs`), the frame loop and event loop (`seyal-term`). Do not block them on I/O, locks held across I/O, or unbounded work. Any unbounded queue or blocking call on them needs a specific rationale beside the code. Audit (F04 baseline):

| Site | Verdict |
| --- | --- |
| `session.rs` output `sync_channel(OUTPUT_QUEUE = 32)` | Bounded; the PTY reader blocks when the engine lags, which is the intended back-pressure. |
| `session.rs` reply channels (`Msg::Copy`, `Hyperlink`, `History`, ...), `snapshot.rs`, `gpu/frame.rs` readback, `pool::run_timeout` | One reply per request (at most one message), so bounded by construction. |
| `screen_client.rs` image-fetch `mpsc::channel` | Requests are de-duplicated by `images.inflight`, so depth is at most the number of distinct visible images. |
| `work/tools.rs` MCP stdout reader `mpsc::channel` | Unbounded depth, bounded bytes: the reader is `take(OUT_CAP * 4)`. |
| `events/sched.rs`, `events/script.rs`, `pool.rs` submit | Reply channels of one message. The pool queue itself is capped (`MAX_QUEUED = 32`, error `busy`). |
| `VecDeque`s (`jobs`, `job_spool`, `agents` mail and queue, `plugins/directory` logs, `paste` ring, `faults`, `conn`, `undo_closed`, `notify`, `alerts`, session status) | Each trims or refuses at a named constant (`MAX_*`, `MAILBOX_CAP`, `QUEUE_CAP`, `LOG_KEEP`, ...). |
| `seyal-term` `EventLoopProxy::send_event(SessionOutput)` | The winit proxy queue cannot be bounded, so producers are: a `wake::Gate` lets at most one `SessionOutput` wait in it, and the handler re-reads current screen state (F10; `crates/seyal-term/src/wake.rs`, unit tests). Wakes are also rate-limited to one per session per `PUBLISH_GAP` (8 ms). |
| `crates/seyal-term/src/app/events.rs` runtime-event poller (`send_event(RuntimeEvents(batch))`) | At most one batch outstanding: the poller waits for the window to take the last one before polling again. Events meanwhile stay in the service's bounded history (4096). If the window stalls past it, `backend::normalize_poll` turns the service's gap (or a hole in an embedded list) into one `events.gap` event, moves the position to the service's last sequence (so the poller cannot spin on an evicted position) and the window reloads its state. Each batch is at most 128 events and 256 KiB (F10). |
| Open: request/reply calls into the engine thread (`session.rs` `click_move`, `hyperlink_at`, `Copy`, `History`, ...) | They block on `rx.recv()` with no timeout; if the engine thread hangs, the caller hangs. Checked: no `seyal-term` source names these session actions directly, and actions started by `launch_action` run on a spawned thread when an event-loop proxy exists. Other UI-thread `self.call(...)` paths were not traced exhaustively, so UI-thread reach stays unverified. Follow-up: `recv_timeout` (left to F07, which owns session lifecycle; see [limits](limits.md)). |
| `seyal-term` `std::thread::sleep` in `backend.rs`, `notify.rs`, `launch.rs` | Background poll or reconnect threads, not the UI thread. `launch.rs` waits up to 3 s once at start-up. |
| `pollster::block_on(WindowGpu::new)` in `app/events.rs` | One-time GPU initialisation on window creation. |
| Open: `writer.write_all` to the PTY on the engine thread (`session.rs`) | Replies and click-move keys are small, but a child that never reads its input can fill the PTY buffer and stall the engine thread. Unmeasured; follow-up if observed. |

## Structural debt

File length guides review, it does not mandate splits. Over 500 lines: review whether the file is cohesive. Over 1000: justify the structure in the PR. Over 1500: ratchet; `scripts/check-file-size.sh` fails unless `scripts/file-size-allowlist.txt` caps the file with a justification, and a capped file may not grow. `scripts/file-size-baseline.txt` records every file over 500 lines (F04 baseline: 4 over 1500, 20 over 1000, 81 over 500); the script prints a note for any file over 500 lines that is new or grew past its baseline. Only the 1500 limit fails. Lower a number or delete a line when a file shrinks.

## Review and evidence

One independent review of the final head commit before merge; a review of an earlier head does not count. Delegated agents may merge their own Foundation child PRs into `foundation/engineering` after local validation and that review. A human decides the final #27 merge. Scale evidence to risk: a focused test for a behaviour change, platform evidence for platform-sensitive code, safety reasoning for unsafe changes. No design document is needed for an ordinary small change; use a short inline rationale or linked evidence.
