# perf-baseline b46c5d89e3e0 (2026-12-13T18:19:40Z)

    date=2026-12-13T18:18:54Z
    commit=b46c5d89e3e0c3a63d9a8013cbadfd4c8e38010d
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
| marker_visible_ms | 3 | 2343.20 | 2325.70 | 2364.60 | 19.74 | 2339.3, 2364.6, 2325.7 |
| drain_exit_ms | 3 | 2343.20 | 2325.70 | 2364.60 | 19.74 | 2339.3, 2364.6, 2325.7 |
| throughput_mib_s | 3 | 81.40 | 80.66 | 82.01 | 0.69 | 81.54, 80.66, 82.01 |
| startup_ms | 3 | 73.53 | 65.17 | 89.50 | 13.84 | 89.501, 65.913, 65.173 |
| frame_cpu_ms_mean | 3 | 1.89 | 1.78 | 2.07 | 0.16 | 2.071, 1.778, 1.807 |
| frame_row_build_upload_ms_mean | 3 | 1.85 | 1.74 | 2.03 | 0.16 | 2.032, 1.741, 1.763 |
| frame_encode_submit_ms_mean | 3 | 0.04 | 0.04 | 0.04 | 0.00 | 0.038, 0.037, 0.045 |
| gpu_submit_to_completion_ms_mean | 3 | 2.19 | 2.17 | 2.23 | 0.03 | 2.233, 2.185, 2.167 |
| ui_cpu_overhead_ms | 3 | 0.31 | 0.30 | 0.32 | 0.01 | 0.312, 0.319, 0.304 |
| ui_completed_overhead_ms | 3 | 0.35 | 0.29 | 0.47 | 0.11 | 0.291, 0.474, 0.288 |
| pty_throughput_mib_s | 3 | 81.75 | 81.43 | 81.93 | 0.28 | 81.93, 81.90, 81.43 |
| idle_cpu_percent | 3 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00, 0.00, 0.00 |
| rss_peak_mib | 3 | 65.67 | 65.64 | 65.69 | 0.03 | 65.69, 65.67, 65.64 |
| rss_ready_kib | 3 | 5392.00 | 5280.00 | 5456.00 | 97.32 | 5280, 5456, 5440 |
| rss_idle_5s_kib | 3 | 6378.67 | 6272.00 | 6432.00 | 92.38 | 6272, 6432, 6432 |

status/stage per run:
gpu-1.txt:load: cpu_busy_pct=5 loadavg=3.62 5.70 6.57 waited_s=0 quiet=1
gpu-1.txt:adapter_name=Apple M5 Pro
gpu-1.txt:adapter_backend=Metal
gpu-1.txt:adapter_device_type=IntegratedGpu
gpu-1.txt:hardware_gpu=true
gpu-1.txt:rc=0
gpu-2.txt:load: cpu_busy_pct=3 loadavg=3.73 5.69 6.56 waited_s=0 quiet=1
gpu-2.txt:adapter_name=Apple M5 Pro
gpu-2.txt:adapter_backend=Metal
gpu-2.txt:adapter_device_type=IntegratedGpu
gpu-2.txt:hardware_gpu=true
gpu-2.txt:rc=0
gpu-3.txt:load: cpu_busy_pct=2 loadavg=3.67 5.64 6.54 waited_s=0 quiet=1
gpu-3.txt:adapter_name=Apple M5 Pro
gpu-3.txt:adapter_backend=Metal
gpu-3.txt:adapter_device_type=IntegratedGpu
gpu-3.txt:hardware_gpu=true
gpu-3.txt:rc=0
pty-1.txt:load: cpu_busy_pct=2 loadavg=3.91 5.83 6.63 waited_s=0 quiet=1
pty-1.txt:status=ok
pty-1.txt:last_stage=complete
pty-1.txt:rc=0
pty-2.txt:load: cpu_busy_pct=3 loadavg=3.67 5.75 6.59 waited_s=0 quiet=1
pty-2.txt:status=ok
pty-2.txt:last_stage=complete
pty-2.txt:rc=0
pty-3.txt:load: cpu_busy_pct=2 loadavg=3.67 5.75 6.59 waited_s=0 quiet=1
pty-3.txt:status=ok
pty-3.txt:last_stage=complete
pty-3.txt:rc=0
rss-1.txt:load: cpu_busy_pct=2 loadavg=3.62 5.60 6.52 waited_s=0 quiet=1
rss-1.txt:rc=0
rss-2.txt:load: cpu_busy_pct=2 loadavg=3.41 5.52 6.49 waited_s=0 quiet=1
rss-2.txt:rc=0
rss-3.txt:load: cpu_busy_pct=2 loadavg=3.18 5.41 6.43 waited_s=0 quiet=1
rss-3.txt:rc=0
