# Core performance budgets (SEC-012, SEC-013 core part)

Test: `crates/seyal-core/tests/bench_core.rs` (real `seyald` binary, real socket; prints figures with `--nocapture`).
Budgets are loose multiples of the reference run so a loaded host passes and an order-of-magnitude regression fails.

| Measure | macOS arm64 (M5 Pro) | Linux aarch64 (Debian container) | Budget |
|---|---|---|---|
| Daemon start to first reply | 145 ms | 5 ms | < 3000 ms |
| Idle RSS / idle CPU (4 s) | 4.4 MiB / 0.00 % | 6.2 MiB / 0.00 % | < 64 MiB / < 2 % |
| Action round trip (`core.info`) p50 / p99 | 0.014 / 0.056 ms | 0.014 / 0.062 ms | < 2 / < 50 ms |
| Typed key to screen echo p50 / p99 | 0.11 / 0.16 ms | 0.30 / 0.49 ms | < 20 / < 250 ms |
| 64 MiB PTY flood (API polled meanwhile) | 27.5 MiB/s, p99 0.10 ms | 121 MiB/s, p99 0.13 ms | > 2 MiB/s, p99 < 200 ms |
| 64 sessions: RSS per session / create p99 | 216 KiB / 4.6 ms | 223 KiB / 3.3 ms | < 3 MiB / < 100 ms |
| Idle CPU with 64 sessions, 16 idle clients, 1 long poll | 0.00 % | not measured | < 2 % |
| Daemon memory growth with 16 sessions running and 120 slow clients each holding four unread `actions.list` (F10) | +94 to +96 MiB | +88 to +104 MiB (Docker; +451 to +570 MiB without the service's malloc arena cap) | < 256 MiB |
| Under load (F10): `core.info` p50 / p99, typed key to screen echo p50 / p99, while 8 slow readers, 8 slow frame writers, back-to-back 1 MiB `bulk.transfer` pastes and 96 held waits run (20 s, slow clients cut by the 15 s deadlines meanwhile) | 0.037 / 0.081 ms, 0.15 / 0.30 ms (worst of four runs, 2026-12-22) | 0.028 / 0.132 ms, 0.17 / 0.90 ms (Docker on the same Mac, 2026-12-22) | same as idle: < 2 / < 50 ms, < 20 / < 250 ms |

Measured on the machines above only. Not measured: x86_64, Windows, the terminal client's frame/GPU figures (`seyal-term --bench`, see `docs/status.md`),
redraw throttling and reduced motion (client features).

## Command palette at scale (#145)

Run the palette timing test on a quiet host with `scripts/test.sh --release --locked -p seyal-term --bin seyal-term -- --ignored --exact app::palette_flow_tests::the_palette_stays_responsive_with_many_panes_and_many_rows --nocapture`. It uses in-process Core without a window or GPU.

| Measure | macOS arm64 (M5 Pro), 2026-12-22 | Budget |
|---|---|---|
| 40 tabs open: typed key to updated rows (Core search plus the jump list), p50 / worst of 40 | 5.7 / 33.6 ms | worst < 500 ms |
| Rank and arrange 1 000 rows | 2.6 ms | < 100 ms |
| Rank and arrange 10 000 rows | 26.8 ms | < 500 ms |

Core returns at most 100 rows per search, so 10 000 rows is a stress figure for the client's ranking, not a page the person sees. Search itself runs off the UI thread. Not measured: other hardware, frame time while the palette animates.
