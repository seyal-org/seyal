# Fuzz and soak (F17)

Deterministic, bounded, local. No hosted service, no nightly toolchain, no new dependency: `cargo-fuzz` is not installed and needs nightly, and `proptest` is not in `Cargo.lock`, so the generator is a 30-line seeded xorshift (`crates/seyal-core/tests/fuzz_support/mod.rs`). A finite campaign finds bugs; it does not show their absence.

## Fuzz targets

Run by `make test` (a few hundred cases each, about 10 s in total, same cases every run). `make fuzz` runs the same binaries with more cases. Every target replays its checked-in corpus first, then generates cases.

| Subsystem | Binary / target | Invariants asserted |
|---|---|---|
| Protocol frames (`seyal-protocol` decoder) | `fuzz_protocol` / `protocol_frame`, `protocol_prefix`, `protocol_nesting` | random, mutated, truncated, lying-header, oversized, deeply nested frames and split reads: typed `FrameError`, no panic; an oversize header allocates nothing (largest single allocation measured with a counting allocator); allocation follows bytes that arrived; a refused gate allocates nothing; split reads equal one read; decoded frames re-encode |
| Event cursor, `events.poll` results | `protocol_cursor`, `protocol_poll_value`; `fuzz_runtime` / `runtime_events` | model service with duplicates, reordering, drops, restarts: never rewinds without a gap, never delivers twice, a refused result changes nothing; the real runtime with bursts past the 4096-event window, saved cursors and hostile poll parameters: every event once and in order, or a gap |
| Screen frames, images, base64, `core.hello` | `protocol_screen_frame`, `protocol_base64`, `protocol_hello` | refused frame leaves the mirror unchanged; lying image sizes refused; negotiation takes any value |
| VT / terminal input | `fuzz_terminal` / `terminal_stream` | random bytes (`scripts/fuzz.sh` links a terminal engine built with Zig safety checks, `ReleaseSafe`, and the test asserts that mode from the engine itself; set `SEYAL_ENGINE_OPTIMIZE` to `Debug` or `ReleaseFast` instead if needed), also text-presentation selectors at the margin with grapheme clustering on, placements with every size key up to `u32::MAX`, OSC 52/66/72/99/5522/7501 of many MiB with no terminator, chunked image loads past 64 MiB; CSI/OSC/DCS/APC fragments, huge and thousands of parameters, invalid UTF-8, kitty graphics with absurd sizes, cancelled halfway or with animation actions, in arbitrary read splits with resizes, scrolls, searches, pastes between: no panic, screen matches its size, cursor in range, scroll offset within history, title bounded, clipboard queue and replies bounded; resident memory growth under 768 MiB for the whole run |
| Clipboard / OSC 52 | `terminal_osc52` | a valid write arrives byte-exact; invalid base64, queries (`?`), over-1-MiB writes and wrong targets queue nothing |
| Persistence loaders | `fuzz_stores` / `store_file`, `store_spool` | layout/state file, `store_schema` envelope (raw and typed) and the job spool, fed corrupt, truncated (every prefix), newer-schema, 64 MiB+1 and hostile-number files: no panic, quarantine is an exact move, a frozen store's file is untouched, the original bytes always survive (in place or as a byte-identical copy) |
| Secret masking | `fuzz_text` / `text_mask`, `text_redact` | the masked output equals a naive reference masker's (every occurrence of every secret, overlaps included, any ASCII case, Unicode text: nothing left of a secret, nothing else touched), masking is idempotent, credential shapes and `syt_` tokens are masked, hostile 1 MiB inputs finish (a 60 s hang detector, not a speed assertion) |
| Agent manifests, profiles and hook payloads | `fuzz_agents` / `agents-manifest`, `agents-profile`, `agents-hook` | a mutated manifest (JSON) or profile (TOML) is an error or loads and validates; a hook payload maps to a state or to nothing; none panics. The transcript parser has no public entry and is not covered |
| Browser protocol reader | `fuzz_browser` / `browser` | the real `seyal_browser::cdp::Cdp` on an OS pipe fed valid, mutated, invalid-UTF-8, deeply nested, huge-id, unknown-id and unterminated frames in any read split (also a stream cut at every offset): replies and events delivered equal a reference reader's, the reader thread ends and the connection reports closed, every waiting call fails `Closed` (never a timeout), a 31 MiB message is read, one past the 32 MiB cap ends the connection, and a terminator-free flood stops at the cap with resident memory under 128 MiB |
| Path confinement | `fuzz_paths` / `paths` | `..`, links to outside and inside, loops, hard links, Unicode, 5000-byte names, absolute paths, NUL: opens land inside the root or fail typed; nothing outside is read, created, truncated or changed |
| Bulk transfer ordering | `fuzz_runtime` / `runtime_bulk` | random begin/chunk/end/cancel against a model: only the next sequence is accepted, repeat is `duplicate_chunk`, gap `missing_chunk`, overrun discards, at most four open, none left after cancel |
| Service socket | `runtime_wire`, `runtime_params` | garbage, mutated and truncated frames, lying headers, depth 100,000: the service answers or closes inside the deadline and keeps serving; hostile parameters get typed answers |
| Layout tree | `runtime_layout` | random split/new/close/swap/zoom/resize/focus (invalid targets included): ids unique, every rectangle inside its tab, errors typed |

## Seeds, replay, regressions

Every target prints `fuzz <target>: seed=0x... iters=N`. Under `make test` the line is captured: it shows on a failure or with `--nocapture` (`make fuzz` always shows it). The default seed is fixed; each case derives its own seed from it, so case 7 is the same case in every run.

- Environment: `FUZZ_SEED` (decimal or `0x`), `FUZZ_SCALE` (multiplies the per-commit case counts), `FUZZ_ITERS` (absolute count per target), `FUZZ_CASE` (run exactly one case), `FUZZ_SAVE` (where failing inputs are written).
- A failure panics with `FUZZ FAILURE target=.. seed=.. iter=.. case=0x..`, the saved input file and the replay command. One command replays it:
  `FUZZ_CASE=0x<case> cargo test --release --locked -p seyal-core --test fuzz_<binary> -- --nocapture` (or `FUZZ_CASE=0x<case> scripts/fuzz.sh fuzz_<binary>`).
- Regressions: copy the saved input into `crates/seyal-core/tests/fixtures/fuzz/<target>/` (small; keep it under a few KB, text where possible; build big inputs such as depth-1,000,000 nesting in the test instead). Each target replays that directory first through the same check as a generated case. `paths` fixtures may use `$ROOT` and `$OUT` for the test tree. Real defects get their own named test as well (`a_job_finished_at_the_end_of_time_...`).
- Assertions never depend on wall-clock time. Waits are polls on observable state with a deadline; the two timing-shaped checks (`finishes` in `fuzz_text`, socket reads) are hang detectors with budgets far above any correct run.

## Longer campaigns (not per-commit)

`make fuzz` defaults to `FUZZ_SCALE=40` with overflow checks enabled and can take minutes. The last example runs a single test binary with an absolute case count.

```sh
make fuzz
FUZZ_SEED=0x1234 FUZZ_SCALE=400 make fuzz
FUZZ_ITERS=200000 scripts/fuzz.sh fuzz_protocol
```

`scripts/fuzz.sh` turns on `overflow-checks` for the release build, so arithmetic that silently wraps in a release binary (the job spool expiry bug) is found. Run campaigns before a release and after changes to a decoder, loader or the VT path; nothing runs unbounded in the required path.

## Soak

`make soak-smoke` (about 65 s, used by CI) and `make soak` (about 45 minutes) run `scripts/soak.sh`:

1. **Scenarios** (`crates/seyal-core/examples/soak_load.rs`, one run per scenario against one private `seyald`): session churn (create/close, resize through 1x1 to 200x60, send input), client connect/disconnect and reconnect storms (8 clients at once: half frames, unread replies, abandoned long polls), event subscription churn (a producer, two consumers checking their cursor, three that ask and never read), job spool growth and compaction (3 MB of output per job against a 2 MiB file cap), agent hook storms (`pane.subagent` start/stop with unique ids, activity reads), bulk transfers (finished, pasted, cancelled, abandoned by a dropped connection), and a restart round (six SIGTERM and start cycles on the state the service left: panes, sessions and the job come back, descriptors and threads do not accumulate, state files do not pile up). Each does a fixed amount of work (not a fixed time), twice: a warm-up round, then a measured round. The script reads RSS, open descriptors, threads and disk (runtime + state dirs) before the measured round, samples peaks every 0.5 s during it, reads them again after the service settles, prints all of it, and fails on growth over budget. A leak repeats every round; one-off warm-up growth is not charged.
2. **Pane cycles** (full run only, about 20 minutes; alone with `SOAK_PHASES=panes scripts/soak.sh`): the workload of #390. 1,100 times (`SOAK_CYCLES`), nine panes that each print 3,000 lines are opened, sized and mirrored by one connected client, then closed. Fails when resident memory over the last half grows by more than 0.5 KB per closed pane (`PANE_SLOPE_KB`), or when a session, pane, tab, descriptor or thread is left over. `SOAK_PANES_OUT` keeps the samples.
3. **Flood leak soak** (full run only; `SOAK_PHASES=flood` in smoke): the earlier 10-minute run of flooding and idle panes with a least-squares slope check on RSS, FDs and threads.

Sizes print in KB. Every quantity over budget is named in the verdict. Interrupt (SIGINT, 130) and SIGTERM (143) end the run with that status and clean up once. The script always runs the (no-op when current) build and honours `CARGO_TARGET_DIR`.

Failures keep the service log and every sample in `target/soak-artifacts/` (`SOAK_ARTIFACTS`).

### Budgets

Measured round, per scenario. Observed: five smoke runs (scale 1, 55-63 s each) on an Apple M5 Pro, macOS 27.2, 15 cores at load average 18 to 24 (other agents' builds and tests were running), maximum over the runs and scenarios, and the one full run (scale 10).

| Quantity | Budget | Observed max, smoke x5 | Observed, full x1 | Why this number |
|---|---|---|---|---|
| RSS after the round, over before | +24 MB | +3 MB | +11 MB (event churn) | a leak of a few KB per session or client over the round's hundreds of operations stays below; 8x margin on smoke |
| RSS peak during the round, over before | +64 MB | +6 MB | +33 MB | transient buffers (event batches, job output) |
| Open descriptors, after over before | +8 | +2 | +2 | a leak of one descriptor per 20 sessions or connections is caught (scale 1: about 60 sessions and 1200 connections per round; `ops` in the summary counts calls); +2 is a connection still closing when read |
| Threads, after over before | +8 | +1 | 0 | same |
| Disk (runtime + state), peak | 72 MB | 17 MB | 15 MB | the job spool is capped at 64 MiB by design (`MAX_TOTAL`); the rest is layout and state |
| Refused calls (`busy`, `too_large`) | at most 5% of calls | 0 | 0 | a service that answers `busy` to everything must not pass |
| Leftovers | none | none | none | no bulk transfer open after the scenario; `soak_load` exits 1 on an unexpected failure |

Smoke variance (five runs, per scenario, RSS delta MB): session churn +0..+2, client churn -2..0, event churn -4..+1, job spool -7..+3, hook storm -1..0, bulk 0..+1. Descriptors and threads moved by at most 2 and returned. The flood phase of the full run: 47 samples over 750 s, RSS slope -0.04 MB/min (limit 2), FD +0.11/min (limit 0.2), threads 0.00/min (limit 0.2).

`SOAK_SCALE` (default 10 for `make soak`) multiplies the work; budgets stay the same, so a full run is a stricter test of the same limits. Override a budget for investigation with `BUDGET_RSS_MB`, `BUDGET_RSS_PEAK_MB`, `BUDGET_FDS`, `BUDGET_THREADS`, `BUDGET_DISK_MB`.

Sessions closed through `pane.close` keep their session for ten seconds (the undo window), so the `hook-storm` and other drivers close sessions directly; a closed pane's descriptors are not a leak.

## Linux soak (aarch64 Ubuntu 24.04 VM, scale 10)

First native run: the flood phase passed (RSS slope +0.4 MB/min, FDs and threads flat) and so did session churn, hook storm, bulk and restart. Three scenarios exceeded the macOS-calibrated budgets:

- **client-churn**: in the first run (host at load 90) 152 of 80,000 calls failed with Broken pipe. At the connection cap the service writes `busy` and closes; the client's write could hit EPIPE first (macOS: EINVAL on the socket option) and lose the queued reply. The client now reads that reply and returns the typed `busy` (test `a_busy_refusal_queued_before_the_close_is_the_error_not_a_broken_pipe`), which the soak counts as a refusal. Why some full runs had thousands of `busy` answers: the connection gauge never got near its cap (at most 41 to 58 of 128 open; refusals by the connection cap 0) and abandoned waits were released within 0.1 s (probe: 40 abandoned long polls, unread replies and half frames each left the service in under 0.1 s). What reached its cap was the in-flight limit (32): an abandoned request is still run by the service, and the driver sent abandoned `actions.list` and long-poll requests faster than the service finished them, so they piled up. The driver now holds abandoned requests back while the service reports 16 or more in flight (`core.health`, sampled every 20 ms; the scenario prints the peaks). Five runs of session-churn plus client-churn: refused busy 0 in all five, 4 within every budget, one with +44 MB RSS (first run after a build; not repeated). A full `make soak` (scale 10): all scenarios and the flood phase within budget, 2374 of 80,000 busy (3%).
- **event-churn RSS** (+31 MB, peak +74 MB): glibc per-thread arenas (about 425 threads from abandoned long polls, #89). With `MALLOC_ARENA_MAX=2`: +13 MB, peak +28 MB, same thread count. Not a leak (the flood slopes are flat). `soak.sh` sets it on Linux; `seyald` itself does not.
- **job-spool disk** (peak 73 to 106 MB over runs, baseline 20 KB after): each finished job keeps its 3 MB log for `retain_secs` (1 s, swept every 100 ms), so the peak is the job rate times that. The Linux VM finished jobs fast enough to hold 25 to 35 logs; the driver now paces itself (60 ms per job, at most about 17 logs, 52 MB) and the 72 MB budget stands. The 64 MiB spool cap applies when the spool is loaded; live retention is time-based.

## Memory per closed pane (#390)

Nine panes of 3,000 lines per cycle on x86_64 Linux (4 cores, 15 GB, glibc), private state, the same driver against both services. Slope: least squares over the last half of the run, KB per closed pane. Live heap is glibc's count of allocated bytes, read with every pane closed.

| Service | Cycles | Allocator setting | Resident memory, first sample to last | Resident slope | Live heap slope |
|---|---|---|---|---|---|
| `e1e82c0a`, where #390 was measured | 1,100 | default | 74 to 107 MB | +1.28 | |
| `e1e82c0a`, every pane closed at each reading | 1,200 | default, trimmed every 50 cycles | 33 to 81 MB | +4.67 | +0.075 |
| `76ad62f` | 2,200 | default | 74 to 89 MB | +0.08 | |
| `76ad62f` | 1,100 | `MALLOC_ARENA_MAX=2` (`soak.sh`) | 75 to 86 MB | -0.30 | |
| `76ad62f`, every pane closed at each reading | 1,200 | default, trimmed every 50 cycles | 47 to 63 MB (24 MB after each trim, flat from cycle 150) | +0.57 | +0.014 |

The growth reproduces on the reported revision and not on the current one. In the old service it sat in the allocator's arenas, not in live allocations; which change since then removed it was not bisected.

The event log (4,096 entries) and the allocator fill up during the first few hundred cycles, so a short run reads as growth: use at least 600 cycles.

Not run on macOS, where #390 was measured, and no window was attached: the driver sizes and mirrors every pane over the service socket instead. To check there: `SOAK_PHASES=panes SOAK_PANES_OUT=/tmp/panes.csv scripts/soak.sh`.

## Known gaps and findings

- Real defect fixed: `job_spool::load` computed `finished_ms + retain_secs * 1000` unchecked, so a spool file whose end time is near the end of the 64-bit range wrapped and the job was deleted as expired (a panic with overflow checks). Test: `a_job_finished_at_the_end_of_time_is_kept_not_expired_by_overflow` (failed before, passes after).
- Fixed (#90): `mask_literals` now also matches the full lowercase form of a secret (`\u{130}`). The reference masker in `fuzz_text` found a second gap, also fixed: overlapping occurrences of one secret (`abab` in `ababab`) left a fragment because the matcher skipped overlapping matches.
- Fixed, same class as the expiry bug: counters read from a spool file are not trusted (`j<u64::MAX>` restored id wrapped the next job id onto a restored job; huge `dropped`/`seq` overflowed). Test `huge_numbers_in_a_spool_file_do_not_overflow_the_job_counters`.
- Fixed in F10 (#89; see [limits](limits.md); found by the `client-churn` scenario): a client that disconnects while its `events.poll` waits keeps a service thread and descriptor until the poll timeout, and a cursor ahead of the service waits the whole timeout before the gap is reported. Bounded by the 96-slot waiting pool; at scale 10 the daemon sits at about 100 threads for the run. The scenario's before/after deltas stay flat because the pile is steady, so the finding is recorded here, not gated.
- Unmet scope, stated plainly: repeated schema migrations are not soaked (the restart round re-reads the layout file each start, but no older-schema file is migrated repeatedly; migration is covered once per fuzz case); pane/session restart is covered by the restart round, not by killing individual shells; a resize-while-flooding soak is not done (resize runs on idle shells).
- Not covered: graphics rendering in `seyal-term` (no GPU here), sixel (not supported by the engine), the plugin loader beyond the agent hook calls, remote hosts, and migrations other than the layout file and the `store_schema` envelope with a synthetic migration. Linux was not available for this PR; the scripts use `/proc` there (`soak.sh`, unchanged logic) and are unverified on Linux.
