# Performance results 9ce9fe972b6d (2026-12-15T02:57:49Z)

- Darwin 27.2.1 arm64, Apple M5 Pro, 15 cpus, 25769803776 bytes RAM, power: Now drawing from 'AC Power'
- rustc 1.100.1 (20ddd0171 2026-11-25), release (cargo build --release --locked), lock a18556c05dc2, dirty tracked files: 0
- renderer class: hardware; gpu: {'adapter': 'Apple M5 Pro', 'backend': 'Metal', 'driver': None, 'hardware': True}; refresh Hz: None
- mode: standalone (embedded runtime) and headless service, measured separately by row; fixture: pty_bytes=200000000;panes=1,4,16,50;samples=3

| workload | status | owner | unit | n | p50 | p95 | p99 | stdev |
|---|---|---|---|---|---|---|---|---|
| agent_update_load | unsupported | n/a | | | | | | pending the F07 agent/service client contract |
| atlas_pressure_rebuild | unsupported | n/a | | | | | | atlas occupancy/rebuild counters are not exported by seyal-term |
| battery_proxy | unsupported | n/a | | | | | | needs on-battery runs with powermetrics/energy counters |
| ctl_roundtrip | ok | seyalctl process + seyald (client spawn is included; not a pure IPC latency) | ms | 3 | 5.20 | 5.24 | 5.24 | 0.27 |
| gpu_default_vs_high_performance | unsupported | n/a | | | | | | adapter choice is not selectable from outside gpu.rs; needs a benchmark switch |
| gpu_encode_submit | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 0.04 | 0.05 | 0.05 | 0.01 |
| gpu_frame_cpu | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 1.80 | 1.84 | 1.84 | 0.02 |
| gpu_row_build_upload | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 1.76 | 1.80 | 1.80 | 0.03 |
| gpu_submit_to_completion | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 1.56 | 1.63 | 1.63 | 0.10 |
| idle_redraw_wakeups | unsupported | n/a | | | | | | needs a windowed run with a redraw/wakeup counter |
| image_rendering | unsupported | n/a | | | | | | needs a deterministic image fixture in the renderer bench |
| input_to_present_latency | unsupported | n/a | | | | | | needs a visible-present timestamp hook in seyal-term (windowed client); headless --bench cannot prove it |
| leak_detection | unsupported | n/a | | | | | | no leak detector in the harness; use make soak |
| pty_child_exit | ok | seyal-core Session (embedded PTY + VT engine) | ms | 3 | 2020.80 | 2032.10 | 2032.10 | 8.78 |
| pty_marker_visible | ok | seyal-core Session (embedded PTY + VT engine) | ms | 3 | 2018.30 | 2029.50 | 2029.50 | 8.77 |
| pty_throughput | ok | seyal-core Session (embedded PTY + VT engine) | mib_s | 3 | 94.39 | 94.67 | 94.67 | 0.41 |
| resize_latency | unsupported | n/a | | | | | | needs a windowed client |
| row_upload_bytes | unsupported | n/a | | | | | | upload bytes are not exported (only row build/upload time in --bench) |
| scale_16_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 18176.00 | 18176.00 | 18176.00 | 0.00 |
| scale_16_panes_service_rss | ok | seyald | kib | 1 | 13616.00 | 13616.00 | 13616.00 | 0.00 |
| scale_1_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 1136.00 | 1136.00 | 1136.00 | 0.00 |
| scale_1_panes_service_rss | ok | seyald | kib | 1 | 9584.00 | 9584.00 | 9584.00 | 0.00 |
| scale_4_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 4544.00 | 4544.00 | 4544.00 | 0.00 |
| scale_4_panes_service_rss | ok | seyald | kib | 1 | 10480.00 | 10480.00 | 10480.00 | 0.00 |
| scale_50_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 56800.00 | 56800.00 | 56800.00 | 0.00 |
| scale_50_panes_service_rss | ok | seyald | kib | 1 | 22192.00 | 22192.00 | 22192.00 | 0.00 |
| service_backed_terminal | unsupported | n/a | | | | | | needs F07 (service client split); only the headless runtime is compared today |
| service_startup | ok | seyald (spawn to answering --status; includes the 10 ms poll) | ms | 3 | 32.76 | 33.81 | 33.81 | 2.57 |
| software_renderer | unsupported | n/a | | | | | | no software adapter run is wired; --bench requires a hardware adapter |
| ssh_output | unsupported | n/a | | | | | | needs an authorized synthetic SSH target and the F10 remote path |
| term_rss_peak | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | mib | 3 | 66.58 | 66.66 | 66.66 | 0.09 |
| term_startup_ready | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 92.18 | 93.39 | 93.39 | 1.96 |
