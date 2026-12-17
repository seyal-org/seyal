# Performance harness (F15)

`scripts/perf-harness.py` (stdlib Python, `python3 -I`) runs workloads against a release build, stores raw samples as JSON (`seyal-perf/1`), compares two results and renders reports. It complements [`perf-baseline.sh`](../scripts/perf-baseline.sh) (F03, which stays the build/baseline recorder). It is not part of `make test`; only its deterministic `selftest` runs in `make check`. The full matrix runs once per milestone ([performance.md](performance.md)).

```sh
make build && cargo build --release --locked -p seyal-core --examples      # via with-zig.sh
python3 -I scripts/perf-harness.py run --out base.json                      # short run: 5 samples + 1 warm-up
python3 -I scripts/perf-harness.py run --full-fixture --samples 3 --out m.json   # milestone: exactly 200,000,000 bytes
python3 -I scripts/perf-harness.py compare base.json cand.json              # report only; --fail-on-regression is opt-in
python3 -I scripts/perf-harness.py report m.json
```

Each result holds metadata (commit, dirty state, OS, CPU, RAM, power, load average, rustc, lock hash, build mode, renderer class, GPU adapter/backend, refresh rate) and per workload: owner process, unit, warm-up and raw samples, p50/p95/p99 (nearest rank), mean, stdev, cv. Run in a private HOME/socket; the owner's app is untouched.

| Workload (`--only`) | Rows | Owner |
|---|---|---|
| `pty` | PTY marker visible, child exit, throughput (the same flood as `pty_flood`; default 4,000,000 bytes, `--full-fixture` = 200,000,000 bytes decimal, not 200 MiB) | seyal-core Session |
| `startup` | seyald cold start (kept apart) and warm starts | seyald |
| `service` | `seyalctl` round trip (includes client spawn); seyald and child RSS at 1/4/16/50 panes with per-pane increment | seyald / pane children |
| `gpu` | `seyal-term --bench` rows (hardware adapter only; otherwise an explicit `unsupported`) | seyal-term |
| `window` | `seyal-term --local` window launched with `SEYAL_PERF_TRACE`: launch to window visible, GPU ready and first shell content (first launch kept in the warm-up field; the disk cache is not purged), then idle frames per second, idle CPU and RSS. Times end at the frame handed to the presentation queue, not at visible pixels | seyal-term |
| `window_service` | The default, service-backed launch (no `--local`): `absent` (no daemon; the window starts one), `existing` (daemon running: a window reopen) and `active` (daemon with N extra sessions, `--service-sessions`), chosen with `--service-scenarios`. Phases from the window trace (`service_ensure_begin`, `service_already_live` / `service_spawned` / `service_ready`, `remote_connected`, `layout_ready`, `first_shell_content`) plus the daemon socket's first appearance (1 ms poll) and the window process's CPU time (`wait4`). `--bin-dir` runs variant builds. Not covered: restoring a saved multi-pane workspace, reconnect after a daemon exit, shell startup cost (the private HOME has no rc files) | seyal-term window and daemon |
| `latency` | Ingests a `seyal-latency-bench` result (`--latency-result result.json`) as `input_to_visible_latency` (ms, floor already subtracted; see below). Without the file the row is recorded as not run | seyal-latency-bench |
| `synthetic` | fixed CPU loop with `--inject-slowdown PCT`; validates the harness itself | harness |

**Unsupported, recorded not omitted** (reasons are in each result): input-to-present latency (the window logs key press to presentation-queue time in the trace, but nothing injects real key events or captures the panel), default vs `HighPerformance` adapter, atlas pressure/rebuilds, row upload bytes, idle OS wakeups and energy, resize, agent load, SSH output, image rendering, software renderer, service-backed terminal, battery proxy. They need windowed or renderer hooks in seyal-term, F07 (service client) and F10 (remote); they are the remaining work for F15.

**Comparison.** `compare` refuses unmatched OS, arch, CPU, RAM, build mode, renderer class (hardware and software are never merged), mode and fixture. Per metric it shows p50 difference, percent, noise (cv) and direction. Worse by 10% or more is `investigate`; a candidate p50 inside the baseline min-max spread is still `investigate` but noted `(inside baseline spread; rerun)`. A baseline-ok metric that is missing or failed in the candidate is always `investigate` (stall or lost measurement). `leak_detection` is unsupported (use `make soak`). The exit code stays 0 (3 on unmatched metadata; `run` exits 1 on a failed row): this is an investigation trigger, not a gate. Promote it only after variance is characterized on a quiet machine.

**Validation.** `selftest` is deterministic (seeded samples, scripted clock): percentile maths, warm-up separation, 200 repeated runs with no false positive, an injected 15% slowdown detected, 7% not flagged, throughput direction, mismatch refusal, unsupported rows kept. A real-process check of the injected slowdown on a loaded shared machine was noisy (unchanged runs varied 18-21%), which is why baselines need a quiet machine and at least three trials.

**Window trace.** `SEYAL_PERF_TRACE=<file>` makes `seyal-term` write one JSON line per event (`process_start` with wall-clock epoch, `window_visible`, `gpu_ready`, `first_shell_content`, every `present` with its CPU time and, for the next frame after a key press, which may be a blink frame, `key_to_next_present_queued_us`). Unset, it costs nothing. A queued frame is not a displayed frame: do not quote these figures as user-perceived latency without an external capture.

## Input-to-visible latency (opt-in helper)

`seyal-latency-bench` (`crates/seyal-term/src/latency_bench`) measures the time from a real key event to the first captured frame of the Seyal window that shows the glyph. It exists because the trace's `key_to_next_present_queued_us` stops at the presentation queue. It is a separate binary behind the off-by-default cargo feature `latency-bench` (macOS only; the default and service-only builds do not link its dependencies):

```sh
cargo build --release --locked -p seyal-term --features latency-bench --bin seyal-latency-bench   # via with-zig.sh
seyal-latency-bench check                    # permission and session state; sends no input, never prompts
seyal-latency-bench run --seyal target/release/seyal-term --trials 200 --out result.json
seyal-latency-bench stop                     # ends the bench window and service, removes its directory
python3 -I scripts/perf-harness.py run --only latency --latency-result result.json --out latency.json
```

- **Permissions and recipient.** Posting a key to another process needs Accessibility; capturing its window needs Screen Recording. macOS attaches both to the binary's identity, so run the helper from its own signed app bundle (bundle id `dev.seyal.latency-bench`) in a dedicated standard user account, and grant exactly those two permissions to that one identity, in System Settings, by the account's owner. `check` reports whether the binary runs inside a bundle. Do not grant them to a shell, a terminal or a general-purpose interpreter.
- **Scope.** Keys go to one process (`CGEventPostToPid`). Capture is ScreenCaptureKit `desktopIndependentWindow` for the one bench window, found by its pid: no display, other windows, audio, microphone or camera. Each frame is reduced in memory to a changed-pixel count for a small rectangle around the typed cell plus its timestamp, and dropped. Capture runs only during a trial and is stopped after each one. Nothing is written to disk except, with `--save-proof <dir>`, two synthetic frames of the helper's own colour-flip calibration window (never a Seyal frame).
- **Fixture.** The window runs with a fresh `HOME`, no inherited `SEYAL_*` or `XDG_*` variables, `/bin/sh` without rc files, a fixed cursor (no blink) and typed ASCII only. Each trial types one character and erases it, so the cursor cell does not move; the region is learned from one probe key. After the trials a known sequence is typed and the final screen is read back through `--ctl session.read`; a lost, reordered or duplicated key makes the result invalid.
- **Output.** `result.json` (`seyal-latency/1`) holds raw and floor-subtracted latencies, percentiles, the calibration run, invalid trials with reasons, machine metadata (refresh rate, CPU, OS) and the window's own trace marks. The harness turns it into the row `input_to_visible_latency` (p50/p95/p99, n, `floor_ms`, calibration, machine) and lists invalid trials. A missing file records the row as not run; an invalid or foreign file records it as failed. No number is ever filled in.
- **Limits.** Frame timestamps include display refresh and the capture pipeline (about one frame, 8.3 ms at 120 Hz). The floor is measured with a known-instant colour flip in a window the helper draws, so it covers capture and compositing but not Seyal's own drawing. It is subtracted and reported, and samples below it are clamped to zero and counted. This is not a photon-level measurement. The display must be awake and the console unlocked.
- **Cleanup.** `stop`, then in the bench account `tccutil reset Accessibility <bundle id>` and `tccutil reset ScreenCapture <bundle id>`, then remove the app, and the account if it was created for this.

## A/B

`perf-harness.py ab --base TREE --cand TREE [--rounds N --samples N --only LIST --run-args '...']` runs `run` on two built trees, alternating which goes first each round, merges the rounds (a failed round stays visible as INCOMPLETE) and prints the comparison. Report only unless `--fail-on-regression`. `scripts/perf-ui-gate.sh` builds both trees first. An invalid launch records the last trace marks and the stderr tail in the JSON.
