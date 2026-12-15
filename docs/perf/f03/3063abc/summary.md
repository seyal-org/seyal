# perf-baseline 3063abcd2815 (2026-12-13T18:18:48Z)

    date=2026-12-13T18:18:02Z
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
    uname=Darwin 27.2.0 arm64
    macos=27.2.1 cpu=Apple M5 Pro ncpu=15 mem_bytes=25769803776
    power: Now drawing from 'AC Power'
    runs=3 timeout_s=120 max_busy_pct=15

| metric | n | mean | min | max | stdev | samples |
|---|---|---|---|---|---|---|
| marker_visible_ms | 3 | 2331.93 | 2302.50 | 2380.30 | 42.21 | 2380.3, 2313.0, 2302.5 |
| drain_exit_ms | 3 | 2331.93 | 2302.50 | 2380.30 | 42.21 | 2380.3, 2313.0, 2302.5 |
| throughput_mib_s | 3 | 81.81 | 80.13 | 82.84 | 1.47 | 80.13, 82.46, 82.84 |
| startup_ms | 3 | 164.24 | 66.42 | 359.26 | 168.89 | 359.257, 66.417, 67.032 |
| frame_cpu_ms_mean | 3 | 1.85 | 1.81 | 1.90 | 0.04 | 1.895, 1.847, 1.807 |
| frame_row_build_upload_ms_mean | 3 | 1.79 | 1.77 | 1.82 | 0.03 | 1.816, 1.799, 1.766 |
| frame_encode_submit_ms_mean | 3 | 0.06 | 0.04 | 0.08 | 0.02 | 0.080, 0.048, 0.042 |
| gpu_submit_to_completion_ms_mean | 3 | 2.18 | 2.16 | 2.19 | 0.02 | 2.192, 2.157, 2.189 |
| ui_cpu_overhead_ms | 3 | 0.29 | 0.27 | 0.30 | 0.02 | 0.274, 0.305, 0.292 |
| ui_completed_overhead_ms | 3 | 0.27 | 0.25 | 0.29 | 0.02 | 0.274, 0.246, 0.287 |
| pty_throughput_mib_s | 3 | 82.26 | 81.85 | 82.77 | 0.47 | 82.77, 82.15, 81.85 |
| idle_cpu_percent | 3 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00, 0.00, 0.00 |
| rss_peak_mib | 3 | 65.77 | 65.64 | 65.95 | 0.16 | 65.95, 65.73, 65.64 |
| rss_ready_kib | 3 | 5370.67 | 5264.00 | 5440.00 | 93.75 | 5264, 5440, 5408 |
| rss_idle_5s_kib | 3 | 6304.00 | 6208.00 | 6352.00 | 83.14 | 6208, 6352, 6352 |

status/stage per run:
gpu-1.txt:load: cpu_busy_pct=2 loadavg=6.03 6.43 6.87 waited_s=0 quiet=1
gpu-1.txt:adapter_name=Apple M5 Pro
gpu-1.txt:adapter_backend=Metal
gpu-1.txt:adapter_device_type=IntegratedGpu
gpu-1.txt:hardware_gpu=true
gpu-1.txt:rc=0
gpu-2.txt:load: cpu_busy_pct=2 loadavg=5.78 6.37 6.85 waited_s=0 quiet=1
gpu-2.txt:adapter_name=Apple M5 Pro
gpu-2.txt:adapter_backend=Metal
gpu-2.txt:adapter_device_type=IntegratedGpu
gpu-2.txt:hardware_gpu=true
gpu-2.txt:rc=0
gpu-3.txt:load: cpu_busy_pct=4 loadavg=5.40 6.28 6.81 waited_s=0 quiet=1
gpu-3.txt:adapter_name=Apple M5 Pro
gpu-3.txt:adapter_backend=Metal
gpu-3.txt:adapter_device_type=IntegratedGpu
gpu-3.txt:hardware_gpu=true
gpu-3.txt:rc=0
pty-1.txt:load: cpu_busy_pct=1 loadavg=6.67 6.56 6.92 waited_s=0 quiet=1
pty-1.txt:status=ok
pty-1.txt:last_stage=complete
pty-1.txt:rc=0
pty-2.txt:load: cpu_busy_pct=8 loadavg=6.67 6.56 6.92 waited_s=0 quiet=1
pty-2.txt:status=ok
pty-2.txt:last_stage=complete
pty-2.txt:rc=0
pty-3.txt:load: cpu_busy_pct=4 loadavg=6.38 6.50 6.90 waited_s=0 quiet=1
pty-3.txt:status=ok
pty-3.txt:last_stage=complete
pty-3.txt:rc=0
rss-1.txt:load: cpu_busy_pct=4 loadavg=5.05 6.20 6.78 waited_s=0 quiet=1
rss-1.txt:rc=0
rss-2.txt:load: cpu_busy_pct=3 loadavg=4.72 6.11 6.74 waited_s=0 quiet=1
rss-2.txt:rc=0
rss-3.txt:load: cpu_busy_pct=2 loadavg=4.43 6.02 6.71 waited_s=0 quiet=1
rss-3.txt:rc=0
