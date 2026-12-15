# M1 qualification evidence

**Verdict: INCOMPLETE.** Checks and performance runs below use source SHA `9ce9fe972b6d2f8f13ac45bfd8a759acaebc5090`. Fuzzing, the supported harness measurements and the scale-10 soak completed. Startup regressions still need investigation, and several required workloads remain unmeasured.

The baseline is `3063abcd28153ba7604da0e6f5581eaed458bf0f`, from the same starting tree as `master` `40492e8`. The `pty_flood` and `call_overhead` fixtures were copied from the candidate and verified byte-identical.

The matched host is an Apple M5 Pro with Metal, macOS 27.2.1, 15 cores and 24 GiB RAM. Rust is 1.100.1 and Zig is 0.15.2. Both runs used AC power. Pre-run CPU was 4%. One-minute load averages were 2.58 for baseline and 2.69 for candidate. F03 rows around the runs showed 3–6% CPU busy and one-minute load around 2.5–3.2.

The built-in display is 1512×982 logical pixels, 3024×1964 physical pixels, 120 Hz at 2×. The headless benchmark does not use it. The benchmark uses a default 200×60 grid, a 1600×1020 target at scale 1.0, and an 80×24 PTY flood. Headless contexts request `HighPerformance`. No matched default-preference run exists. The driver build, resolved font family and scrollback limit were not recorded.

| Check | Result |
|---|---|
| Host `git diff --check origin/master...HEAD` | Pass |
| Host `make check` | Pass |
| Host `make test-full` | Pass with 4 environmental skips (SSH, opt-in real-tool harnesses, fish twice) and expected ignored tests |
| Host `make audit` | Pass. 55/55 audit fixtures behaved as expected |
| `cargo tree -p seyal-term --no-default-features -e normal` | Pass |
| `cargo build --release --locked -p seyal-core` and `cargo build --release --locked -p seyal-core --examples` | Pass |
| macOS compatibility | Pass with scripted IME coverage only. See [macOS report](compat-macos.md) |
| Linux format, file-size, licences, lint | Pass |
| Linux targeted tests | Pass on retry: 69 tests across 8 binaries, zero skips. First wrapper invocation failed with `rc=127` from a relative-path error |
| Linux cross-UID | Pass, 1/1 |
| Linux compatibility | Pass on retry after the same relative-path wrapper error. See [Linux report](compat-linux.md) |
| Fuzz campaign | Pass: 6 binaries, 31 tests/cases, zero skips and 1,115,000 iterations across 20 campaigns |
| Performance harness | Complete. Supported metrics and sample counts are in the [generated comparison](comparison.md) |
| `make soak` (scale 10) | Pass, exit 0. All seven scenarios and the 610 s flood run stayed within budgets; see [soak results](soak/README.md) |

Fuzz seed: `0x5eedf17000000001`. `FUZZ_SCALE=40`.

## Performance findings

| Metric | Baseline → candidate | Note |
|---|---:|---|
| PTY throughput | 94.57 → 94.39 MiB/s | −0.2% |
| PTY marker visible | 2016.90 → 2018.30 ms | +0.1% |
| PTY child exit | 2016.90 → 2020.80 ms | +0.2% |
| Headless GPU submission to completion | 1.62 → 1.56 ms | Hardware Metal adapter. Presentation latency remains unmeasured |
| Warm service startup | 12.51 → 32.76 ms | +161.8%. Noisy. Investigate |
| Headless Term startup | 81.11 → 92.18 ms | +13.7%. Investigate. F03 startup medians were 64.423 → 77.651 ms |
| `send_key` call time / allocations | 1933 → 1945 ns / 23.7 → 18.7 | Time stayed close. Allocations fell |
| `core.info` / full-log `emit` | 1728 → 4368 ns / 3547 → 220 ns | `core.info` response expanded |
| F03 empty-daemon RSS after 5 s | 6282.67 → 7285.33 KiB mean | Medians 6304 → 7328 KiB. Memory-headroom concern |

Service startup now acquires the state-directory lock during initialization. The harness leaves that change's contribution unisolated. Headless Term startup includes adapter and PTY probes, first upload and submit. The measurement does not identify its cause. The F15 harness measured 1/4/16/50-pane service RSS increases of 2.9–7.0%, with one sample per scale. The F03 script sampled an empty daemon after 5 s. These readings raise a memory-headroom concern. Leak or energy effects remain unestablished.

## Remaining qualification work

- Investigate the service and headless Term startup regressions and the memory-headroom change.
- Measure the remaining F15 gaps: agent update load, atlas rebuild pressure, battery/power use, Default and HighPerformance adapter preferences, software rendering, idle redraw counts, image rendering, visible input-to-present latency, leak detection, resize, row-upload bytes, service-backed terminal behavior and SSH output. The candidate [harness report](candidate/report.md) has the full status grid. No display presentation timestamps were captured.
- Publish the reviewed qualification summary on [Engineering Foundation](https://github.com/seyal-org/seyal/issues/3).

## Reproduction commands

```sh
git diff --check origin/master...HEAD
cargo tree -p seyal-term --no-default-features -e normal
cargo build --release --locked -p seyal-core
cargo build --release --locked -p seyal-core --examples
python3 -I scripts/perf-harness.py run --full-fixture --samples 3 --out baseline.json
python3 -I scripts/perf-harness.py run --full-fixture --samples 3 --out candidate.json
python3 -I scripts/perf-harness.py compare baseline.json candidate.json
python3 -I scripts/perf-harness.py report candidate.json
scripts/perf-baseline.sh --no-build --runs 3 all
```

## Performance artifacts

The run directories contain sanitized harness JSON, reports, F03 summaries, and selected raw TXT samples. They exclude stderr and build logs.

- [Baseline report and samples](baseline/)
- [Candidate report and samples](candidate/)
- [Harness comparison](comparison.md)
- [Scale-10 soak summary and numeric flood samples](soak/README.md)

## Compatibility reports

- [macOS](compat-macos.md)
- [Linux aarch64](compat-linux.md)
