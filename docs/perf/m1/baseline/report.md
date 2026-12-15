# Performance results 3063abcd2815 (2026-12-15T02:56:33Z)

- Darwin 27.2.1 arm64, Apple M5 Pro, 15 cpus, 25769803776 bytes RAM, power: Now drawing from 'AC Power'
- rustc 1.100.1 (20ddd0171 2026-11-25), release (cargo build --release --locked), lock a4bdb2831266, dirty tracked files: 0
- renderer class: hardware; gpu: {'adapter': 'Apple M5 Pro', 'backend': 'Metal', 'driver': None, 'hardware': True}; refresh Hz: None
- mode: standalone (embedded runtime) and headless service, measured separately by row; fixture: pty_bytes=200000000;panes=1,4,16,50;samples=3

| workload | status | owner | unit | n | p50 | p95 | p99 | stdev |
|---|---|---|---|---|---|---|---|---|
| agent_update_load | unsupported | n/a | | | | | | pending the F07 agent/service client contract |
| atlas_pressure_rebuild | unsupported | n/a | | | | | | atlas occupancy/rebuild counters are not exported by seyal-term |
| battery_proxy | unsupported | n/a | | | | | | needs on-battery runs with powermetrics/energy counters |
| ctl_roundtrip | ok | seyalctl process + seyald (client spawn is included; not a pure IPC latency) | ms | 3 | 5.40 | 6.42 | 6.42 | 1.00 |
| gpu_default_vs_high_performance | unsupported | n/a | | | | | | adapter choice is not selectable from outside gpu.rs; needs a benchmark switch |
| gpu_encode_submit | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 0.04 | 0.05 | 0.05 | 0.01 |
| gpu_frame_cpu | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 1.92 | 1.93 | 1.93 | 0.03 |
| gpu_row_build_upload | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 1.86 | 1.89 | 1.89 | 0.03 |
| gpu_submit_to_completion | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 1.62 | 1.76 | 1.76 | 0.14 |
| idle_redraw_wakeups | unsupported | n/a | | | | | | needs a windowed run with a redraw/wakeup counter |
| image_rendering | unsupported | n/a | | | | | | needs a deterministic image fixture in the renderer bench |
| input_to_present_latency | unsupported | n/a | | | | | | needs a visible-present timestamp hook in seyal-term (windowed client); headless --bench cannot prove it |
| leak_detection | unsupported | n/a | | | | | | no leak detector in the harness; use make soak |
| pty_child_exit | ok | seyal-core Session (embedded PTY + VT engine) | ms | 3 | 2016.90 | 2048.00 | 2048.00 | 21.12 |
| pty_marker_visible | ok | seyal-core Session (embedded PTY + VT engine) | ms | 3 | 2016.90 | 2048.00 | 2048.00 | 21.12 |
| pty_throughput | ok | seyal-core Session (embedded PTY + VT engine) | mib_s | 3 | 94.57 | 95.00 | 95.00 | 0.98 |
| resize_latency | unsupported | n/a | | | | | | needs a windowed client |
| row_upload_bytes | unsupported | n/a | | | | | | upload bytes are not exported (only row build/upload time in --bench) |
| scale_16_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 18160.00 | 18160.00 | 18160.00 | 0.00 |
| scale_16_panes_service_rss | ok | seyald | kib | 1 | 13168.00 | 13168.00 | 13168.00 | 0.00 |
| scale_1_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 1136.00 | 1136.00 | 1136.00 | 0.00 |
| scale_1_panes_service_rss | ok | seyald | kib | 1 | 8960.00 | 8960.00 | 8960.00 | 0.00 |
| scale_4_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 4544.00 | 4544.00 | 4544.00 | 0.00 |
| scale_4_panes_service_rss | ok | seyald | kib | 1 | 10000.00 | 10000.00 | 10000.00 | 0.00 |
| scale_50_panes_children_rss | ok | pane child processes (direct children of seyald) | kib | 1 | 56864.00 | 56864.00 | 56864.00 | 0.00 |
| scale_50_panes_service_rss | ok | seyald | kib | 1 | 21568.00 | 21568.00 | 21568.00 | 0.00 |
| service_backed_terminal | unsupported | n/a | | | | | | needs F07 (service client split); only the headless runtime is compared today |
| service_startup | ok | seyald (spawn to answering --status; includes the 10 ms poll) | ms | 3 | 12.51 | 13.74 | 13.74 | 1.11 |
| software_renderer | unsupported | n/a | | | | | | no software adapter run is wired; --bench requires a hardware adapter |
| ssh_output | unsupported | n/a | | | | | | needs an authorized synthetic SSH target and the F10 remote path |
| term_rss_peak | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | mib | 3 | 65.73 | 65.88 | 65.88 | 0.11 |
| term_startup_ready | ok | seyal-term headless bench (CPU build/submit and GPU completion; not visible latency) | ms | 3 | 81.11 | 81.33 | 81.33 | 0.29 |
