# perf-baseline 795a92689341 (2026-12-13T18:21:01Z)

    date=2026-12-13T18:20:46Z
    commit=795a92689341bf8e7974ec8ed99f58c12324bd04
    tree_dirty=0 tracked changes
    cargo_lock_sha256=2564e5f34037c24ee824229d8df56903ce5516eedc3c7bf92b19df5b1816a351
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
| startup_ms | 3 | 99.86 | 65.77 | 166.88 | 58.05 | 166.883, 65.767, 66.918 |
| frame_cpu_ms_mean | 3 | 2.63 | 2.62 | 2.63 | 0.00 | 2.631, 2.624, 2.630 |
| frame_row_build_upload_ms_mean | 3 | 2.59 | 2.59 | 2.59 | 0.00 | 2.594, 2.587, 2.587 |
| frame_encode_submit_ms_mean | 3 | 0.04 | 0.04 | 0.04 | 0.00 | 0.037, 0.037, 0.043 |
| gpu_submit_to_completion_ms_mean | 3 | 2.58 | 2.52 | 2.65 | 0.07 | 2.575, 2.515, 2.647 |
| pty_throughput_mib_s | 3 | 77.35 | 76.28 | 79.13 | 1.55 | 76.64, 79.13, 76.28 |
| idle_cpu_percent | 3 | 0.01 | 0.00 | 0.01 | 0.01 | 0.01, 0.00, 0.01 |
| rss_peak_mib | 3 | 58.42 | 58.33 | 58.55 | 0.12 | 58.55, 58.33, 58.38 |

status/stage per run:
gpu-1.txt:load: cpu_busy_pct=3 loadavg=6.12 6.16 6.66 waited_s=0 quiet=1
gpu-1.txt:adapter_name=Apple M5 Pro
gpu-1.txt:adapter_backend=Metal
gpu-1.txt:adapter_device_type=IntegratedGpu
gpu-1.txt:hardware_gpu=true
gpu-1.txt:rc=0
gpu-2.txt:load: cpu_busy_pct=2 loadavg=6.11 6.16 6.65 waited_s=0 quiet=1
gpu-2.txt:adapter_name=Apple M5 Pro
gpu-2.txt:adapter_backend=Metal
gpu-2.txt:adapter_device_type=IntegratedGpu
gpu-2.txt:hardware_gpu=true
gpu-2.txt:rc=0
gpu-3.txt:load: cpu_busy_pct=1 loadavg=5.86 6.11 6.63 waited_s=0 quiet=1
gpu-3.txt:adapter_name=Apple M5 Pro
gpu-3.txt:adapter_backend=Metal
gpu-3.txt:adapter_device_type=IntegratedGpu
gpu-3.txt:hardware_gpu=true
gpu-3.txt:rc=0
