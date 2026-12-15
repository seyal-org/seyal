use super::*;

pub(super) fn run_bench() -> Result<(), String> {
    let startup = Instant::now();
    let mut device_ready = startup;
    let (mut painter, info, hardware) =
        pollster::block_on(gpu::create_headless_with_device_ready(|| {
            device_ready = Instant::now();
        }))?;
    if !hardware {
        return Err(format!(
            "adapter {:?} is not a hardware GPU",
            info.device_type
        ));
    }
    let (cols, rows) = (200, 60);
    let (width, height) = painter.resize_to_grid(cols, rows, 1.0);
    let renderer_ready = Instant::now();
    let probe_args = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        "printf 'Seyal GPU session render\\n'".to_owned(),
    ];
    let mut probe = Session::spawn(&probe_args, cols, rows, || {})
        .map_err(|e| format!("start renderer smoke shell: {e}"))?;
    let probe_deadline = Instant::now() + Duration::from_secs(10);
    let probe_marker = "Seyal GPU session render";
    loop {
        let snapshot = probe.snapshot();
        if snapshot.exited && screen_contains(&snapshot.screen, probe_marker) {
            break;
        }
        if snapshot.exited && probe.exit_status().is_some_and(|status| status != 0) {
            return Err("renderer smoke shell failed".into());
        }
        if Instant::now() >= probe_deadline {
            return Err("renderer smoke shell marker did not arrive within 10 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if probe.exit_status() != Some(0) {
        return Err("renderer smoke shell failed".into());
    }
    let probe_screen = probe.snapshot().screen;
    let pty_ready = Instant::now();
    let probe_rows = (0..probe_screen.rows.len()).collect::<Vec<_>>();
    painter.upload_rows(&probe_screen, &probe_rows);
    let target = painter.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("terminal benchmark target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: painter.format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let probe_submission = painter.render(&view, (width, height), &probe_screen, true)?;
    painter
        .device()
        .poll(wgpu::PollType::Wait {
            submission_index: Some(probe_submission),
            timeout: Some(Duration::from_secs(10)),
        })
        .map_err(|e| e.to_string())?;
    let mut screen = bench_screen(cols, rows);
    let all_rows = (0..rows as usize).collect::<Vec<_>>();
    painter.upload_rows(&screen, &all_rows);
    let startup_ready = Instant::now();
    let mut cpu_ms = Vec::new();
    let mut completion_ms = Vec::new();
    let mut upload_ms = Vec::new();
    let mut encode_submit_ms = Vec::new();
    for frame in 0..16 {
        if frame > 0 {
            for row in &mut screen.rows {
                for cell in row {
                    cell.fg = if frame % 2 == 0 {
                        seyal_protocol::screen::Rgb(230, 232, 245)
                    } else {
                        seyal_protocol::screen::Rgb(185, 205, 255)
                    };
                }
            }
        }
        let start = Instant::now();
        let upload_start = Instant::now();
        painter.upload_rows(&screen, &all_rows);
        let upload = upload_start.elapsed();
        let render_start = Instant::now();
        let submission = painter.render(&view, (width, height), &screen, true)?;
        let render = render_start.elapsed();
        let cpu = start.elapsed();
        let gpu_start = Instant::now();
        painter
            .device()
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(10)),
            })
            .map_err(|e| e.to_string())?;
        if frame >= 2 {
            cpu_ms.push(cpu.as_secs_f64() * 1000.0);
            upload_ms.push(upload.as_secs_f64() * 1000.0);
            encode_submit_ms.push(render.as_secs_f64() * 1000.0);
            completion_ms.push(gpu_start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let (ui_cpu, ui_total) = ui_overhead(&mut painter, &view, (width, height), &screen)?;
    println!("ui_cpu_overhead_ms={ui_cpu:.3}");
    println!("ui_completed_overhead_ms={ui_total:.3}");
    let transfer_start = Instant::now();
    const PTY_BENCH_BYTES: usize = 200_000_000;
    let command = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        format!(
            "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c {PTY_BENCH_BYTES}; printf '\\n__SEYAL_PTY_BENCH_DONE__\\n'"
        ),
    ];
    let mut transfer_session = Session::spawn(&command, 80, 24, || {})
        .map_err(|e| format!("start PTY throughput command: {e}"))?;
    let transfer_marker = "__SEYAL_PTY_BENCH_DONE__";
    let mut last_generation = transfer_session.snapshot().generation;
    loop {
        last_generation = transfer_session.wait_change(last_generation, Duration::from_millis(50));
        let snapshot = transfer_session.snapshot();
        if snapshot.exited && screen_contains(&snapshot.screen, transfer_marker) {
            break;
        }
        if snapshot.exited
            && transfer_session
                .exit_status()
                .is_some_and(|status| status != 0)
        {
            return Err("PTY throughput command failed".into());
        }
        if transfer_start.elapsed() > Duration::from_secs(120) {
            return Err("PTY throughput command exceeded 120 seconds".into());
        }
    }
    let exit_code = transfer_session.exit_status();
    if exit_code != Some(0) {
        return Err(format!(
            "PTY throughput command failed with exit status {:?}",
            exit_code
        ));
    }
    let transfer_seconds = transfer_start.elapsed().as_secs_f64();
    let throughput_mib = PTY_BENCH_BYTES as f64 / transfer_seconds / (1024.0 * 1024.0);
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    println!("adapter_name={}", info.name);
    println!("adapter_backend={:?}", info.backend);
    println!("adapter_device_type={:?}", info.device_type);
    println!("hardware_gpu=true");
    for (key, start, end) in [
        ("startup_ms", startup, startup_ready),
        ("startup_gpu_device_ms", startup, device_ready),
        ("startup_renderer_ms", device_ready, renderer_ready),
        ("startup_pty_probe_ms", renderer_ready, pty_ready),
        ("startup_initial_render_ms", pty_ready, startup_ready),
    ] {
        println!("{key}={:.3}", (end - start).as_secs_f64() * 1000.0);
    }
    println!("session_snapshot_rendered=true");
    println!("full_redraw_cells={}", cols as u32 * rows as u32);
    println!("full_redraw_target={width}x{height}");
    println!("frame_cpu_ms_mean={:.3}", mean(&cpu_ms));
    println!("frame_row_build_upload_ms_mean={:.3}", mean(&upload_ms));
    println!("frame_encode_submit_ms_mean={:.3}", mean(&encode_submit_ms));
    println!(
        "gpu_submit_to_completion_ms_mean={:.3}",
        mean(&completion_ms)
    );
    println!("pty_source_payload_bytes={PTY_BENCH_BYTES}");
    println!("pty_session_cols=80");
    println!("pty_session_rows=24");
    println!("pty_throughput_mib_s={throughput_mib:.2}");
    let idle = sample_process_usage(Duration::from_millis(500))?;
    println!("idle_cpu_percent={:.2}", idle.0);
    println!("rss_peak_mib={:.2}", idle.1 as f64 / (1024.0 * 1024.0));
    Ok(())
}

fn ui_overhead(
    painter: &mut GpuPainter,
    view: &wgpu::TextureView,
    size: (u32, u32),
    screen: &Screen,
) -> Result<(f64, f64), String> {
    let mut app = App::with_runtime(None, Runtime::new());
    app.overlay = Overlay::Palette;
    app.filtered = app
        .actions
        .iter()
        .filter(|action| action_matches(action, "pane"))
        .cloned()
        .collect();
    app.query = "pane".into();
    app.workspace = "workspace".into();
    app.tab = "tab-1".into();
    app.focused = "pane-1".into();
    let tabs: Vec<_> = (1..=5)
        .map(|i| json!({"id":format!("tab-{i}"),"name":format!("Session {i}")}))
        .collect();
    app.last_layout = json!({"model":{"active_workspace":0,"workspaces":[
        {"id":"workspace","name":"Workspace","tabs":tabs}
    ]}});
    let (width, height) = (size.0 as f32, size.1 as f32);
    let toolbar = Toolbar::new(&app, width);
    let colors = ChromeColors::new(screen.background, false);
    let mut underlay = UiScene::default();
    chrome::card(
        &mut underlay,
        [8.0, 52.0, width - 16.0, height - 60.0],
        colors,
        chrome::rgb(screen.background),
        true,
    );
    let pane = PaneView {
        pane: app.focused.clone(),
        session: String::new(),
        rect: [0.0, 0.0, 1.0, 1.0],
    };
    chrome::header(
        &mut underlay,
        &app,
        &pane,
        [8.0, 52.0, width - 16.0, 29.0],
        "Shell",
        Some("~"),
        colors,
    );

    // Time paired batches on the same target. Warm each pipeline and atlas
    // before collecting samples, then include a changed selection per frame.
    let empty = UiScene::default();
    let mut totals = [[0.0; 2]; 2];
    let mut samples = [0; 2];
    for enabled in [false, true, true, false] {
        let example = usize::from(enabled);
        painter.set_underlay(if enabled { &underlay } else { &empty }, 1.0);
        for frame in 0..18 {
            let start = Instant::now();
            let mut chrome = UiScene::default();
            if enabled {
                app.selected = frame % 5;
                toolbar.draw(&mut chrome, &app, width, colors);
                draw_overlay(&app, &mut chrome, width, height);
            }
            painter.set_ui(&chrome, 1.0);
            let submission = painter.render(view, size, screen, true)?;
            let cpu = start.elapsed();
            painter
                .device()
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(submission),
                    timeout: Some(Duration::from_secs(10)),
                })
                .map_err(|e| e.to_string())?;
            if frame >= 2 {
                totals[example][0] += cpu.as_secs_f64() * 1000.0;
                totals[example][1] += start.elapsed().as_secs_f64() * 1000.0;
                samples[example] += 1;
            }
        }
    }
    let delta = |metric: usize| {
        (totals[1][metric] / f64::from(samples[1]) - totals[0][metric] / f64::from(samples[0]))
            .max(0.0)
    };
    Ok((delta(0), delta(1)))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn sample_process_usage(interval: Duration) -> Result<(f64, u64), String> {
    use std::mem::MaybeUninit;
    fn usage() -> Result<libc::rusage, String> {
        let mut value = MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: `value` is valid for writes of one rusage; getrusage initializes it on success.
        let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, value.as_mut_ptr()) };
        if result != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // SAFETY: successful getrusage initialized the complete structure above.
        Ok(unsafe { value.assume_init() })
    }
    #[allow(
        clippy::unnecessary_cast,
        reason = "timeval field widths vary by platform"
    )]
    fn micros(t: libc::timeval) -> i64 {
        t.tv_sec as i64 * 1_000_000 + t.tv_usec as i64
    }
    let before = usage()?;
    std::thread::sleep(interval);
    let after = usage()?;
    let elapsed = (micros(after.ru_utime) - micros(before.ru_utime) + micros(after.ru_stime)
        - micros(before.ru_stime)) as f64;
    let percent = elapsed / (interval.as_secs_f64() * 1_000_000.0) * 100.0;
    // macOS reports bytes and Linux reports KiB.
    #[cfg(target_os = "macos")]
    let rss = after.ru_maxrss as u64;
    #[cfg(target_os = "linux")]
    let rss = after.ru_maxrss as u64 * 1024;
    Ok((percent, rss))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn sample_process_usage(_interval: Duration) -> Result<(f64, u64), String> {
    Err("idle CPU and RSS sampling is supported on macOS and Linux".into())
}

pub(super) fn screen_contains(screen: &Screen, needle: &str) -> bool {
    let text = screen
        .rows
        .iter()
        .flat_map(|row| row.iter().map(|cell| cell.text.as_str()))
        .collect::<String>();
    text.contains(needle)
}

fn bench_screen(cols: u16, rows: u16) -> Screen {
    use seyal_protocol::screen::{BOLD, Cell, ITALIC, Rgb, STRIKE, UNDERLINE, WIDE};
    const ASCII: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789+-*/=()[]{}<>!?";
    Screen {
        cols,
        background: Rgb(15, 17, 32),
        foreground: Rgb(230, 232, 245),
        cursor: Some(seyal_protocol::screen::Cursor { x: 5, y: 5 }),
        cursor_blink: true,
        rows: (0..rows)
            .map(|y| {
                (0..cols)
                    .map(|x| {
                        let column = x as usize % 48;
                        let wide_continuation = column == 9 || column == 25;
                        let wide_glyph = column == 8 || column == 24;
                        let text = if wide_continuation {
                            String::new()
                        } else if column == 8 {
                            "🦀".into()
                        } else if column == 24 {
                            "界".into()
                        } else {
                            char::from(ASCII[(x as usize + y as usize) % ASCII.len()]).to_string()
                        };
                        let mut flags = 0;
                        if wide_glyph {
                            flags |= WIDE;
                        }
                        if !wide_continuation && x % 19 == 0 {
                            flags |= BOLD;
                        }
                        if !wide_continuation && x % 23 == 0 {
                            flags |= ITALIC;
                        }
                        if !wide_continuation && x % 29 == 0 {
                            flags |= UNDERLINE;
                        }
                        if !wide_continuation && x % 31 == 0 {
                            flags |= STRIKE;
                        }
                        if y == 2 && (5..20).contains(&x) {
                            flags |= seyal_protocol::screen::SELECTED;
                        }
                        Cell {
                            text,
                            fg: Rgb(230, 232, 245),
                            bg: Rgb(15, 17, 32),
                            flags,
                        }
                    })
                    .collect()
            })
            .collect(),
        ..Default::default()
    }
}
