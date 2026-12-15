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
| `synthetic` | fixed CPU loop with `--inject-slowdown PCT`; validates the harness itself | harness |

For a daemon startup investigation, build each revision in release mode with `--locked` and run the same harness against each build on the same quiet host. For example, use `python3 -I scripts/perf-harness.py run --tree /path/to/built-revision --only startup --full-fixture --samples 15 --startup-detail`. The first start is stored separately in `warmup` when multiple starts are sampled.

`--startup-detail` keeps the launch-to-status metric and the 10 ms retry interval. It also reports process creation, total and successful status probe durations, time spent sleeping between attempts, and attempt count. The last observed absence and first observed presence of the socket bound when it appeared. A successful probe provides the upper bound if the socket appeared during that probe. The width of the interval includes probe and polling latency. The daemon can still be initializing after the socket appears, and the successful probe includes the client process and IPC. Use the individual samples to interpret the bounds and probe costs.

**Unsupported, recorded not omitted** (reasons are in each result): input-to-present latency, default vs `HighPerformance` adapter, atlas pressure/rebuilds, row upload bytes, idle redraw/wakeups, resize, agent load, SSH output, image rendering, software renderer, service-backed terminal, battery proxy. They need windowed or renderer hooks in seyal-term, F07 (service client) and F10 (remote); they are the remaining work for F15.

**Comparison.** `compare` refuses unmatched OS, arch, CPU, RAM, build mode, renderer class (hardware and software are never merged), mode and fixture. Per metric it shows p50 difference, percent, noise (cv) and direction. Worse by 10% or more is `investigate`; a candidate p50 inside the baseline min-max spread is still `investigate` but noted `(inside baseline spread; rerun)`. A baseline-ok metric that is missing or failed in the candidate is always `investigate` (stall or lost measurement). `leak_detection` is unsupported (use `make soak`). The exit code stays 0 (3 on unmatched metadata; `run` exits 1 on a failed row): this is an investigation trigger, not a gate. Promote it only after variance is characterized on a quiet machine.

**Validation.** `selftest` is deterministic (seeded samples, scripted clock): percentile maths, warm-up separation, 200 repeated runs with no false positive, an injected 15% slowdown detected, 7% not flagged, throughput direction, mismatch refusal, unsupported rows kept. A real-process check of the injected slowdown on a loaded shared machine was noisy (unchanged runs varied 18-21%), which is why baselines need a quiet machine and at least three trials.
