# Comparison (investigation threshold 10%, report only)

| metric | unit | base p50 | cand p50 | diff | % | n | noise (cv%) | verdict |
|---|---|---|---|---|---|---|---|---|
| agent_update_load | | | | | | | | not comparable (unsupported/unsupported) |
| atlas_pressure_rebuild | | | | | | | | not comparable (unsupported/unsupported) |
| battery_proxy | | | | | | | | not comparable (unsupported/unsupported) |
| ctl_roundtrip | ms | 5.40 | 5.20 | -0.20 | -3.7 | 3/3 | 18.4/5.3 noisy | within threshold (better) |
| gpu_default_vs_high_performance | | | | | | | | not comparable (unsupported/unsupported) |
| gpu_encode_submit | ms | 0.04 | 0.04 | -0.00 | -4.9 | 3/3 | 13.8/15.7 noisy | within threshold (better) |
| gpu_frame_cpu | ms | 1.92 | 1.80 | -0.11 | -6.0 | 3/3 | 1.4/1.3 | within threshold (better) |
| gpu_row_build_upload | ms | 1.86 | 1.76 | -0.10 | -5.4 | 3/3 | 1.4/1.5 | within threshold (better) |
| gpu_submit_to_completion | ms | 1.62 | 1.56 | -0.06 | -3.7 | 3/3 | 8.6/6.2 noisy | within threshold (better) |
| idle_redraw_wakeups | | | | | | | | not comparable (unsupported/unsupported) |
| image_rendering | | | | | | | | not comparable (unsupported/unsupported) |
| input_to_present_latency | | | | | | | | not comparable (unsupported/unsupported) |
| leak_detection | | | | | | | | not comparable (unsupported/unsupported) |
| pty_child_exit | ms | 2016.90 | 2020.80 | +3.90 | +0.2 | 3/3 | 1.0/0.4 | within threshold (worse) |
| pty_marker_visible | ms | 2016.90 | 2018.30 | +1.40 | +0.1 | 3/3 | 1.0/0.4 | within threshold (worse) |
| pty_throughput | mib_s | 94.57 | 94.39 | -0.18 | -0.2 | 3/3 | 1.0/0.4 | within threshold (worse) |
| resize_latency | | | | | | | | not comparable (unsupported/unsupported) |
| row_upload_bytes | | | | | | | | not comparable (unsupported/unsupported) |
| scale_16_panes_children_rss | kib | 18160.00 | 18176.00 | +16.00 | +0.1 | 1/1 | 0.0/0.0 | within threshold (worse) |
| scale_16_panes_service_rss | kib | 13168.00 | 13616.00 | +448.00 | +3.4 | 1/1 | 0.0/0.0 | within threshold (worse) |
| scale_1_panes_children_rss | kib | 1136.00 | 1136.00 | +0.00 | +0.0 | 1/1 | 0.0/0.0 | within threshold (better) |
| scale_1_panes_service_rss | kib | 8960.00 | 9584.00 | +624.00 | +7.0 | 1/1 | 0.0/0.0 | within threshold (worse) |
| scale_4_panes_children_rss | kib | 4544.00 | 4544.00 | +0.00 | +0.0 | 1/1 | 0.0/0.0 | within threshold (better) |
| scale_4_panes_service_rss | kib | 10000.00 | 10480.00 | +480.00 | +4.8 | 1/1 | 0.0/0.0 | within threshold (worse) |
| scale_50_panes_children_rss | kib | 56864.00 | 56800.00 | -64.00 | -0.1 | 1/1 | 0.0/0.0 | within threshold (better) |
| scale_50_panes_service_rss | kib | 21568.00 | 22192.00 | +624.00 | +2.9 | 1/1 | 0.0/0.0 | within threshold (worse) |
| service_backed_terminal | | | | | | | | not comparable (unsupported/unsupported) |
| service_startup | ms | 12.51 | 32.76 | +20.25 | +161.8 | 3/3 | 8.8/8.1 noisy | investigate (worse) |
| software_renderer | | | | | | | | not comparable (unsupported/unsupported) |
| ssh_output | | | | | | | | not comparable (unsupported/unsupported) |
| term_rss_peak | mib | 65.73 | 66.58 | +0.85 | +1.3 | 3/3 | 0.2/0.1 | within threshold (worse) |
| term_startup_ready | ms | 81.11 | 92.18 | +11.08 | +13.7 | 3/3 | 0.4/2.1 | investigate (worse) |
