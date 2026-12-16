# Performance engineering at milestone close

Run the full performance suite once at the end of **every milestone**, on the integrated release build. Ordinary PRs carry engineering review and behavior tests. For a performance fix, reproduce the specific symptom with a focused measurement. Do not run the full matrix for each PR.

## Establish the comparison

F03 records a reproducible starting revision, locked build, workloads and available reference results. The recorded baseline, pinned toolchain, build procedure and `scripts/perf-baseline.sh` are in [baseline-perf.md](baseline-perf.md). F15 supplies the repeatable harness and reports. The first milestone compares its final candidate with the starting revision. Later milestones compare with the last qualified milestone. If a fixture changes, rerun both revisions with the same fixture. Never replace a baseline with an unexplained regression.

Use a clean test account or isolated test environment. Record both SHAs, toolchain, dependency lock, OS, CPU, RAM, GPU, driver/backend, refresh rate, power mode, display scale, font, grid and scrollback. Keep power, thermal conditions and background load comparable. Separate macOS and Linux, hardware and software rendering, and embedded and service-backed sessions.

## Run and measure

Start with `make build`, `make test-full`, `make soak` and `./target/release/seyal-term --bench` in the isolated environment. The current headless benchmark requires a hardware adapter. It covers only part of this matrix. Use the F15 harness or documented measurements for the remaining rows. Record missing measurements explicitly.

| Workload | Evidence |
| --- | --- |
| Cold and warm launch, idle and hidden windows | Time to usable shell, CPU, redraws, wakeups, RSS, power or labeled proxy. Separate active animation from quiet idle. |
| Typing, scrolling and live resize | Input to visible presentation p50/p95/p99, frame misses, CPU build/upload and submit time, GPU completion. Headless submission timings cannot prove visible latency. |
| Sustained PTY output | Exactly 200,000,000 bytes at 80×24. Record throughput, first visible completion marker, drain, child exit and timeout stage separately. The existing 120-second guard is a liveness check. |
| Rendering | Dirty rows, upload bytes, atlas occupancy and rebuilds, Unicode, emoji, inline images, default vs high-performance adapter and battery cost. |
| Scale | 1, 4, 16 and 50 panes where supported. Record process and incremental pane RSS, threads, descriptors, search, scrollback, IPC, reconnect and slow-client behavior. |
| Interactive work | Real shells, editor and pager, compilation output, SSH, agent activity bursts, concurrent typing and session churn. Use synthetic data and authorized test accounts. |

Warm up steady-state scenarios, preserve cold starts separately and run at least three independent trials per revision. Record sample counts, distributions and variance. Use enough individual input events for tail percentiles. Report unavailable metrics honestly. Keep sanitized raw samples and exact commands with the milestone evidence.

## Decide and report

For each comparable metric show baseline, candidate, absolute difference and direction of change. Investigate reproducible deterioration of 10% or more, and any visible stall, leak or lost input regardless of percentage. Treat 10% as an investigation trigger until variance supports a hard budget. Reproduce, attribute, fix and rerun affected workloads. A changed runtime or renderer invalidates affected measurements. Documentation-only edits can reference the tested binary SHA.

Post one summary on the milestone tracker with links to samples, environment, gaps and a verdict of qualified, regressed or incomplete. Carry forward only verified baselines. No hosted runner is required. A missing platform or GPU remains unverified. For Foundation include this evidence in the final human review of PR #27.

## UI change qualification (every PR that changes what the window draws, lays out or starts)

Run `scripts/perf-ui-gate.sh` on a Mac with an awake, unlocked display (it holds the display awake and the harness refuses occluded or locked launches). It builds the merge-base and the candidate the same way (release, locked) in git-ignored `worktrees/perf-gate-*`, runs `perf-harness.py ab` (alternating order, default 4 rounds of 6 launches) over `window` (launch phases, idle redraws, idle CPU, RSS) and `window_service` (daemon absent, existing, active), and writes `report.md` plus raw JSON under `worktrees/perf-gate-cand/target/perf` (copy it out before removing that worktree; pass `-- --out DIR` to the script to choose another place). Put the table and the load averages in the PR. Per [perf-harness](perf-harness.md): an unmatched fixture refuses the comparison, an invalid launch is excluded and listed (INCOMPLETE), and a row marked noisy or "inside baseline spread" is rerun, not argued.

Reading it: 10% is still only the investigation trigger. Measured A/A noise on this machine (same binary both sides, 6 rounds): start-phase medians within 3%, idle CPU equal at 0.5%, window CPU over the idle period up to 8%, so only differences above about 10% in start phases, or any change in idle redraws (2.0/s from cursor blink when focused; animation idle must be zero frames), are signals. Idle redraws, RSS and a new invalid-launch class are checked regardless of percentage. Rendered-frame correctness is judged from screenshots under the UI design skill, not from this table. The numbers do not measure input-to-visible latency.

## Call overhead (ARCH-F19-17)

`cargo run --release --locked -p seyal-core --example call_overhead` runs 10^5 `session.send_key` calls (and `core.info`, and `emit` with the 4096-event log full) on an embedded runtime and prints ns/call and heap allocations/call (a counting allocator; it also counts the PTY reader thread, so allocation figures are "about" and move with load). It uses only `Runtime::new`, `call` and `emit`, so copy it into a worktree of an older revision (`crates/seyal-core/examples/`) to compare, as `scripts/perf-baseline.sh` does for `pty_flood`. Figures (macOS arm64, release, quiet machine, about 3 runs each): parent commit 1.95-1.98 us, about 35 allocs and 1863 bytes per `send_key`, `core.info` 50 us and about 1158 allocs, `emit` with a full log 3.7 us; this change 1.89-1.91 us, about 19 allocs and 1019 bytes, `core.info` 4.4 us and about 289 allocs, `emit` 0.22 us. (b46c5d8 itself: about 24 allocs per `send_key`; the parent regressed it, and `core.info`, since.) The changes: `VecDeque` for the event log (the old `Vec::remove(0)` moved the whole 4096-event log on every `emit` once full), a name index for the action registry (`runtime::spec_of`) in place of three or four scans per call, a borrowed parameter table in place of a clone, a read lock for the result-type record, and a cached `profiles` block in `core.info`. That block (`Profile::view` over about 520 actions for each of five profiles, added with the least-privilege profiles) is built from static tables only and had become most of the cost of `core.info`.
