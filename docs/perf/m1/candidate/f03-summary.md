# perf-baseline 9ce9fe972b6d (2026-12-15T02:58:33Z)

    date=2026-12-15T02:57:49Z
    commit=9ce9fe972b6d2f8f13ac45bfd8a759acaebc5090
    tree_dirty=0 tracked changes
    cargo_lock_sha256=a18556c05dc2496a94e75465693dea635eacc0e1caae35b3208031e7d90a8dea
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
| marker_visible_ms | 3 | 2022.30 | 2015.30 | 2031.10 | 8.05 | 2020.5, 2015.3, 2031.1 |
| drain_exit_ms | 3 | 2024.90 | 2017.90 | 2033.70 | 8.05 | 2023.1, 2017.9, 2033.7 |
| throughput_mib_s | 3 | 94.20 | 93.79 | 94.52 | 0.37 | 94.28, 94.52, 93.79 |
| startup_ms | 3 | 76.67 | 74.23 | 78.14 | 2.13 | 78.137, 74.233, 77.651 |
| frame_cpu_ms_mean | 3 | 1.70 | 1.69 | 1.71 | 0.01 | 1.711, 1.708, 1.689 |
| frame_row_build_upload_ms_mean | 3 | 1.66 | 1.65 | 1.67 | 0.01 | 1.669, 1.669, 1.649 |
| frame_encode_submit_ms_mean | 3 | 0.04 | 0.04 | 0.04 | 0.00 | 0.041, 0.038, 0.040 |
| gpu_submit_to_completion_ms_mean | 3 | 1.47 | 1.27 | 1.69 | 0.21 | 1.694, 1.448, 1.269 |
| ui_cpu_overhead_ms | 3 | 0.27 | 0.27 | 0.28 | 0.01 | 0.278, 0.267, 0.266 |
| ui_completed_overhead_ms | 3 | 0.18 | 0.15 | 0.21 | 0.03 | 0.190, 0.147, 0.212 |
| pty_throughput_mib_s | 3 | 93.56 | 92.67 | 94.25 | 0.81 | 93.76, 92.67, 94.25 |
| idle_cpu_percent | 3 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00, 0.00, 0.00 |
| rss_peak_mib | 3 | 66.66 | 66.62 | 66.70 | 0.04 | 66.62, 66.70, 66.67 |
| rss_ready_kib | 3 | 6629.33 | 6416.00 | 6752.00 | 185.44 | 6416, 6720, 6752 |
| rss_idle_5s_kib | 3 | 7285.33 | 7120.00 | 7408.00 | 148.67 | 7120, 7328, 7408 |

status/stage per run:
gpu-1.txt:load: cpu_busy_pct=4 loadavg=3.07 3.13 3.36 waited_s=0 quiet=1
gpu-1.txt:adapter_name=Apple M5 Pro
gpu-1.txt:adapter_backend=Metal
gpu-1.txt:adapter_device_type=IntegratedGpu
gpu-1.txt:hardware_gpu=true
gpu-1.txt:rc=0
gpu-2.txt:load: cpu_busy_pct=4 loadavg=3.06 3.12 3.36 waited_s=0 quiet=1
gpu-2.txt:adapter_name=Apple M5 Pro
gpu-2.txt:adapter_backend=Metal
gpu-2.txt:adapter_device_type=IntegratedGpu
gpu-2.txt:hardware_gpu=true
gpu-2.txt:rc=0
gpu-3.txt:load: cpu_busy_pct=6 loadavg=3.22 3.15 3.37 waited_s=0 quiet=1
gpu-3.txt:adapter_name=Apple M5 Pro
gpu-3.txt:adapter_backend=Metal
gpu-3.txt:adapter_device_type=IntegratedGpu
gpu-3.txt:hardware_gpu=true
gpu-3.txt:rc=0
pty-1.txt:load: cpu_busy_pct=4 loadavg=2.98 3.11 3.36 waited_s=0 quiet=1
pty-1.txt:status=ok
pty-1.txt:last_stage=complete
pty-1.txt:rc=0
pty-2.txt:load: cpu_busy_pct=4 loadavg=2.99 3.11 3.36 waited_s=0 quiet=1
pty-2.txt:status=ok
pty-2.txt:last_stage=complete
pty-2.txt:rc=0
pty-3.txt:load: cpu_busy_pct=4 loadavg=3.07 3.13 3.36 waited_s=0 quiet=1
pty-3.txt:status=ok
pty-3.txt:last_stage=complete
pty-3.txt:rc=0
rss-1.txt:load: cpu_busy_pct=4 loadavg=3.20 3.15 3.37 waited_s=0 quiet=1
rss-1.txt:rc=0
rss-2.txt:load: cpu_busy_pct=4 loadavg=3.10 3.13 3.36 waited_s=0 quiet=1
rss-2.txt:rc=0
rss-3.txt:load: cpu_busy_pct=4 loadavg=2.78 3.06 3.33 waited_s=0 quiet=1
rss-3.txt:rc=0
