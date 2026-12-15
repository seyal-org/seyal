# perf-baseline 3063abcd2815 (2026-12-15T02:57:17Z)

    date=2026-12-15T02:56:33Z
    commit=3063abcd28153ba7604da0e6f5581eaed458bf0f
    tree_dirty=0 tracked changes
    cargo_lock_sha256=a4bdb2831266c59cd16ab66af6dde23d46a3c11309cd30830be4e7084bf1b384
    profile=release (cargo build --release --locked; no custom [profile.release])
    rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
    rustc: binary: rustc
    rustc: commit-hash: 20ddd01716a87c0fcf06ae4752d85a4abc15bcdf
    rustc: commit-date: 2026-11-25
    rustc: host: aarch64-apple-darwin
    rustc: release: 1.100.1
    rustc: LLVM version: 23.1.5
    cargo: cargo 1.100.1 (3acc79c0c 2026-11-05)
    zig=0.15.2
    pty_example=none
    uname=Darwin 27.2.0 arm64
    macos=27.2.1 cpu=Apple M5 Pro ncpu=15 mem_bytes=25769803776
    power: Now drawing from 'AC Power'
    runs=3 timeout_s=120 max_busy_pct=15

| metric | n | mean | min | max | stdev | samples |
|---|---|---|---|---|---|---|
| marker_visible_ms | 3 | 2021.67 | 1998.20 | 2040.70 | 21.59 | 1998.2, 2040.7, 2026.1 |
| drain_exit_ms | 3 | 2021.67 | 1998.20 | 2040.70 | 21.59 | 1998.2, 2040.7, 2026.1 |
| throughput_mib_s | 3 | 94.35 | 93.47 | 95.45 | 1.01 | 95.45, 93.47, 94.14 |
| startup_ms | 3 | 64.73 | 63.46 | 66.32 | 1.46 | 66.318, 64.423, 63.457 |
| frame_cpu_ms_mean | 3 | 1.74 | 1.72 | 1.76 | 0.02 | 1.718, 1.731, 1.764 |
| frame_row_build_upload_ms_mean | 3 | 1.70 | 1.68 | 1.72 | 0.02 | 1.680, 1.691, 1.723 |
| frame_encode_submit_ms_mean | 3 | 0.04 | 0.04 | 0.04 | 0.00 | 0.038, 0.039, 0.041 |
| gpu_submit_to_completion_ms_mean | 3 | 1.34 | 1.22 | 1.48 | 0.13 | 1.217, 1.483, 1.334 |
| ui_cpu_overhead_ms | 3 | 0.26 | 0.26 | 0.26 | 0.00 | 0.258, 0.258, 0.263 |
| ui_completed_overhead_ms | 3 | 0.27 | 0.24 | 0.32 | 0.04 | 0.243, 0.320, 0.247 |
| pty_throughput_mib_s | 3 | 94.45 | 93.89 | 95.34 | 0.78 | 95.34, 94.11, 93.89 |
| idle_cpu_percent | 3 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00, 0.00, 0.00 |
| rss_peak_mib | 3 | 65.70 | 65.61 | 65.75 | 0.08 | 65.61, 65.73, 65.75 |
| rss_ready_kib | 3 | 5413.33 | 5312.00 | 5472.00 | 88.12 | 5312, 5472, 5456 |
| rss_idle_5s_kib | 3 | 6282.67 | 6176.00 | 6368.00 | 97.76 | 6176, 6368, 6304 |

status/stage per run:
gpu-1.txt:load: cpu_busy_pct=4 loadavg=2.68 3.12 3.39 waited_s=0 quiet=1
gpu-1.txt:adapter_name=Apple M5 Pro
gpu-1.txt:adapter_backend=Metal
gpu-1.txt:adapter_device_type=IntegratedGpu
gpu-1.txt:hardware_gpu=true
gpu-1.txt:rc=0
gpu-2.txt:load: cpu_busy_pct=3 loadavg=2.79 3.14 3.39 waited_s=0 quiet=1
gpu-2.txt:adapter_name=Apple M5 Pro
gpu-2.txt:adapter_backend=Metal
gpu-2.txt:adapter_device_type=IntegratedGpu
gpu-2.txt:hardware_gpu=true
gpu-2.txt:rc=0
gpu-3.txt:load: cpu_busy_pct=3 loadavg=2.97 3.17 3.40 waited_s=0 quiet=1
gpu-3.txt:adapter_name=Apple M5 Pro
gpu-3.txt:adapter_backend=Metal
gpu-3.txt:adapter_device_type=IntegratedGpu
gpu-3.txt:hardware_gpu=true
gpu-3.txt:rc=0
pty-1.txt:load: cpu_busy_pct=5 loadavg=2.63 3.13 3.39 waited_s=0 quiet=1
pty-1.txt:status=ok
pty-1.txt:last_stage=complete
pty-1.txt:rc=0
pty-2.txt:load: cpu_busy_pct=4 loadavg=2.66 3.13 3.39 waited_s=0 quiet=1
pty-2.txt:status=ok
pty-2.txt:last_stage=complete
pty-2.txt:rc=0
pty-3.txt:load: cpu_busy_pct=4 loadavg=2.68 3.12 3.39 waited_s=0 quiet=1
pty-3.txt:status=ok
pty-3.txt:last_stage=complete
pty-3.txt:rc=0
rss-1.txt:load: cpu_busy_pct=4 loadavg=2.97 3.17 3.40 waited_s=0 quiet=1
rss-1.txt:rc=0
rss-2.txt:load: cpu_busy_pct=4 loadavg=2.89 3.15 3.39 waited_s=0 quiet=1
rss-2.txt:rc=0
rss-3.txt:load: cpu_busy_pct=4 loadavg=2.53 3.06 3.36 waited_s=0 quiet=1
rss-3.txt:rc=0
