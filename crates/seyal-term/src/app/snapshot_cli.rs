use super::gpu::{FrameTexture, UiColor};
use super::panels::{PanelFocus, RunView};
use super::*;
use crate::lock::LockExt;

impl App {
    pub(super) fn render_snapshot(
        &self,
        painter: &mut GpuPainter,
        clock: f32,
    ) -> Result<FrameTexture, String> {
        let screen = self
            .screen
            .as_ref()
            .ok_or("UI composition produced no screen")?;
        painter.set_underlay(&self.underlay, self.scale);
        painter.set_ui(&self.chrome, self.scale);
        painter.set_images(&self.images);
        painter.upload_rows_positioned_animated(
            screen,
            &(0..screen.rows.len()).collect::<Vec<_>>(),
            &self.cell_offsets,
            &self.cell_transforms,
        );
        let now = Instant::now();
        let (popover_progress, popover_opening) = self.popover_progress(now);
        let (popover_raw, _) = self.popover_raw_progress(now);
        painter.render_snapshot_animated(
            self.viewport_size,
            screen,
            FrameAnimation {
                cursor_transform: self.cursor_transform,
                pane_progress: self.pane_progress(now),
                popover_progress,
                popover_opening,
                swap_fade: self.fading_in(),
                popover_origin: self.popover_origin,
                popover_raw,
                popover_drop: self.popover_drop(),
                clock,
            },
        )
    }
}

/// Adds the focused pane to a `pane.*` or `remote.open_session` step that left it out, when the
/// action declares a `pane` (the argumentless ones, `pane.reopen`, refuse it).
pub(super) fn default_pane(app: &App, action: &str, params: &mut Value) {
    if (action.starts_with("pane.") || action == "remote.open_session")
        && params.get("pane").is_none()
        && app.call("actions.describe", json!({"action": action}))["params"]
            .as_str()
            .is_none_or(|p| p.contains("pane"))
    {
        params["pane"] = json!(app.focused);
    }
}

pub(super) fn chord(name: &str) -> Option<(ModifiersState, WinitKey)> {
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<&str> = name.split('+').collect();
    let last = parts.pop()?;
    let mut mods = ModifiersState::empty();
    for part in parts {
        mods |= match part {
            "Cmd" | "Ctrl" if mac => ModifiersState::SUPER,
            "Cmd" | "Ctrl" => ModifiersState::CONTROL,
            "Alt" => ModifiersState::ALT,
            "Shift" => ModifiersState::SHIFT,
            _ => return None,
        };
    }
    let named = |key| Some(WinitKey::Named(key));
    let key = match last {
        "Enter" => named(NamedKey::Enter),
        "Escape" => named(NamedKey::Escape),
        "Tab" => named(NamedKey::Tab),
        "Up" => named(NamedKey::ArrowUp),
        "Down" => named(NamedKey::ArrowDown),
        "Left" => named(NamedKey::ArrowLeft),
        "Right" => named(NamedKey::ArrowRight),
        "Backspace" => named(NamedKey::Backspace),
        "Home" => named(NamedKey::Home),
        "End" => named(NamedKey::End),
        "Space" => named(NamedKey::Space),
        one if one.chars().count() == 1 => {
            Some(WinitKey::Character(one.to_ascii_lowercase().into()))
        }
        _ => None,
    }?;
    Some((mods, key))
}

pub(super) fn run_snapshot_cli(args: &[String]) -> Result<(), String> {
    let mut output = None;
    let mut logical_size = (1280u32, 800u32);
    let mut scale = 1.0f32;
    let mut script_path = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--size" => {
                index += 1;
                let value = args.get(index).ok_or("--size needs WIDTHxHEIGHT")?;
                let (w, h) = value.split_once('x').ok_or("--size needs WIDTHxHEIGHT")?;
                logical_size = (
                    w.parse().map_err(|_| "invalid width")?,
                    h.parse().map_err(|_| "invalid height")?,
                );
            }
            "--scale" => {
                index += 1;
                scale = args
                    .get(index)
                    .ok_or("--scale needs a number")?
                    .parse()
                    .map_err(|_| "invalid scale")?;
                if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
                    return Err("scale must be between 0.5 and 4".into());
                }
            }
            "--script" => {
                index += 1;
                script_path = Some(args.get(index).ok_or("--script needs a path")?.clone());
            }
            value if value.starts_with('-') => {
                return Err(format!("unknown snapshot option: {value}"));
            }
            value if output.is_none() => output = Some(value.to_owned()),
            value => return Err(format!("unexpected argument: {value}")),
        }
        index += 1;
    }
    let output = output.ok_or("usage: seyal-term --snapshot <out.png> [--size 1280x800] [--scale 2] [--script steps.json] (reads no config file unless SEYAL_CONFIG names one)")?;
    let width = (logical_size.0 as f32 * scale).round() as u32;
    let height = (logical_size.1 as f32 * scale).round() as u32;
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err("snapshot dimensions must be 1..4096 pixels".into());
    }
    let script: Vec<Value> = if let Some(path) = script_path {
        serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| format!("invalid script: {e}"))?
    } else {
        Vec::new()
    };
    // In memory unless the capture script names a private directory (`SEYAL_SNAPSHOT_STATE`):
    // what Core keeps on disk (a pane's kubeconfig front file, the record of remote activity)
    // needs one.
    let state = std::env::var_os("SEYAL_SNAPSHOT_STATE")
        .filter(|dir| !dir.is_empty())
        .map(|dir| std::path::PathBuf::from(dir).join("layout.json"));
    let mut app = App::with_runtime(
        None,
        state.map_or_else(Runtime::new, |file| Runtime::with_state(Some(file))),
    );
    // A window hears Core's events while a script waits; so does a capture.
    let mut events = app.rt.events();
    let mut events_after = 0u64;
    let mut clock_at: Option<Duration> = None;
    let mut created_workspace: Option<String> = None;
    // Screenshots must not depend on the machine's terminal config or appearance.
    app.call("theme.apply", json!({"name":"app"}));
    app.call(
        "settings.set",
        json!({"key":"ui.appearance","value":"dark"}),
    );
    app.viewport_size = (width, height);
    app.snapshot_mode = true;
    app.scale = scale;
    app.animations = false;
    app.reduced_motion = true;
    app.os_reduced_motion = true;
    app.setup_layout();
    let pane = app.focused.clone();
    let initial_pane = pane.clone();
    app.rt
        .call(
            "pane.restore",
            json!({"pane":pane,"argv":["/bin/sh","-i"],"cols":80,"rows":24}),
        )
        .map_err(|e| e.message)?;
    app.refresh_layout();
    // A capture reads no config file, so it never depends on the machine it runs on. With
    // SEYAL_CONFIG set it reads that file as a live window reads its own, over the defaults
    // above, so a capture can show what a person with that file sees.
    if std::env::var_os("SEYAL_CONFIG").is_some() {
        app.rt
            .call("config.reload", json!({}))
            .map_err(|e| format!("SEYAL_CONFIG: {}", e.message))?;
        // The window's launch shows the first problem of the file on the status line.
        app.config_note();
    }
    // Same font resolution as the live window (setting, else terminal config, else defaults), so
    // snapshots show what users see. `SEYAL_SNAPSHOT_FONT` pins a family for deterministic tests.
    app.settings();
    if let Ok(family) = std::env::var("SEYAL_SNAPSHOT_FONT") {
        app.font_size = 14.0;
        app.font_family = family;
        app.font_fallback.clear();
    }
    app.font_italic = false;
    app.font_ligatures = false;
    app.line_height = 1.0;
    app.themed_sessions.clear();
    app.cursor_style = CursorStyle::Block;
    app.cursor_blink_setting = false;
    app.force_dirty = true;
    let (mut painter, info, _) =
        pollster::block_on(create_headless()).map_err(|error| format!("no GPU: {error}"))?;
    if let Ok(font) = std::env::var("SEYAL_SNAPSHOT_UI_FONT") {
        app.ui_font = font;
    }
    painter.set_ui_font(&app.ui_font);
    // The same text zoom as a live window: points grow, the terminal keeps its own size.
    let zoom = app.ui_zoom();
    app.device_scale = scale;
    let scale = scale * zoom;
    app.scale = scale;
    painter.set_font_size(app.font_size / zoom);
    painter.set_font_options(
        app.font_family.clone(),
        app.font_fallback.clone(),
        app.font_italic,
        false,
        app.line_height,
    );
    app.cell = painter.resize_viewport(width, height, scale);
    eprintln!(
        "snapshot GPU adapter: {} ({:?})",
        info.name, info.device_type
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.force_dirty = true;
        app.sync();
        let prompt_visible = app
            .views
            .iter()
            .find(|view| view.pane == app.focused)
            .and_then(|view| app.rt.screen(&view.session))
            .is_some_and(|(screen, _)| {
                screen
                    .rows
                    .iter()
                    .any(|row| row.iter().any(|cell| !cell.text.trim().is_empty()))
            });
        if prompt_visible {
            break;
        }
        if Instant::now() >= deadline {
            return Err("shell prompt did not appear within 10 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if let Some(session) = app
        .views
        .iter()
        .find(|view| view.pane == app.focused)
        .map(|view| view.session.clone())
    {
        let _ = app.rt.call(
            "session.type_text",
            json!({"session":session,"text":"export PS1='seyal$ '; clear\n"}),
        );
        let prompt_deadline = Instant::now() + Duration::from_secs(5);
        let stable_prompt = loop {
            let stable_prompt = app
                .views
                .iter()
                .find(|view| view.pane == app.focused)
                .and_then(|view| app.rt.screen(&view.session))
                .is_some_and(|(screen, _)| screen_contains(&screen, "seyal$"));
            if stable_prompt {
                break true;
            }
            if Instant::now() >= prompt_deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        if !stable_prompt {
            return Err("normalized shell prompt did not appear within 5 seconds".into());
        }
        app.force_dirty = true;
        app.sync();
    }
    let last_frame = Arc::new(Mutex::new(app.render_snapshot(&mut painter, 0.0)?));
    let capture_frame = last_frame.clone();
    let capture_device = painter.device().clone();
    let capture_queue = painter.queue().clone();
    let runtime = app
        .rt
        .local()
        .ok_or("snapshot mode needs its own runtime")?
        .clone();
    register_screenshot(&runtime, move |request| {
        let frame = capture_frame
            .locked()
            .readback(&capture_device, &capture_queue);
        let window = json!({
            "display": null, "position": null, "size": {"width": width, "height": height},
            "scale": scale, "focused": false, "occluded": false,
        });
        request.complete(frame, window, "offscreen");
        Ok(())
    })
    .map_err(|failure| failure.message)?;
    let snapshot_socket = SnapshotSocket::start(runtime)?;
    for (step_index, step) in script.iter().enumerate() {
        if let Some(kind) = step["mouse"].as_str() {
            let (x, y) = match step["target"].as_str() {
                Some("active_tab_close") => {
                    let toolbar = Toolbar::new(&app, app.geometry().viewport[2]);
                    let [x, y, w, h] = toolbar
                        .control_rect(&Tool::TabClose(app.tab.clone()))
                        .ok_or("the active tab has no visible close button")?;
                    (f64::from(x + w / 2.0), f64::from(y + h / 2.0))
                }
                Some(target) => return Err(format!("unknown mouse target {target}")),
                None => (
                    step["x"].as_f64().ok_or("mouse step needs x")?,
                    step["y"].as_f64().ok_or("mouse step needs y")?,
                ),
            };
            let mut held = ModifiersState::empty();
            for name in step["mods"].as_array().into_iter().flatten() {
                match name.as_str().unwrap_or("") {
                    "cmd" => held |= ModifiersState::SUPER,
                    "ctrl" => held |= ModifiersState::CONTROL,
                    "shift" => held |= ModifiersState::SHIFT,
                    "alt" => held |= ModifiersState::ALT,
                    other => return Err(format!("unknown modifier {other}")),
                }
            }
            app.modifiers = held;
            app.move_pointer((x * f64::from(scale), y * f64::from(scale)));
            match kind {
                "wheel" => {
                    use winit::event::MouseScrollDelta;
                    let delta = if let Some(lines) = step["lines"].as_f64() {
                        MouseScrollDelta::LineDelta(0.0, lines as f32)
                    } else {
                        let pixels = step["pixels"]
                            .as_f64()
                            .ok_or("wheel needs lines or pixels")?;
                        MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
                            0.0,
                            pixels * f64::from(scale),
                        ))
                    };
                    app.wheel(delta);
                }
                "right" if app.cx_right_press() => {}
                "right" => app.open_workspace_row_menu(),
                "down" if app.link_modifier_held() => app.press_with_modifier(),
                "down" => {
                    if !app.composer_press()
                        && !app.command_press()
                        && !app.cx_press()
                        && !app.activate_toolbar_at_pointer()
                        && !app.panel_click_at_pointer()
                        && !app.begin_float_drag()
                        && !app.begin_divider_drag()
                        && !app.begin_pane_drag_at_pointer()
                    {
                        app.recovery_press();
                    }
                }
                "move" if app.panels.review.drag.is_some() => app.review_drag_moved(),
                "move" if app.composer_drag() => {}
                "move" if app.tab_drag.is_some() => app.update_tab_drag(),
                "move" if app.resize_drag.is_some() => app.update_divider_drag(),
                "move" if app.float_drag.is_some() => app.update_float_drag(),
                "move" if app.pane_drag.is_some() => app.update_pane_drag_at_pointer(),
                "move" if app.cx_open() => app.cx_hover(),
                "move" => {
                    app.update_hover_link();
                    app.command_hover_moved();
                }
                "up" if app.review_drag_release() => app.composer_release(),
                "up" if app.tab_drag.is_some() => app.finish_tab_drag(),
                "up" if app.resize_drag.is_some() => app.end_divider_drag(),
                "up" if app.float_drag.is_some() => app.end_float_drag(),
                "up" => app.finish_pane_drag_at_pointer(),
                _ => return Err(format!("unknown mouse event {kind}")),
            }
            if step["mods_after"].as_bool() != Some(true) {
                app.modifiers = ModifiersState::empty();
            }
        } else if let Some(path) = step["drop"].as_str() {
            // Files dragged over and dropped at a point of the window.
            let x = step["x"].as_f64().ok_or("drop step needs x")? * scale as f64;
            let y = step["y"].as_f64().ok_or("drop step needs y")? * scale as f64;
            app.move_pointer((x, y));
            if step["hover_only"].as_bool() == Some(true) {
                app.drop_hover();
            } else {
                app.drop_hover();
                app.dropped_file(std::path::Path::new(path));
            }
        } else if let Some(check) = step.get("assert_pane_text") {
            // The text of the pane at this position in the tab: it has or lacks a string.
            app.refresh_layout();
            let (index, session) = if check["pane"] == "focused" {
                (
                    usize::MAX,
                    app.active_session()
                        .ok_or("assert_pane_text needs a focused session")?
                        .to_owned(),
                )
            } else {
                let index = check["pane"]
                    .as_u64()
                    .ok_or("assert_pane_text needs pane")? as usize;
                let session = app
                    .views
                    .get(index)
                    .map(|view| view.session.clone())
                    .ok_or_else(|| format!("no pane {index}"))?;
                (index, session)
            };
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let screen = app.rt.screen(&session).map(|(screen, _)| screen);
                let has = |key: &str| {
                    check[key].as_str().map(|needle| {
                        screen
                            .as_ref()
                            .is_some_and(|screen| screen_contains(screen, needle))
                    })
                };
                let ok = has("contains").unwrap_or(true) && !has("absent").unwrap_or(false);
                if ok {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(format!("pane {index} text does not match {check}"));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        } else if let Some(fixture) = step.get("recently_closed_scene") {
            pick::recently_closed::scenes::apply(&mut app, fixture).map_err(|e| e.to_string())?;
        } else if step["command_menu"].as_bool() == Some(true) {
            // The newest command's strip with the Copy Output dropdown open.
            app.command_menu_script()?;
        } else if let Some(open) = step.get("output_view") {
            // Open Output for the chosen or last command, with a find, scroll or selection.
            app.output_script(open)?;
        } else if let Some(action) = step["open_form"].as_str() {
            // The form an action opens from a menu or the palette (the same path for both). A
            // `key` names one variant of the command (`workspace.defaults#Workspace Colour…`).
            if let Some(key) = step["key"].as_str() {
                let row = json!({"name": action, "title": action, "key": key, "params": "{}"});
                app.set_overlay(Overlay::Palette);
                app.start_palette_action(action.to_owned(), &row, false);
            } else {
                app.open_palette_for(action);
            }
            app.settle_palette();
        } else if let Some(kind) = step["menu_scene"].as_str() {
            // A pod's, a run's or a closed item's menu, for a row the scene makes up.
            let menu = match kind {
                "pod" => crate::app::panel_ctl::row_menu::pod_menu("cache-0", 1),
                _ => crate::app::panel_ctl::row_menu::run_menu("run-1", "Write login tests", true),
            };
            app.open_window_menu(menu);
            app.settle_palette();
        } else if let Some(open) = step["open_confirm"].as_object() {
            // The question an action asks, as the palette would reach it.
            let action = open.get("action").and_then(Value::as_str).unwrap_or("");
            let mut params = open.get("params").cloned().unwrap_or_else(|| json!({}));
            if params["pane"] == "focused" {
                params["pane"] = json!(app.focused);
            }
            app.open_confirm(action, params);
        } else if let Some(text) = step["confirm_type"].as_str() {
            if let Some(card) = app.confirm.as_mut() {
                let _ = card.type_text(text);
                app.force_dirty = true;
            }
        } else if let Some(refusal) = step["worktree_refused"].as_object() {
            // Core's refusal to remove a worktree with changes, replayed to show the question.
            app.worktree_retry = refusal.get("params").cloned();
            let message = refusal.get("message").cloned().unwrap_or(Value::Null);
            app.worktree_removed(&json!({"error":{"code":"git","message":message}}));
        } else if let Some(button) = step["confirm_click"].as_str() {
            // A mouse click on the middle of a button of the confirmation card.
            let layout = app.confirm_layout().ok_or("no confirmation card is open")?;
            let [x, y, w, h] = if button == "cancel" {
                layout.cancel
            } else {
                layout.accept
            };
            app.move_pointer((
                f64::from(x + w / 2.0) * f64::from(scale),
                f64::from(y + h / 2.0) * f64::from(scale),
            ));
            app.confirm_hover();
            app.confirm_click();
        } else if let Some(agent) = step["open_run_of"].as_str() {
            // The right panel's run Summary for this agent, as opening it from the sidebar does.
            let got = app.call("agent.get", json!({"agent": agent}));
            let run = got["run_id"]
                .as_str()
                .or_else(|| got["run"]["id"].as_str())
                .ok_or_else(|| format!("no run of {agent}: {got}"))?
                .to_owned();
            app.open_run_changes(&run);
        } else if step["away_card"].as_bool() == Some(true) {
            // The card "While you were away", as it opens after a long gap.
            app.away_open_for_capture(Duration::from_secs(134 * 60));
        } else if let Some(kind) = step["reports_card"].as_str() {
            // The one question about agent reports, for this agent kind.
            app.confirm = Some(agent_reports::card(kind));
            app.set_overlay(Overlay::Confirm);
            app.force_dirty = true;
        } else if step["shortcut_update"].as_bool() == Some(true) {
            app.show_shortcut_update(Instant::now());
            app.sync();
        } else if let Some(chord) = step["inspect_key"].as_str() {
            let (mods, key) = commands::parse_chord(chord).ok_or("inspect_key needs a chord")?;
            let keys::Key::Char(character) = key else {
                return Err("inspect_key needs a character".into());
            };
            let pressed = WinitKey::Character(character.to_string().into());
            app.modifiers = ModifiersState::empty();
            for (on, flag) in [
                (mods.ctrl, ModifiersState::CONTROL),
                (mods.alt, ModifiersState::ALT),
                (mods.shift, ModifiersState::SHIFT),
                (mods.logo, ModifiersState::SUPER),
            ] {
                app.modifiers.set(flag, on);
            }
            app.handle_key(&KeyInput {
                logical: pressed.clone(),
                bare: pressed,
                text: None,
                repeat: false,
            });
            app.modifiers = ModifiersState::empty();
        } else if let Some(give) = step.get("give") {
            app.give_scene(give);
        } else if let Some(waiting) = step.get("waiting") {
            app.waiting_scene(waiting);
        } else if step["layout_picker"].as_bool() == Some(true) {
            // Choose a Layout, as the palette and the menu open it.
            app.open_layout_picker();
        } else if step["arrange_panes"].as_bool() == Some(true) {
            app.run_command(keys::Command::ArrangePanes);
        } else if step["hints_elapse"].as_bool() == Some(true) {
            // The pause has passed: the badges for a held command key, the tooltip or the card
            // for what the pointer rests on, as they show after their delays.
            let focused = std::mem::replace(&mut app.window_focused, true);
            app.hints_modifiers_changed();
            app.window_focused = focused;
            app.hints_tick(Instant::now() + Duration::from_secs(3600));
            app.sync();
        } else if step["palette_over_view"].as_bool() == Some(true) {
            // The palette opened from a dialog of the Connections view, which stays under it.
            app.cx_keep_under();
            app.set_overlay(Overlay::Palette);
            app.query.clear();
            app.reset_palette_items();
            app.settle_palette();
        } else if let Some(wait) = step["wait_ms"].as_u64() {
            std::thread::sleep(Duration::from_millis(wait.min(30_000)));
            let batch = events.poll(&mut events_after);
            if let Some(last) = batch
                .as_array()
                .and_then(|b| b.last())
                .and_then(|e| e["seq"].as_u64())
            {
                events_after = events_after.max(last);
                app.apply_events(batch);
            }
        } else if let Some(ms) = step["advance_ms"].as_u64() {
            // The next capture shows every running animation `ms` after it started, however long
            // the capture takes (a deterministic clock).
            clock_at = Some(Duration::from_millis(ms.min(30_000)));
        } else if step["motion"].as_bool() == Some(true) {
            // Lets the sheet animate, so a capture after a wait shows a transition part way.
            app.animations = true;
            app.reduced_motion = false;
            app.os_reduced_motion = false;
            app.os_high_contrast = false;
        } else if step.get("settings_open").is_some() {
            // Opens the Settings sheet, optionally with a search already typed.
            app.open_settings(step["settings_open"].as_str());
        } else if let Some(label) = step["settings_section"].as_str() {
            // Chooses a section of the open Settings sheet by its label.
            let index = app
                .settings_sheet
                .as_ref()
                .and_then(|sheet| sheet.section_index(label))
                .ok_or_else(|| format!("no settings section {label}"))?;
            app.settings_activate(settings_sheet::Target::Section(index));
        } else if let Some(points) = step["settings_scroll"].as_f64() {
            // A trackpad swipe over the open Settings sheet: the fingers move `points` logical
            // points (negative moves up, showing later rows); `"end": true` lifts them.
            let delta = winit::event::MouseScrollDelta::PixelDelta(
                winit::dpi::PhysicalPosition::new(0.0, points * f64::from(scale)),
            );
            app.wheel_phased(delta, winit::event::TouchPhase::Moved);
            if step["end"] == true {
                let none = winit::event::MouseScrollDelta::PixelDelta(
                    winit::dpi::PhysicalPosition::new(0.0, 0.0),
                );
                app.wheel_phased(none, winit::event::TouchPhase::Ended);
            }
        } else if let Some(label) = step["settings_press"].as_str() {
            // Presses the control of the open Settings sheet with this accessible label.
            let hit = app
                .settings_hits()
                .into_iter()
                .find(|hit| hit.label == label)
                .ok_or_else(|| format!("no settings control {label}"))?;
            app.settings_activate(hit.target);
        } else if step["type"].as_str() == Some("text") && app.settings_open() {
            app.settings_text(step["text"].as_str().unwrap_or(""));
        } else if step["type"].as_str() == Some("text") && app.composer_focused() {
            app.composer_text(step["text"].as_str().unwrap_or(""));
        } else if step["type"].as_str() == Some("text") && app.cx_open() {
            app.cx_text(step["text"].as_str().unwrap_or(""));
        } else if step["type"].as_str() == Some("text") {
            if app.overlay == Overlay::Find {
                app.find_text(step["text"].as_str().unwrap_or(""));
                continue;
            }
            if app.overlay == Overlay::Search {
                app.overlay_query_text(step["text"].as_str().unwrap_or(""));
                app.settle_palette();
                app.force_dirty = true;
                app.sync();
                continue;
            }
            if app.overlay == Overlay::Palette {
                let typed = step["text"].as_str().unwrap_or("");
                if app.form.is_some() {
                    app.form_text(typed);
                } else if app.pick.is_some() {
                    app.pick_text(typed);
                } else {
                    // As typing does, so that a scope word makes its pill.
                    app.push_palette_query(typed);
                    app.refilter_now();
                }
                app.force_dirty = true;
                app.sync();
                continue;
            }
            // "focused" types like the keyboard does: into every pane while broadcasting.
            let sessions = if step["session"] == "focused" {
                app.input_sessions()
            } else {
                step["session"]
                    .as_str()
                    .map(str::to_owned)
                    .into_iter()
                    .collect()
            };
            if sessions.is_empty() {
                return Err("script text step has no matching session".into());
            }
            for session in sessions {
                app.rt
                    .call(
                        "session.type_text",
                        json!({"session":session,"text":step["text"].as_str().unwrap_or("")}),
                    )
                    .map_err(|e| e.message)?;
            }
        } else if let Some(key) = step["edit_key"].as_str() {
            // Field scenes take the same focus, modifier and editor dispatch as the window.
            let (mods, logical) = chord(key).ok_or_else(|| format!("unknown edit key: {key}"))?;
            app.modifiers = mods;
            app.handle_key(&KeyInput {
                bare: logical.clone(),
                logical,
                text: None,
                repeat: false,
            });
            app.modifiers = ModifiersState::empty();
        } else if let Some(key) = step["key"].as_str() {
            if app.cx_script_key(key) {
                app.cx_hear(&mut events, &mut events_after);
                app.force_dirty = true;
                app.sync();
                continue;
            }
            let named = match key {
                "Down" => Some(NamedKey::ArrowDown),
                "Up" => Some(NamedKey::ArrowUp),
                "Left" => Some(NamedKey::ArrowLeft),
                "Right" => Some(NamedKey::ArrowRight),
                "Enter" => Some(NamedKey::Enter),
                "Tab" => Some(NamedKey::Tab),
                "Backspace" => Some(NamedKey::Backspace),
                "Space" => Some(NamedKey::Space),
                "Escape" => Some(NamedKey::Escape),
                "PageDown" => Some(NamedKey::PageDown),
                "End" => Some(NamedKey::End),
                "Home" => Some(NamedKey::Home),
                _ => None,
            };
            if key == "Cmd+K" && app.overlay == Overlay::Palette && app.form.is_none() {
                // The row-actions key of a list, as the keyboard sends it.
                app.modifiers = ModifiersState::SUPER;
                app.palette_list_key(&WinitKey::Character("k".into()), false);
                app.modifiers = ModifiersState::empty();
                app.settle_palette();
                app.force_dirty = true;
                app.sync();
                continue;
            }
            if app.window_mode
                && let Some(named) = named
            {
                let key = WinitKey::Named(named);
                app.handle_key(&KeyInput {
                    logical: key.clone(),
                    bare: key,
                    text: None,
                    repeat: false,
                });
                continue;
            }
            if app.settings_open() {
                let named = named.or(match key {
                    "Shift+Left" => Some(NamedKey::ArrowLeft),
                    "Shift+Right" => Some(NamedKey::ArrowRight),
                    "Shift+Tab" => Some(NamedKey::Tab),
                    _ => None,
                });
                if let Some(named) = named {
                    let shift = key.starts_with("Shift+");
                    app.modifiers = if shift {
                        ModifiersState::SHIFT
                    } else {
                        ModifiersState::empty()
                    };
                    app.settings_key(&WinitKey::Named(named), None, shift);
                    app.modifiers = ModifiersState::empty();
                    continue;
                }
            }
            if (app.overlay == Overlay::Quit || app.strip.is_some())
                && matches!(key, "Escape" | "Enter" | "Tab" | "Shift+Tab")
            {
                let named = match key {
                    "Escape" => NamedKey::Escape,
                    "Enter" => NamedKey::Enter,
                    _ => NamedKey::Tab,
                };
                app.modifiers = if key == "Shift+Tab" {
                    ModifiersState::SHIFT
                } else {
                    ModifiersState::empty()
                };
                // The real key path, so the scene shows what a key press does.
                let input = KeyInput {
                    logical: WinitKey::Named(named),
                    bare: WinitKey::Named(named),
                    text: None,
                    repeat: false,
                };
                if app.strip.is_some() {
                    app.handle_key(&input);
                } else {
                    app.quit_key(&WinitKey::Named(named));
                }
                app.modifiers = ModifiersState::empty();
                continue;
            }
            if app.overlay == Overlay::Attention && app.attention_focused {
                let pressed = match (named, key) {
                    (Some(named), _) => Some(WinitKey::Named(named)),
                    (None, "Space") => Some(WinitKey::Named(NamedKey::Space)),
                    (None, single) if single.chars().count() == 1 => {
                        Some(WinitKey::Character(single.into()))
                    }
                    _ => None,
                };
                if let Some(pressed) = pressed {
                    app.attention_key(&pressed, false, false);
                    continue;
                }
            }
            if let Some(named) = named
                && app.overlay == Overlay::Bell
            {
                app.bell_key(&WinitKey::Named(named));
                continue;
            }
            if let Some(named) = named
                && app.overlay == Overlay::Palette
                && !app.renaming_sidebar_item()
            {
                let key = WinitKey::Named(named);
                if app.form.is_some() {
                    app.form_key(&key);
                } else {
                    app.palette_list_key(&key, false);
                }
                app.settle_palette();
                app.force_dirty = true;
                app.sync();
                continue;
            }
            if let Some(named) = named
                && app.overlay == Overlay::None
                && app.panels.focus.is_some()
                && app.panel_key(&WinitKey::Named(named))
            {
                continue;
            }
            if app.overlay == Overlay::None
                && app.panels.focus == Some(PanelFocus::Right)
                && app.panels.run_evidence.is_some()
                && key.chars().count() == 1
                && matches!(
                    key.to_ascii_lowercase().as_str(),
                    "n" | "t" | "c" | "k" | "r" | "v"
                )
                && app.panel_key(&WinitKey::Character(key.to_owned().into()))
            {
                continue;
            }
            // The line cursor and comment list of the Changes view.
            if app.overlay == Overlay::None
                && app.panels.focus == Some(PanelFocus::Right)
                && matches!(key, "m" | "l" | "s")
                && app.panel_key(&WinitKey::Character(key.to_owned().into()))
            {
                continue;
            }
            if key.eq_ignore_ascii_case("Bell") {
                app.open_bell();
            } else if key.eq_ignore_ascii_case("Workspaces") {
                app.toggle_workspaces();
            } else if key.eq_ignore_ascii_case("Keymap") {
                app.open_keymap();
            } else if key.eq_ignore_ascii_case("SearchPanes") {
                app.open_pane_search();
            } else if key.eq_ignore_ascii_case("Enter") && app.overlay == Overlay::Search {
                app.handle_key(&KeyInput {
                    logical: WinitKey::Named(NamedKey::Enter),
                    bare: WinitKey::Named(NamedKey::Enter),
                    text: None,
                    repeat: false,
                });
            } else if key.eq_ignore_ascii_case("Hints") {
                app.open_hints();
            } else if key.eq_ignore_ascii_case("Cmd+Shift+P")
                || key.eq_ignore_ascii_case("Ctrl+Shift+P")
            {
                app.set_overlay(Overlay::Palette);
                app.query.clear();
                app.reset_palette_items();
                app.settle_palette();
            } else if key.eq_ignore_ascii_case("Cmd+Shift+S")
                || key.eq_ignore_ascii_case("Ctrl+Shift+S")
            {
                app.query.clear();
                app.selected = 0;
                app.set_overlay(Overlay::Sessions);
            } else if key.eq_ignore_ascii_case("Approval") {
                // The card as a person sees it once it has been in front for a moment.
                app.reload_pending(false);
                app.open_attention(true);
                app.attention_shown_at = Some(Instant::now() - Duration::from_secs(5));
            } else if app.overlay == Overlay::Palette
                && app.form.is_some()
                && matches!(
                    key,
                    "Tab"
                        | "Shift+Tab"
                        | "Up"
                        | "Down"
                        | "Backspace"
                        | "Cmd+A"
                        | "Enter"
                        | "Escape"
                )
            {
                // A key for the open parameter form: the path a real key takes.
                app.modifiers = match key {
                    "Shift+Tab" => ModifiersState::SHIFT,
                    "Cmd+A" => ModifiersState::SUPER,
                    _ => ModifiersState::empty(),
                };
                let named = match key {
                    "Tab" | "Shift+Tab" => WinitKey::Named(NamedKey::Tab),
                    "Up" => WinitKey::Named(NamedKey::ArrowUp),
                    "Down" => WinitKey::Named(NamedKey::ArrowDown),
                    "Backspace" => WinitKey::Named(NamedKey::Backspace),
                    "Enter" => WinitKey::Named(NamedKey::Enter),
                    "Escape" => WinitKey::Named(NamedKey::Escape),
                    _ => WinitKey::Character("a".into()),
                };
                app.form_key(&named);
                app.modifiers = ModifiersState::empty();
            } else if app.overlay == Overlay::ChooseLayout
                && matches!(key, "Enter" | "Left" | "Right" | "Up" | "Down")
            {
                // The layout picker's own keys (it reads them before the keymap does).
                let named = match key {
                    "Enter" => NamedKey::Enter,
                    "Left" => NamedKey::ArrowLeft,
                    "Right" => NamedKey::ArrowRight,
                    "Up" => NamedKey::ArrowUp,
                    _ => NamedKey::ArrowDown,
                };
                app.layout_picker_key(&WinitKey::Named(named), None);
                app.sync();
            } else if key.eq_ignore_ascii_case("Enter") && app.overlay == Overlay::WorkspaceMenu {
                app.finish_workspace_menu(Some(app.selected));
            } else if key.eq_ignore_ascii_case("Enter") && app.overlay == Overlay::Palette {
                app.run_palette_entry(app.selected);
            } else if key.eq_ignore_ascii_case("CopyMode") {
                app.copy_mode = true;
                app.force_dirty = true;
            } else if key.eq_ignore_ascii_case("Cmd+R") {
                let _ = app
                    .rt
                    .call("pane.rotate_split", json!({"pane":app.focused}));
                app.refresh_layout();
                app.force_dirty = true;
            } else if key.eq_ignore_ascii_case("Changes") {
                app.toggle_panel("changes");
            } else if key.eq_ignore_ascii_case("Activity") {
                app.toggle_panel("activity");
            } else if key == "CloseWindow" {
                app.request_quit(quit::Verb::Close);
            } else if key.eq_ignore_ascii_case("Cmd+Q") {
                app.request_quit(quit::Verb::Quit);
            } else if app.overlay == Overlay::Confirm
                && matches!(
                    key,
                    "Escape"
                        | "Enter"
                        | "Tab"
                        | "Shift+Tab"
                        | "Left"
                        | "Right"
                        | "Up"
                        | "Down"
                        | "PageUp"
                        | "PageDown"
                        | "Home"
                        | "End"
                )
            {
                let named = match key {
                    "Escape" => NamedKey::Escape,
                    "Enter" => NamedKey::Enter,
                    "Tab" => NamedKey::Tab,
                    "Left" => NamedKey::ArrowLeft,
                    "Right" => NamedKey::ArrowRight,
                    "Up" => NamedKey::ArrowUp,
                    "Down" => NamedKey::ArrowDown,
                    "PageUp" => NamedKey::PageUp,
                    "PageDown" => NamedKey::PageDown,
                    "Home" => NamedKey::Home,
                    "End" => NamedKey::End,
                    _ => NamedKey::Tab,
                };
                app.modifiers = if key == "Shift+Tab" {
                    ModifiersState::SHIFT
                } else {
                    ModifiersState::empty()
                };
                app.confirm_key(&WinitKey::Named(named));
                app.modifiers = ModifiersState::empty();
            } else if key == "Escape" && app.overlay == Overlay::Find {
                app.close_find();
            } else if key == "Escape" {
                app.set_overlay(Overlay::None);
            } else if app.overlay == Overlay::Find && key == "Enter" {
                app.find_run(Some("next"));
            } else if app.overlay == Overlay::Find && key == "Shift+Enter" {
                app.find_run(Some("previous"));
            } else if app.overlay == Overlay::Find && key == "Alt+C" {
                if let Some(find) = &mut app.find {
                    find.case_sensitive = !find.case_sensitive;
                }
                app.find_run(None);
            } else if let Some((mods, base)) = commands::parse_chord(key) {
                let Some(command) = keys::command(cfg!(target_os = "macos"), mods, base) else {
                    return Err(format!("{key} is not a default key on this platform"));
                };
                app.run_command(command);
            } else {
                return Err(format!("unknown key step {key}"));
            }
        } else if step["close_pane"].as_bool() == Some(true) {
            // The window's own close path (Cmd+W): a running program closes with the undo toast.
            let pane = app.focused.clone();
            app.request_pane_close(&pane);
            app.refresh_layout();
        } else if let Some(action) = step["client_action"].as_str() {
            let mut client =
                Client::connect(&snapshot_socket.path).map_err(|error| error.to_string())?;
            let params = step.get("params").cloned().unwrap_or_else(|| json!({}));
            client
                .call(action, params)
                .map_err(|error| error.to_string())?;
            app.refresh_layout();
        } else if let Some(expected) = step["assert_panes"].as_u64() {
            app.refresh_layout();
            let actual = app.last_layout["model"]["panes"]
                .as_array()
                .map_or(0, Vec::len) as u64;
            if actual != expected {
                return Err(format!(
                    "snapshot step {step_index} expected {expected} panes, found {actual}"
                ));
            }
        } else if let Some(expected) = step["assert_run_view"].as_str() {
            let actual = app.panels.run_evidence.as_ref().map(|run| match run.view {
                RunView::Now => "now",
                RunView::Timeline => "timeline",
                RunView::Reply => "reply",
                RunView::Changes => "changes",
                RunView::Tasks => "tasks",
            });
            if actual != Some(expected) {
                return Err(format!(
                    "snapshot step {step_index} expected run view {expected}, found {actual:?}"
                ));
            }
        } else if let Some(agent) = step["assert_agent_state"]["agent"].as_str() {
            let current = app.call("agent.get", json!({"agent": agent}));
            let expected = &step["assert_agent_state"]["state"];
            if &current["state"] != expected {
                return Err(format!(
                    "snapshot step {step_index} expected agent {agent} in state {expected}, found {}",
                    current["state"]
                ));
            }
        } else if let Some(agent) = step["assert_agent_focused"].as_str() {
            let current = app.call("agent.get", json!({"agent":agent}));
            if current.get("error").is_some()
                || current["pane"].as_str() != Some(app.focused.as_str())
            {
                return Err(format!(
                    "snapshot step {step_index} expected agent {agent} in the focused pane"
                ));
            }
        } else if let Some(expected) = step["assert_views"].as_u64() {
            app.refresh_layout();
            if app.views.len() as u64 != expected {
                return Err(format!(
                    "snapshot step {step_index} expected {expected} visible panes, found {}",
                    app.views.len()
                ));
            }
        } else if let Some(path) = step["layout"].as_str() {
            // Where the pane cards are and the colours in force, for checks on the pixels of
            // the next capture (`tests/golden.rs`).
            app.refresh_layout();
            app.force_dirty = true;
            app.sync();
            let dump = serde_json::to_vec_pretty(&layout_dump(&app)).map_err(|e| e.to_string())?;
            std::fs::write(path, dump).map_err(|e| format!("{path}: {e}"))?;
        } else if let Some(text) = step["risky_paste"].as_str() {
            // The paste prompt through the real path: Core's answer says it needs a check.
            let session = app.active_session().unwrap_or("").to_owned();
            let reply =
                json!({"sent": false, "needs_confirm": true, "reasons": ["multiple lines"]});
            app.finish_paste(session, Some(text.to_owned()), Ok(reply));
        } else if let Some(text) = step["paste"].as_str() {
            // A paste through the real path: Core's own answer decides whether it asks.
            let session = app.active_session().unwrap_or("").to_owned();
            let rt = app.rt.clone();
            let reply = seyal_client::bulk::paste(
                &mut |method, params| rt.call(method, params),
                &session,
                text,
                false,
            );
            app.finish_paste(session, Some(text.to_owned()), reply);
        } else if let Some(text) = step["notice"].as_str() {
            // A notice as the window raises it: `error` (with `title` and optional `detail`) or a
            // quick hint.
            let message = step["text"].as_str().unwrap_or("");
            if text == "copied" {
                // The words after Copy Output, as the copy itself raises them: `text` is what
                // was copied, `lines` how many, `command` the command, `gone` a lost beginning.
                let copied = command_results::Copied {
                    text: String::new(),
                    lines: step["lines"].as_u64().unwrap_or(1) as usize,
                    beginning_gone: step["gone"] == true,
                    command: step["command"].as_str().map(str::to_owned),
                };
                app.confirm(command_results::copied_notice(
                    step["text"].as_str().unwrap_or("Output"),
                    &copied,
                ));
            } else if text == "error" {
                let title = step["title"]
                    .as_str()
                    .unwrap_or("Couldn\u{2019}t finish that");
                app.notify_error(title, message, step["detail"].as_str().map(str::to_owned));
            } else {
                app.confirm(message);
            }
        } else if let Some(action) = step["action"].as_str() {
            let mut params = step.get("params").cloned().unwrap_or_else(|| json!({}));
            if let Some(agent) = step["assert_unfocused"].as_str() {
                let current = app.call("agent.get", json!({"agent": agent}));
                if current["pane"]
                    .as_str()
                    .is_none_or(|pane| pane == app.focused)
                {
                    return Err(format!(
                        "snapshot step {step_index} expected {agent} off focus"
                    ));
                }
            }
            if let Some(agent) = step["target_agent"].as_str() {
                let target = if action.starts_with("pane.") {
                    "pane"
                } else {
                    "session"
                };
                let current = app.call("agent.get", json!({"agent": agent}));
                let id = current[target].as_str().ok_or_else(|| {
                    format!("snapshot step {step_index} expected a {target} for agent {agent}")
                })?;
                params[target] = json!(id);
            }
            if action.starts_with("pane.") && params["pane"] == "initial" {
                params["pane"] = json!(initial_pane);
            }
            if action.starts_with("session.") && params["session"] == "focused" {
                params["session"] = json!(app.active_session().ok_or("no focused session")?);
            }
            default_pane(&app, action, &mut params);
            // A script cannot know generated ids: "active" names the current workspace or tab.
            if params["workspace"] == "active" {
                params["workspace"] = json!(app.workspace);
            }
            // Likewise "created" names the workspace the last bare `workspace.create` made.
            if params["workspace"] == "created" {
                params["workspace"] =
                    json!(created_workspace.clone().ok_or("no created workspace")?);
            }
            if params["tab"] == "active" {
                let workspace = active_workspace(&app.last_layout);
                let index = workspace
                    .and_then(|w| w["active_tab"].as_u64())
                    .unwrap_or(0) as usize;
                let tab = active_workspace_tabs(&app.last_layout)
                    .get(index)
                    .and_then(|t| t["id"].as_str())
                    .ok_or("no active tab")?;
                params["tab"] = json!(tab);
            }
            if action == "tab.create" && params.get("workspace").is_none() {
                params["workspace"] = json!(app.workspace);
            }
            if action == "agent.start"
                && params.get("workspace").is_none()
                && params["driver"] != "acp"
            {
                params["workspace"] = json!(app.workspace);
            }
            if app.snapshot_mode
                && matches!(action, "pane.split" | "tab.create")
                && params.get("argv").is_none()
                && step["login_shell"].as_bool() != Some(true)
            {
                params["argv"] = json!(["/bin/sh", "-i"]);
            }
            if action == "workspace.create" && step["bare"].as_bool() == Some(true) {
                // As the CLI makes one: no first tab, so the workspace is empty.
                let made = app.call(action, params.clone());
                created_workspace = made["workspace"].as_str().map(str::to_owned);
                app.refresh_layout();
                continue;
            }
            app.action(action, params.clone());
            if matches!(
                action,
                "agent.start" | "agent.report" | "agent.mark_unread" | "pane.report"
            ) {
                app.refresh_agent_status();
            }
            if matches!(
                action,
                "settings.set" | "theme.apply" | "theme.preview" | "theme.revert"
            ) {
                app.settings();
                app.settings_reload();
            }
            if let Some((message, _)) = &app.result {
                return Err(format!("script action {action} failed: {message}"));
            }
            if action == "request.create" {
                app.replace_pending(|a| a.refresh_pending());
                // As the window does when the request event arrives.
                app.open_attention_if_allowed();
            }
        } else if let Some(path) = step["snapshot"].as_str() {
            app.refresh_agent_status();
            // A window looks again every few seconds; a capture looks right now.
            app.panels.changes_at = None;
            app.refresh_panels();
            let elapsed = clock_at.take();
            if let Some(elapsed) = elapsed {
                app.anchor_animations(elapsed);
            }
            app.settle_commands();
            app.settle_waiting_for_capture();
            app.force_dirty = true;
            app.sync();
            let frame =
                app.render_snapshot(&mut painter, elapsed.unwrap_or_default().as_secs_f32())?;
            let readback = frame.readback(painter.device(), painter.queue())?;
            *last_frame.locked() = frame;
            write_snapshot(path, readback)?;
        }
        app.force_dirty = true;
        app.sync();
    }
    let output_was_captured = script
        .iter()
        .any(|step| step["snapshot"].as_str() == Some(output.as_str()));
    if !output_was_captured {
        let frame = app.render_snapshot(&mut painter, 0.0)?;
        let readback = frame.readback(painter.device(), painter.queue())?;
        *last_frame.locked() = frame;
        write_snapshot(&output, readback)?;
    }
    Ok(())
}

/// The pane cards (logical points), the window regions and the colours in force under the
/// design system's names, as a `{"layout": path}` step writes them.
pub(super) fn layout_dump(app: &App) -> Value {
    let geometry = app.geometry();
    let colors = app.chrome_colors();
    let panes: Vec<Value> = app
        .views
        .iter()
        .map(|view| {
            let pane = geometry.view(view);
            json!({
                "pane": view.pane,
                "focused": view.pane == app.focused,
                "floating": view.floating,
                "card": pane.card,
                "header": pane.header,
                "content": pane.content,
            })
        })
        .collect();
    json!({
        "scale": app.scale,
        "viewport": geometry.viewport,
        "workspace": geometry.workspace,
        "left_panel": geometry.left_panel,
        "right_panel": geometry.right_panel,
        "focused": app.focused,
        "panes": panes,
        "dark": colors.dark,
        "tokens": design_tokens(colors),
        // The plain card edge (`chrome::card`): the palette's border colour, not a §2 token.
        "card": {
            "edge": hex(colors.border),
            "radius": colors.metrics.pane_radius,
        },
        // The focus ring round the focused card when a tab shows more than one pane
        // (`App::draw_focus_ring`), from the same constants.
        "focus": {
            "ring": hex(with_alpha(
                colors.accent,
                super::tokens::focus_ring_alpha(colors.dark),
            )),
            "ring_width": super::tokens::FOCUS_RING_WIDTH,
        },
    })
}

/// Design system §2 token names with the value in force for these colours.
pub(super) fn design_tokens(c: chrome::ChromeColors) -> Value {
    use super::appearance::Status;
    use super::tokens;
    let statuses = [
        ("working", Status::Working),
        ("needs_you", Status::AwaitingInput),
        ("running", Status::Running),
        ("failed", Status::Failed),
        ("idle", Status::Idle),
    ];
    let mut map = serde_json::Map::new();
    let mut put = |name: String, color: UiColor| {
        map.insert(name, json!(hex(color)));
    };
    put("surface.window".into(), c.canvas);
    put("surface.card".into(), c.surface);
    put("surface.raised".into(), tokens::raised(c.dark).0);
    put("line".into(), tokens::line(c.dark));
    put("text.primary".into(), c.text);
    put("text.secondary".into(), tokens::text_secondary(c.dark));
    put("text.tertiary".into(), tokens::text_tertiary(c.dark));
    put("accent".into(), c.accent);
    put("danger.fill".into(), c.danger_fill);
    for (name, status) in statuses {
        put(format!("status.{name}"), c.status_color(status));
        put(format!("status.ink.{name}"), c.status_ink(status));
    }
    Value::Object(map)
}

fn with_alpha(mut color: UiColor, alpha: u8) -> UiColor {
    color[3] = alpha;
    color
}

/// `#rrggbb`, or `#rrggbbaa` for a colour that is not opaque.
fn hex([r, g, b, a]: UiColor) -> String {
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::appearance::Appearance;

    /// The token names the layout dump uses are design system §2 names, in both finishes.
    #[test]
    fn layout_tokens_use_the_design_system_names_in_both_finishes() {
        let mut wanted = vec![
            "surface.window",
            "surface.card",
            "surface.raised",
            "line",
            "text.primary",
            "text.secondary",
            "text.tertiary",
            "accent",
            "danger.fill",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
        for name in ["working", "needs_you", "running", "failed", "idle"] {
            wanted.push(format!("status.{name}"));
            wanted.push(format!("status.ink.{name}"));
        }
        wanted.sort();
        for dark in [false, true] {
            // The default appearance follows the system: `dark` picks Graphite or Porcelain.
            let dump = design_tokens(Appearance::default().colors(dark, false));
            let mut names: Vec<String> = dump.as_object().unwrap().keys().cloned().collect();
            names.sort();
            assert_eq!(names, wanted, "dark={dark}");
            for (name, value) in dump.as_object().unwrap() {
                let value = value.as_str().unwrap();
                assert!(
                    value.starts_with('#') && matches!(value.len(), 7 | 9),
                    "{name}: {value}"
                );
            }
        }
        assert_eq!(hex([0x17, 0x18, 0x1b, 255]), "#17181b");
        assert_eq!(hex([0, 0, 0, 18]), "#00000012");
    }
}
