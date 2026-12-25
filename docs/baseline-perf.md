# Reproducible build and performance baseline (F03)

Starting reference: `full-implementation` `3063abcd28153ba7604da0e6f5581eaed458bf0f` (tree identical to `master` 40492e8). The measured candidate is `foundation/engineering` `b46c5d8` plus the untracked `pty_flood` example added here (F01-F04 are docs, lints and file splits). Raw samples, environment and summaries: [3063abc](perf/f03/3063abc/), [b46c5d8](perf/f03/b46c5d8/), [795a926](perf/f03/795a926/) (GPU only; the example does not build on that revision). Each `env.txt` is the environment record (the 795a926 and 3063abc files have no `pty_example` line because they predate it; the example was copied in untracked from this branch for 3063abc).

## Pinned environment and clean-checkout build

- Toolchain: `rust-toolchain.toml` pins rustc/cargo **1.100.1** (rustfmt, clippy). Zig **0.17.1** is also required (terminal engine build); `sh crates/seyal-core/scripts/with-zig.sh` uses the one on PATH if exact, else downloads a checksummed copy into `.tools/`. `scripts/perf-baseline.sh --tree` builds an older revision with the Zig that revision pins (for Zig 0.15.2 see [macOS SDK 26.4 and later](engineering.md#macos-sdk-264-and-later)). Target: macOS arm64 (Apple Silicon). Linux and x86_64 are not verified.
- An exported `RUSTUP_TOOLCHAIN` overrides `rust-toolchain.toml`; unset it, or set it to 1.100.1.
- Dependencies: `Cargo.lock` is committed; always pass `--locked`. Profile: `release` with cargo defaults (no custom `[profile.release]`).

Clone the repository or use a fresh worktree. `make build` runs `cargo build --release --locked --workspace` through the Zig wrapper.

```sh
git clone https://github.com/seyal-org/seyal && cd seyal
make build
```

Historical results are retained by revision in the sample directory. Verified on 3063abc (built with 1.100.1 although it has no toolchain file), 795a926 and the candidate; each build succeeded with `--locked`. A failed build prints the last log lines, the command, the toolchain and the log path, and exits 1.

## Measuring

`scripts/perf-baseline.sh [--tree DIR] [--runs N] [--out DIR] pty|gpu|rss|all` builds the tree (locked, release), records the environment, waits (up to 5 min) until CPU busy <= 15 %, runs each measurement N times (default 3) with private HOME, state and socket (the owner's app is untouched), and writes raw per-run files plus `summary.md` (n, mean, min, max, sample stdev, samples). It exits 1 if any build or run failed and prints the command, exit code and stderr. A sample taken on a still-busy machine is tagged `quiet=0`. It is expensive and is not run by `make check`, `make test` or CI. Use a separate worktree per revision so each keeps its own `target/`; for a revision without `crates/seyal-core/examples/pty_flood.rs` the script copies it in untracked.

| Measurement | What it includes | What it does not |
|---|---|---|
| `pty` (`seyal-core` example `pty_flood`) | `/bin/sh -c "yes ... \| head -c 200000000; printf marker"` on an 80x24 PTY through `Session` (PTY read, VT engine). Timers start before spawn: `marker_visible_ms` (marker on the screen), `drain_exit_ms` (child exited and output drained), `exit_status`, timeout status/last stage (120 s bound). | GPU, window, service |
| `gpu` (`seyal-term --bench`) | Headless render of 200x60 cells, 16 frames (first 2 discarded): row build/upload, encode/submit, submit-to-completion; UI overlay overhead; startup to ready. Needs a hardware adapter (else exit 1 with the adapter type). Its output also contains an in-bench PTY phase (`pty_throughput_mib_s`, same 200 MB command, spawn to marker+exit, 120 s bound) and `rss_peak_mib`. | Visible presentation latency, input latency, a real window |
| `rss` | `seyald` (headless core) resident KiB when it answers `--status`, and after 5 s idle. | the GPU client |

The workload is **200,000,000 bytes = 200 MB = about 190.7 MiB**, not 200 MiB (209,715,200 bytes). Do not read PTY figures as GPU performance or the reverse. `rss_peak_mib` from `--bench` is `ru_maxrss` of the bench process after all phases (it includes the flood), not idle memory; `idle_cpu_percent` is the CPU of the last 0.5 s.

## Results (macOS 27.2.1, Apple M5 Pro, 15 cores, 24 GiB, AC power, rustc 1.100.1, release, 2026-12-13)

Hardware adapter: Apple M5 Pro, Metal, IntegratedGpu, `hardware_gpu=true` (hardware, not software; software rendering was not measured and nothing here qualifies other GPUs or platforms). Method: 3 independent runs, no separate warmup run (the bench discards its first 2 frames; the cold first run is kept), CPU busy 1-8 % in one `top` sample before every run (`quiet=1`), while the 1-minute load average was 3.2-6.7 (5/15-minute up to 6.9) on 15 cores because other agents were building between runs. Values are mean (min-max), stdev in the second figure.

| Metric | 3063abc baseline | b46c5d8 candidate |
|---|---|---|
| PTY 200 MB: spawn to visible marker, ms | 2332 (2303-2380), sd 42 | 2343 (2326-2365), sd 20 |
| PTY 200 MB: spawn to drain and exit, ms | 2332 (identical: the marker is the last output, so this workload cannot separate marker from drain) | 2343 |
| PTY 200 MB throughput, MiB/s | 81.8 (80.1-82.8), sd 1.5 | 81.4 (80.7-82.0), sd 0.7 |
| PTY exit status / timeout status | 0 / not hit (120 s bound) x3 | 0 / not hit x3 |
| `--bench` in-bench PTY MiB/s | 82.3 (81.9-82.8), sd 0.5 | 81.8 (81.4-81.9), sd 0.3 |
| GPU frame CPU (200x60, 1600x1020), ms | 1.85 (1.81-1.90), sd 0.04 | 1.89 (1.78-2.07), sd 0.16 |
| row build/upload, ms | 1.79 (1.77-1.82) | 1.85 (1.74-2.03) |
| encode/submit, ms | 0.06 (0.04-0.08) | 0.04 (0.04-0.04) |
| GPU submit to completion, ms | 2.18 (2.16-2.19) | 2.19 (2.17-2.23) |
| UI overlay overhead CPU / completed, ms | 0.29 / 0.27 | 0.31 / 0.35 (0.29-0.47) |
| startup to ready (`--bench`), ms | 164 (66-359), sd 169; first run cold 359, others 66-67 | 74 (65-90), sd 14 |
| `seyald` RSS ready / after 5 s idle, MiB | 5.2 / 6.2 | 5.3 / 6.2 |
| `--bench` idle CPU, peak RSS | 0.00 % , 65.8 MiB | 0.00 %, 65.7 MiB |

Differences between baseline and candidate are within run-to-run spread. No performance gate is derived from these numbers. Startup has a cold-start outlier; quote the warm 66 ms and the cold 359 ms separately. A windowed cold/warm launch, typing latency and scale (many panes) are not measured here (F15).

## Reconciling the earlier claims

Sources: `docs/status.md` (two rows plus "Platform evidence"), `docs/perf-core.md`. `docs/design/perf.md` has no benchmark claims.

- **"200 MiB throughput phase exceeded its 120 s limit"** (status.md M10/M11 row, recorded at 795a926, 2026-12-13 03:46). The workload is 200 MB, not 200 MiB, and the bound covers spawn, marker and exit. **Not reproduced.** Built at 795a926 with the same toolchain and run 3 times here, `--bench` completed every time with PTY 77.4 MiB/s (76.3-79.1), about 2.6 s for the phase. The same phase passes 6 of 6 on 3063abc and b46c5d8 (about 2.3 s). The old record has no load, exit status, marker or stage data, so the cause is unknown (an interrupted/loaded run or an environment problem are untested guesses). It is an unexplained single failure, not a baseline result; the harness now records stage and status for any future timeout.
- **"M5 results"** (status.md; recorded at eaa4a1e/ab8a5c3, single undocumented samples, same machine class: Apple M5 Pro, Metal). Only 795a926 was re-run, so each metric is judged against that commit, per metric:

| Metric | Old | Re-run at 795a926 (3 runs) | Verdict |
|---|---|---|---|
| PTY 200 MB, 80x24 | 76.40 MiB/s | 77.4 (76.3-79.1) | roughly reproduced (+1 %) |
| GPU submit to completion | 2.59 ms | 2.58 (2.52-2.65) | reproduced |
| Frame CPU 200x60 | 2.74 ms | 2.63 (2.62-2.63) | roughly reproduced (-4 %) |
| Startup | 112 ms | 99.9 (65.8-166.9) | within the wide spread (cold first run) |
| Peak RSS of `--bench` | 67 MiB | 58.4 (58.3-58.6) | **not reproduced** (-13 %), cause unknown |
| Idle CPU | 0.01 % | 0.00-0.01 % | reproduced |

Against 3063abc the frame figures are **not comparable**: later commits changed the benchmark grid and renderer (`full_redraw_target` 1600x1020 is printed only from bf4a9cf on; frame CPU is 2.63 ms at 795a926 vs 1.85 ms at 3063abc). The old "RSS 67 MiB" is peak RSS of the bench process, not idle (idle `seyald` is about 6 MiB). Use the table above as the baseline and treat the old figures as history.
- **`perf-core.md`** ("M5 Pro" column, `bench_core.rs` against `seyald`: 27.5 MiB/s for a 64 MiB flood with API polling, 145 ms daemon start) measures a different workload and path; it was **not re-run** here, so it is neither reproduced nor refuted. Do not compare it with the PTY figures above.

## Missing or unverified

Software-adapter run, Linux, x86_64, visible latency, windowed launch, scale and the `bench_core` figures. Qualification of other GPUs is not claimed.
