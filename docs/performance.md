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

## Agent scale gate (#134)

`agent_scale_smoke` has an `#[ignore]` test, `scale_gate_n_agents_with_outstanding_waits_stay_live_and_responsive`, run by the `soak-smoke` job of extended CI and locally with `cargo test --release --locked -p seyal-core --test agent_scale_smoke -- --ignored --nocapture`. N comes from `SEYAL_SCALE_AGENTS` (default 100, clamped to 1..=240). The default service setting `core.max_sessions` is 256 and accepts 1–1,024. A separate pool of up to 256 active grants supplies terminal tokens for visible tabs. Raising the service setting alone cannot create 300 such tabs. Production defaults are unchanged. Leave headroom for file descriptors, processes, threads and other active grants. The capacity decision is tracked in #418.

For a 300-PTY stress trial, set `SEYAL_SCALE_MODE=300-no-tab` on the same command. This sets the isolated runtime’s session limit to 320 and leaves tab placement out of the fixture. Repeat with `-- --exact observed_only_agents_complete_without_any_report --nocapture` in place of `-- --ignored --nocapture` to exercise the independent screen-only transitions.

With N synthetic stand-in agents that show work until they report, it asserts: all N starts succeed and `agent.list` shows N; N single-agent waits and one `mode:"all"` wait stay outstanding; with them outstanding, 100 samples each of `agent.list`, `agent.get`, `agent.read` and `thread.get` have p99 under 250 ms and max under 1 s; CPU over 5 s with nothing changing is under 0.5 core, first with no waiters, then with all of them (from `/proc/self/stat` on Linux or process CPU time from `ps` on macOS, with an explicit skip when unavailable); agents then report working and idle with reply `done i` in reverse order, and each waiter returns no earlier than its own report, with completion-to-wait-return p50 under 300 ms and p99 under 1 s, `thread.get {role:"reply", limit:1}` returning `done i`, and the `mode:"all"` waiter returning only after the last report; closing 10 waited-on agents (`confirm:true`) ends their waits within 2 s and 10 new agents start; teardown empties `agent.list` within 5 s. It prints N, the percentiles, CPU, the with/without-waiters ratio and the thread count (`--nocapture`) for PR evidence.

This synthetic test measures liveness and latency under load. Its bounds catch a stalled or runaway service. Single-agent and multi-agent waits subscribe to the target sessions and runs. Output and state changes signal those subscribers. Quiet-window and report expiry deadlines trigger fresh samples. The supervisor scans report files and signals the affected session and run when a report is accepted or a backlog changes. Every 500 ms it also compares each waited-for agent with what it last saw, once however many waits there are, and wakes the waits of one that changed or went away without a signal. A wait on settled states therefore sleeps up to 30 s, and one shared thread checks every 200 ms whether the socket callers and their grants are still there. Pending or unreadable reports can still require a retry at 200 ms, and a wait on an ACP or discovered agent keeps a timer of its own (1 s and 200 ms).

Two more pairs of tests cover #134. Each has a small form that runs in the `test-linux` job of every pull request together with the scale gate at 10 agents, and an `#[ignore]` form at `SEYAL_SCALE_AGENTS` or `SEYAL_SCALE_MODE=300-no-tab` that extended CI runs at 100.

- `waiters::waiter_cost_at_scale` measures CPU and thread wakeups (Linux) of the same agents with no wait, then with one and two waits for each agent, embedded and over the service socket, quiet and redrawing every second. It fails when a wait adds 0.5 wakeups per second or more. It also measures `agent.list` on another connection and how soon the slot of a closed caller comes back.
- `turns::completion_correctness_at_scale` scripts full-screen stand-ins whose turn ends are known and counts waits that returned early or not at all, for observed and for reported completion. It ends with a burst of completions that a subscriber reads late.

Run each with `scripts/test.sh --release --locked -p seyal-core --test agent_scale_smoke -- --ignored --exact <name> --nocapture`.

A focused #418 rerun compared `da3f152aa79150201757c316d1708608011cf3c7` with `50daeb04c1945775b25e6e2f7cb872e16f6a12d5` on macOS 27.2.1 arm64 (Apple M5 Pro, 24 GiB, Rust 1.100.1, AC power, automatic power mode). The isolated release harness passed three paired trials per mode. Run `scripts/test.sh --release --locked -p seyal-core --test agent_scale_smoke -- --ignored --exact scale_gate_n_agents_with_outstanding_waits_stay_live_and_responsive --nocapture` with `SEYAL_SCALE_AGENTS=100` or `SEYAL_SCALE_MODE=300-no-tab`.

| Synthetic mode | Baseline CPU, zero / all waits | Candidate CPU, zero / all waits | Wait return p99 range, baseline / candidate |
|---|---:|---:|---:|
| 100 visible tabs, 101 waits | 0.006 / 0.024 cores | 0.006 / 0.012 cores | 0.141–0.180 / 0.097–0.129 ms |
| 300 PTYs without tabs, 301 waits | 0.006 / 0.104 cores | 0.006 / 0.026 cores | 0.284–8.981 / 0.362–11.268 ms |

CPU figures are medians from the embedded runtime. With all waits outstanding, the candidate used 50% less CPU at 100 tabs and 75% less at 300 PTYs. CPU still rose when waits were added. The 300 visible-tab target and authenticated provider acceptance require separate evidence.

### Linux results, 2026-12-30

Linux 6.18 x86-64 virtual machine with 4 CPUs, release build. Other builds ran at the same time (one-minute load 9 to 18 for the first table and 13 to 53 for the second), so read the latencies as upper figures. Wakeups do not depend on that load. The baseline is `76ad62fd` with the same test program, and the candidate adds the shared sweep and caller check.

| Quiet agents | Waits | Baseline CPU, wakeups/s | Candidate CPU, wakeups/s |
|---:|---|---:|---:|
| 100 | none | 0.003 cores, 18 | 0.004 cores, 18 |
| 100 | 100 embedded | 0.005 cores, 122 | 0.004 cores, 17 |
| 100 | 200 embedded | 0.007 cores, 231 | 0.004 cores, 18 |
| 100 | 200 embedded, 200 socket | 0.018 cores, 1,226 | 0.006 cores, 47 |
| 300 | none | 0.006 cores, 18 | 0.008 cores, 17 |
| 300 | 300 embedded | 0.014 cores, 325 | 0.010 cores, 18 |
| 300 | 600 embedded | 0.019 cores, 638 | 0.010 cores, 18 |
| 300 | 600 embedded, 600 socket | 0.056 cores, 3,643 | 0.015 cores, 23 |

The idle cost of 300 sessions is 0.006 to 0.008 cores. The first wait on each agent adds the sweep, 0.002 cores for 300 agents, and a second wait on each adds nothing measurable (the resolution is 0.001). Each socket caller still costs one check of its connection five times a second, about 0.001 cores for 100 callers. The service admits 96 waiting requests by default. Agents that redraw are different: each redraw wakes the waits on that agent, so 300 agents redrawing every second use 0.130 cores with no wait and 0.308 cores with 1,199.

At 300 agents and 1,200 waits, `agent.list` on another connection had p50 56 ms and p99 119 ms. A closed caller’s slot came back within 200 ms.

| Stand-in turns | At 100 agents: false idle, missed | At 300 agents: false idle, missed | Turn end to return p50 / p99 at 100 | at 300 |
|---|---:|---:|---:|---:|
| Observed, silent with a busy marker | 0, 0 of 300 | 0, 0 of 900 | 1.515 / 1.547 s | 1.541 / 1.611 s |
| Observed, unrecognised text | 0, 0 of 300 | 0, 0 of 900 | 1.511 / 1.536 s | 1.516 / 1.567 s |
| Observed, prompt shown for 0.4 s mid-turn | 0, 0 of 300 | 0, 0 of 900 | 1.511 / 1.535 s | 1.535 / 1.653 s |
| Observed, prompt still for 3 s mid-turn | 300, 0 of 300 | 900, 0 of 900 | none | none |
| Reported, silent with a busy marker | 0, 0 of 300 | 0, 0 of 900 | 1.2 / 10.5 ms | 1.2 / 11.9 ms |
| Reported, prompt still for 3 s mid-turn | 0, 0 of 300 | 0, 0 of 900 | 1.3 / 9.4 ms | 1.1 / 14.3 ms |

Observed completion includes the quiet window, `agent.settle_ms`, 1.5 s by default. That window is also the bound on false idle. An agent that does not report reads as idle in the middle of a turn only when its screen shows a prompt the profile recognises as idle, with no busy marker, and nothing changes for the whole window. Then it always does, because the screen is that of a finished turn. A silent or unrecognised screen does not. Raising `agent.settle_ms` moves the bound and delays observed completion by the same amount. An agent whose integration stamps its reports does not have this limit.

A burst of 300 completions in 124 ms left a subscriber that was not reading 1,200 events behind (277 kB as JSON). It caught up in 51 ms without a gap. The event history keeps 4,096 entries.

The scale gate passed at 1, 10, 50, 100 and 300 agents. Completion-to-return p99 was 7.9 ms at 100 and 9.2 ms at 300, and `agent.prompt` p99 was 7.4 and 16.1 ms. With eight waits held on one MCP connection, `agent.list` on that connection had p99 10.2 ms (`mcp_concurrent`). These are synthetic stand-ins. The figures do not qualify a provider.

## Status of #134 and #388

The figures below predate the shared sweep and caller check. The [Linux results](#linux-results-2026-12-30) show the waiter cost after it. A matched macOS run has not been made.

The following numbers come from the provider-neutral branch at `146a4c15` on macOS 27.2.1, Apple M5 Pro, 24 GiB, Rust 1.100.1, release build. The Mac was on battery with background builds. These are functional scale observations. A second 100-agent run reduced contention. No matched baseline comparison or Linux run is implied.

| Stand-ins | Process CPU, no waits / with waits | RSS with waits | Threads / descriptors with waits | Wait return p95 / p99 | Socket event p99 | Early observed returns |
|---|---|---|---|---|---|---|
| 1 | 0.000 / 0.002 cores | 13,056 KiB | 10 / 11 | 9.384 / 9.384 ms | 2.852 ms | 0 / 1 |
| 10 | 0.002 / 0.018 cores | 14,928 KiB | 46 / 65 | 10.207 / 10.207 ms | 7.874 ms | 0 / 10 |
| 50 | 0.004 / 0.066 cores | 21,824 KiB | 206 / 305 | 0.054 / 0.084 ms | 0.757 ms | 0 / 50 |
| 100 | 0.006 / 0.126 cores | 57,328 KiB | 406 / 605 | 0.077 / 9.329 ms | 6.683 ms | 0 / 100 |
| 240 | 0.008 / 0.353 cores | 125,984 KiB | 966 / 1,445 | 0.034 / 8.511 ms | 3.916 ms | 0 / 240 |

The starting process had four threads, five descriptors and about 9 MiB RSS. The fixture used about six additional descriptors per worker on this Mac. Shutdown returned to five descriptors. Wait-return latency starts after the report call returns and floors earlier responses at zero. The private socket measurement starts before sending the report. Observed-only workers show a busy screen, then a recognized idle prompt after an individual release signal. On a separate MCP connection test, 100 quick list requests with eight outstanding waits had p99 0.456 ms. CPU grew with the number of waiters. The visible-tab fixture stops at 240.

A separate #418 experiment kept the existing test assertions, set `core.max_sessions` to 320 inside each isolated test runtime and requested PTYs without tab placement. At `fa2c6f8d` on macOS, 300 PTYs passed with 301 waiters, 1,206 threads, 905 descriptors and 141,616 KiB RSS. CPU use rose from 0.002 to 0.347 cores. Wait completion p99 was 9.655 ms. Explicit tab placement instead reached the terminal token limit. On Linux arm64 at `098c95fd`, the same PTY fixture passed with 1,206 threads, 1,803 descriptors, 127,196 KiB RSS, CPU use of 0.012 and 0.380 cores, and wait completion p99 of 10.217 ms. Both observed-only runs had zero early returns out of 300. These were local synthetic trials. The visible-tab and waiter CPU goals remain open.

A main-branch rerun at `da3f152aa79150201757c316d1708608011cf3c7` on macOS 27.2.1 arm64 (Apple M5 Pro, 24 GiB, Rust 1.100.1) used the isolated release test runner. Run `scripts/test.sh --release --locked -p seyal-core --test agent_scale_smoke -- --ignored --nocapture` with `SEYAL_SCALE_AGENTS=100` or `SEYAL_SCALE_MODE=300-no-tab`. Both runs passed. The separate observed-only test reported no early returns across 100 and 300 controlled transitions.

| Synthetic mode | CPU, zero waits / all waits | RSS with waits | Threads / descriptors with waits | Completion-to-return p99 | Socket event p99 |
|---|---:|---:|---:|---:|---:|
| 100 with tabs | 0.002 / 0.030 cores | 60,928 KiB | 406 / 605 | 0.080 ms | 0.334 ms |
| 300 without tabs | 0.004 / 0.102 cores | 147,152 KiB | 1,206 / 1,805 | 10.114 ms | 3.402 ms |

On the same revision, `scripts/test.sh --release --locked -p seyal-core --test mcp_concurrent -- --ignored --exact quick_call_latency_with_all_wait_lanes_occupied --nocapture` measured 100 `agent.list` requests over the same MCP connection with eight active waits. The p99 was 0.569 ms and the maximum was 1.017 ms. Waiter CPU still grew in both scale runs. The 300-tab target and authenticated mixed-provider acceptance remain open.

At `ca452583`, a separate local service ran 20 synthetic PTY leads with four workers apiece. Each of the 100 agents stayed open while the owner exercised the same 80 workers in batches of up to 16 tasks. Each worker returned the numbered input with its own pane identity, and each lead’s mailbox was read and acknowledged by ID. The host matched all 1,000 distinct task IDs to exactly one delivery and one untrusted result each. This took 373 seconds including launch. After closing the workers, duplicate requests 1, 256, 257 and 1,000 returned the same IDs without new output or agents, both before and after service restart. The first three had compacted receipts. The last still had a retained body. A second single-lead run exercised 68 tasks, including four beyond the mailbox capacity. Before the fix, those four failed even with the earlier messages acknowledged.

The 1,000-task scenario passed again at `4eb16ed4`. All 100 synthetic agents were present, each task was delivered once, and retries for tasks 1, 256, 257 and 1,000 returned their original IDs before and after restart. This run took 463 seconds with concurrent test builds. It is evidence of receipt retention and duplicate prevention.

With 4,100 synthetic events filling the 4,096-entry log, a local owner requested 64 events after sequence 4 with no wait. On the same Mac, p50 and p99 were 0.887 and 1.098 ms at `e719cf80`, 1.770 and 2.144 ms at `3165cd27`, then 0.783 and 0.822 ms at `92670908` after removing a duplicate copy. These are the medians of three trials of 100 in-process polls. They exclude transport time.

At `92670908`, `make soak` passed all seven scenarios in the isolated Linux arm64 guest with five CPUs and 6 GiB of RAM. The event churn scenario completed 9,704 operations with no refusals or unexpected responses. During the subsequent 607-second flood, RSS peaked at 61.8 MiB. Over the last 46 samples, RSS fell by 0.218 MiB per minute and both thread and descriptor counts stayed flat.

The [authenticated pair and ACP checks](design/agent-recording.md#scoped-mixed-provider-pty-delegation-on-2026-12-28) cover selected profiles. Release 2026.12.16 predates these changes. The broader #89, #134 and #388 gates remain open.

Follow-up issues are #416 for legacy hook installer hardening, #417 for #388 evidence gaps, and #418 for #134 measurements and the 300-session decision.

## Call overhead (ARCH-F19-17)

`cargo run --release --locked -p seyal-core --example call_overhead` runs 10^5 `session.send_key` calls (and `core.info`, and `emit` with the 4096-event log full) on an embedded runtime and prints ns/call and heap allocations/call (a counting allocator; it also counts the PTY reader thread, so allocation figures are "about" and move with load). It uses only `Runtime::new`, `call` and `emit`, so copy it into a worktree of an older revision (`crates/seyal-core/examples/`) to compare, as `scripts/perf-baseline.sh` does for `pty_flood`. Figures (macOS arm64, release, quiet machine, about 3 runs each): parent commit 1.95-1.98 us, about 35 allocs and 1863 bytes per `send_key`, `core.info` 50 us and about 1158 allocs, `emit` with a full log 3.7 us; this change 1.89-1.91 us, about 19 allocs and 1019 bytes, `core.info` 4.4 us and about 289 allocs, `emit` 0.22 us. (b46c5d8 itself: about 24 allocs per `send_key`; the parent regressed it, and `core.info`, since.) The changes: `VecDeque` for the event log (the old `Vec::remove(0)` moved the whole 4096-event log on every `emit` once full), a name index for the action registry (`runtime::spec_of`) in place of three or four scans per call, a borrowed parameter table in place of a clone, a read lock for the result-type record, and a cached `profiles` block in `core.info`. That block (`Profile::view` over about 520 actions for each of five profiles, added with the least-privilege profiles) is built from static tables only and had become most of the cost of `core.info`.

Restore poll reads (#147), `scripts/test.sh --release --locked -p seyal-core --test bench_core -- --nocapture` (`poll_*` line), 64 sessions over the service socket, 200 polls each, measured only (no budget): Apple M5 Pro, 15 cores, macOS arm64, release, commit e298e5c7b. `session.list` alone (every 5 s poll): p50 0.348 ms, p99 0.559 ms, daemon CPU 0.30 ms per poll (0.006 % of the interval). The full set read while a pane is `agent_unavailable` (`session.list`, `settings.get`, `restore.summary`, `resume.list`): p50 0.432 ms, p99 0.950 ms, 0.35 ms CPU per poll (0.007 %).
