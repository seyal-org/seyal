use super::*;

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        if let Some(proxy) = self.proxy.clone() {
            macos_menu::install(move |action| {
                let _ = proxy.send_event(UserEvent::Menu(action));
            });
        }
        #[cfg(target_os = "macos")]
        self.read_keep_awake();
        let left = macos_menu::clear_key_equivalents();
        if cfg!(debug_assertions) && left > 0 {
            eprintln!(
                "seyal-term: debug: {left} of Seyal's own menu items still have a key equivalent"
            );
        }
        if self.window.is_some() {
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            eprintln!("seyal-term: the window needs an event proxy to start");
            el.exit();
            return;
        };
        self.refresh_agent_status();
        let (width, height) = self.initial_window_size;
        let attributes = Window::default_attributes()
            .with_title(seyal_client::channel::WINDOW_TITLE)
            .with_visible(false)
            .with_inner_size(winit::dpi::LogicalSize::new(width, height));
        #[cfg(target_os = "macos")]
        let attributes = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attributes
                .with_title_hidden(true)
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
        };
        let w = match el.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                eprintln!("seyal-term: cannot create the window: {error}");
                el.exit();
                return;
            }
        };
        self.accessibility = Some(accesskit_winit::Adapter::with_event_loop_proxy(
            el,
            &w,
            proxy.clone(),
        ));
        // Open centred on the primary display and bring it forward: the system may otherwise put
        // the window on whichever display the pointer was last on, where the user is not looking.
        if let Some(m) = el
            .primary_monitor()
            .or_else(|| el.available_monitors().next())
        {
            let (ms, mp, ws) = (m.size(), m.position(), w.outer_size());
            w.set_outer_position(winit::dpi::PhysicalPosition::new(
                mp.x + (ms.width as i32 - ws.width as i32) / 2,
                mp.y + (ms.height as i32 - ws.height as i32) / 2,
            ));
        }
        w.set_visible(true);
        trace::mark("window_visible");
        w.focus_window();
        w.set_ime_allowed(true);
        let g = match pollster::block_on(WindowGpu::new(w.clone())) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("GPU initialization failed: {e}");
                el.exit();
                return;
            }
        };
        let i = &g.adapter_info;
        eprintln!(
            "GPU adapter: {} | backend={:?} | device_type={:?} | hardware={}",
            i.name, i.backend, i.device_type, g.hardware_adapter
        );
        trace::mark("gpu_ready");
        self.window = Some(w);
        self.gpu = Some(g);
        #[cfg(feature = "embedded")]
        let wake_proxy = proxy.clone();
        #[cfg(feature = "embedded")]
        if let Backend::Local(local) = &self.rt {
            local.set_session_wake(move || {
                if super::wake::SESSION_OUTPUT.arm() {
                    let _ = wake_proxy.send_event(UserEvent::SessionOutput);
                }
            });
        }
        self.setup_layout();
        self.settings();
        self.sync();
        trace::mark("layout_ready");
        #[cfg(feature = "embedded")]
        if let Backend::Local(local) = &self.rt {
            let server_rt = local.clone();
            let server_proxy = proxy.clone();
            let socket = seyal_client::socket::default_socket();
            std::thread::spawn(move || {
                if let Err(error) = seyal_core::server::serve(server_rt, &socket) {
                    let message = if error.to_string().contains("already listening") {
                        "Local mode: another process owns the runtime socket".to_owned()
                    } else {
                        // The reason goes to diagnostics; the status line stays one line.
                        super::diagnostics::note("runtime_socket_unavailable", &error.to_string());
                        "Local mode: the runtime socket is unavailable".to_owned()
                    };
                    let _ = server_proxy.send_event(UserEvent::ServerNotice(message));
                }
            });
        }
        self.start_automatic_update_check();
        #[cfg(feature = "embedded")]
        // One human switch, Integrate with installed agents (`mcp.grant`), also decides whether
        // the tool server is registered; `integrations.auto_register` is the finer TOML control.
        // A development build never registers itself: `seyalctl setup` still does it on request.
        if seyal_client::channel::RELEASE
            && auto_register_allowed(|key| self.rt.call("settings.get", json!({ "key": key })).ok())
        {
            let proxy = proxy.clone();
            let registration = self
                .rt
                .call("agent.manifest", json!({"registration": true}))
                .ok()
                .and_then(|info| info.get("registration").cloned());
            match registration {
                Some(registration) => match std::env::current_exe()
                    .and_then(|exe| seyal_core::integrations::app_launch(&exe))
                {
                    Ok(launch) => {
                        let command_path = self
                            .rt
                            .call("settings.get", json!({"key": "agents.command_path"}))
                            .ok()
                            .and_then(|reply| reply["value"].as_str().map(str::to_owned))
                            .unwrap_or_default();
                        std::thread::spawn(move || {
                            let outcomes =
                                seyal_core::integrations::ensure_registered_from_projection(
                                    &registration,
                                    launch,
                                    &command_path,
                                );
                            let outcomes = match outcomes {
                                Ok(outcomes) => outcomes,
                                Err(error) => {
                                    eprintln!("Seyal integration registration skipped: {error}");
                                    let _ = proxy.send_event(UserEvent::IntegrationFinished {
                                        newly_registered: false,
                                        status: format!("Registration unavailable: {error}"),
                                    });
                                    return;
                                }
                            };
                            let newly_registered = outcomes.iter().any(|(_, outcome)| {
                                *outcome == seyal_core::integrations::Outcome::Registered
                            });
                            let failures = outcomes
                            .iter()
                            .filter_map(|(agent, outcome)| match outcome {
                                seyal_core::integrations::Outcome::Failed(error) => {
                                    eprintln!(
                                        "Seyal integration registration for {agent} failed: {error}"
                                    );
                                    Some(format!("{agent}: {error}"))
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                            let registered = outcomes
                                .iter()
                                .filter(|(_, outcome)| {
                                    *outcome == seyal_core::integrations::Outcome::Registered
                                })
                                .map(|(agent, _)| agent.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            let status = if !failures.is_empty() {
                                failures.join("; ").chars().take(1000).collect()
                            } else if newly_registered {
                                format!("Connected {registered} to Seyal")
                            } else {
                                "No installed agent needed connecting".to_owned()
                            };
                            let _ = proxy.send_event(UserEvent::IntegrationFinished {
                                newly_registered,
                                status,
                            });
                        });
                    }
                    Err(error) => {
                        eprintln!("Seyal integration registration skipped: {error}");
                        let _ = proxy.send_event(UserEvent::IntegrationFinished {
                            newly_registered: false,
                            status: format!("Registration unavailable: {error}"),
                        });
                    }
                },
                None => {
                    let error = "active agent registration manifest is unavailable";
                    eprintln!("Seyal integration registration skipped: {error}");
                    let _ = proxy.send_event(UserEvent::IntegrationFinished {
                        newly_registered: false,
                        status: format!("Registration unavailable: {error}"),
                    });
                }
            }
        }
        let proxy = proxy.clone();
        let running = self.event_worker_running.clone();
        let mut source = self.rt.events();
        std::thread::spawn(move || {
            let mut after = 0u64;
            while running.load(Ordering::Relaxed) {
                // One batch in the queue at a time: while the window has not taken the last one,
                // newer events wait in the service's bounded history (an overrun there is an
                // explicit gap), not in the unbounded event-loop queue.
                if !super::wake::RUNTIME_EVENTS.wait_clear(Duration::from_millis(250)) {
                    continue;
                }
                let batch = source.poll(&mut after);
                if let Some(events) = batch.as_array() {
                    if let Some(last) = events.last().and_then(|event| event["seq"].as_u64()) {
                        after = after.max(last);
                    }
                    if !events.is_empty() {
                        super::wake::RUNTIME_EVENTS.arm();
                        if proxy.send_event(UserEvent::RuntimeEvents(batch)).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Screenshot(request) => {
                let frame = self
                    .gpu
                    .as_ref()
                    .ok_or_else(|| "window GPU is unavailable".to_owned())
                    .and_then(WindowGpu::readback_last_frame);
                let metadata = self.window.as_ref().map_or(Value::Null, |window| {
                    window_metadata(window, self.window_occluded)
                });
                request.complete(frame, metadata, "presented");
            }

            #[cfg(target_os = "macos")]
            UserEvent::Menu(action) => self.run_menu_action(el, action),

            UserEvent::Accessibility(event) => match event.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => {
                    self.force_dirty = true;
                    self.sync();
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && self.renaming_sidebar_item()
                        && matches!(
                            request.target_node,
                            A11Y_RENAME_CANCEL | A11Y_RENAME_ACCEPT
                        ) =>
                {
                    self.finish_workspace_rename(request.target_node == A11Y_RENAME_ACCEPT);
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && (self.cx_accessible_click(request.target_node)
                            || self.accessible_chip_click(request.target_node)) => {}
                // Pop-up rows first, by their own id range, whatever else is open.
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && self.accessible_popup_click(request.target_node) => {}
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && self.settings_open()
                        && let Some(index) = request
                            .target_node
                            .0
                            .checked_sub(accessibility::A11Y_SETTINGS_FIRST) =>
                {
                    if let Some(hit) = self.settings_hits().get(index as usize) {
                        self.settings_activate(hit.target.clone());
                    }
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && self.overlay == Overlay::Bell
                        && let Some(slot) = request
                            .target_node
                            .0
                            .checked_sub(accessibility::A11Y_INBOX + 1)
                            .filter(|i| *i < 4 * 64) =>
                {
                    self.accessible_inbox_click((slot / 4) as usize, (slot % 4) as usize);
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && matches!(self.overlay, Overlay::Attention | Overlay::Paste)
                        && let Some(index) = request
                            .target_node
                            .0
                            .checked_sub(accessibility::A11Y_CARD)
                            .filter(|i| *i < 4096) =>
                {
                    self.accessible_card_click(index as usize);
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::ShowContextMenu
                        && let Some(target) = self
                            .accessibility_ids
                            .navigation_target(request.target_node) =>
                {
                    self.sidebar_menu_for_target(target);
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && self.overlay == Overlay::WorkspaceMenu
                        && let Some(index) =
                            request.target_node.0.checked_sub(A11Y_SIDEBAR_MENU_FIRST)
                        && self
                            .panels
                            .workspace_menu
                            .as_ref()
                            .is_some_and(|menu| index < menu.actions.len() as u64) =>
                {
                    self.finish_workspace_menu(Some(index as usize));
                }
                accesskit_winit::WindowEvent::ActionRequested(request)
                    if request.target_tree == TreeId::ROOT
                        && request.action == Action::Click
                        && self.overlay == Overlay::None =>
                {
                    if request.target_node == accessibility::A11Y_NEW_TAB
                        && self.geometry().left_panel.is_some()
                    {
                        self.new_tab();
                        self.sync();
                    } else if let Some(target) = self
                        .accessibility_ids
                        .navigation_target(request.target_node)
                    {
                        self.activate_accessible_navigation(target);
                    } else if self.activate_accessible_activity(request.target_node) {
                        // Activity rows own their stable targets independently of the sidebar.
                    } else if let Some(id) = self
                        .accessibility_ids
                        .tab_of_node(request.target_node)
                        .map(str::to_owned)
                    {
                        self.activate_tab(&id);
                        self.sync();
                    } else if let Some((pane, control)) =
                        self.accessibility_ids.pane_control(request.target_node)
                    {
                        let pane = pane.to_owned();
                        self.activate_pane_control(&pane, control);
                    }
                }
                _ => {}
            },
            UserEvent::SessionOutput => {
                super::wake::SESSION_OUTPUT.clear();
                self.sync();
            }
            #[cfg(feature = "embedded")]
            UserEvent::ServerNotice(message) => {
                // A condition that lasts, not a failure of something asked for.
                self.service_notice = Some(message);
                self.force_dirty = true;
                self.sync();
            }
            #[cfg(feature = "embedded")]
            UserEvent::IntegrationFinished {
                newly_registered,
                status,
            } => {
                let _ = self.rt.call(
                    "settings.set",
                    json!({
                        "key":"integrations.auto_register_status", "value":status.clone()
                    }),
                );
                if newly_registered {
                    self.confirm(status);
                }
                self.force_dirty = true;
                self.sync();
            }
            UserEvent::RuntimeEvents(events) => {
                super::wake::RUNTIME_EVENTS.clear();
                if let Some(event) = events.as_array().and_then(|events| {
                    events.iter().rev().find(|event| {
                        event["kind"]
                            .as_str()
                            .is_some_and(|kind| kind.starts_with("agent."))
                    })
                }) {
                    self.last_announcement = agent_announcement(event);
                    self.pending_announcement = None;
                    self.last_announcement_at = Instant::now();
                }
                let requests_changed = events.as_array().is_some_and(|items| {
                    items.iter().any(|event| {
                        event["kind"].as_str().is_some_and(|kind| {
                            kind == backend::GAP_KIND || kind.starts_with("request.")
                        })
                    })
                });
                let mail_changed = events.as_array().is_some_and(|items| {
                    items.iter().any(|event| {
                        matches!(
                            event["kind"].as_str(),
                            Some("agent.mail" | "agent.mail_ack")
                        )
                    })
                });
                self.apply_events(events);
                if mail_changed {
                    self.refresh_agent_status();
                }
                if requests_changed {
                    self.reload_pending(false);
                }
                self.open_attention_if_allowed();
                self.force_dirty = true;
                self.sync();
            }
            UserEvent::Transfer(step) => {
                self.transfer_step(step);
                self.force_dirty = true;
            }
            UserEvent::ServiceStopped => el.exit(),
            UserEvent::PanelChanges(ticket, repo, value) => {
                self.apply_changes_response(ticket, repo, value);
                self.sync();
            }
            UserEvent::InputError(epoch, message) => {
                self.input_seen_epoch = self.input_seen_epoch.max(epoch);
                self.input_lost("input_interrupted", &message);
            }
            UserEvent::ThemeFailed(session) => {
                self.themed_sessions.remove(&session);
            }
            UserEvent::ResizeReady(pane, session, size, cell, applied) => {
                self.resizes_pending.remove(&session);
                if applied
                    && self
                        .views
                        .iter()
                        .any(|view| view.pane == pane && view.session == session)
                {
                    if cell == (self.cell.0.round() as u32, self.cell.1.round() as u32) {
                        self.pane_sizes.insert(pane, size);
                    }
                    self.force_dirty = true;
                    self.sync();
                }
            }
            UserEvent::SizingTaken => {
                self.pane_sizes.clear();
                self.force_dirty = true;
                self.sync();
            }
            UserEvent::AgentsReady(handovers, agents) => {
                self.agents_pending = false;
                self.apply_agents(handovers, agents);
                if std::mem::take(&mut self.agents_dirty) {
                    self.refresh_agent_status();
                }
                self.force_dirty = true;
                self.sync();
            }
            UserEvent::FilesReady(dir, result) => {
                self.finish_files(dir, result);
                self.sync();
            }
            UserEvent::LayoutReady(serial, layout) => {
                self.layout_pending = false;
                if self.input_transition.pending {
                    self.layout_dirty = true;
                } else if serial == self.layout_serial
                    && let Some(layout) = layout
                {
                    self.apply_layout(layout);
                }
                if self.layout_dirty && !self.input_transition.pending {
                    self.request_layout();
                }
                self.sync();
            }
            UserEvent::FocusReady(target, result, layout) => {
                let keep = self.apply_focus(target, result, layout);
                self.complete_input_transition(keep);
                self.sync();
            }
            UserEvent::TabReady(serial, result, layout) => {
                self.finish_tab(serial, result, layout);
                self.sync();
            }
            UserEvent::PasteReady(session, text, result) => {
                let keep_input = self.paste_answered(session, text, result);
                self.complete_input_transition(keep_input);
                self.sync();
            }
            UserEvent::Health(health) => {
                self.health_pending = false;
                if self.health.update(Instant::now(), health.as_ref()) {
                    self.force_dirty = true;
                }
                if let Some(health) = health {
                    self.observe_service_interruption(health["service_interruption"].as_str());
                }
            }
            UserEvent::OsAppearance(dark) => {
                self.apply_os_appearance(dark);
            }
            UserEvent::Continuity(restarts, data) => {
                if restarts == self.rt.restarts()
                    && let Some(data) = data
                {
                    if self.restore_notices.update(&data["sessions"]) {
                        self.force_dirty = true;
                    }
                    self.offer_resume(&data);
                }
            }
            UserEvent::TileContext(cwd, glyph) => {
                self.tile_context.store(cwd, glyph);
                self.retile_panels();
                self.sync();
            }
            UserEvent::PanelState(state) => {
                self.panel_state_finished(state);
                self.sync();
            }
            UserEvent::RunIo(reply) => {
                self.run_io_finished(reply);
                self.sync();
            }
            UserEvent::ActivityRuns(reply) => {
                self.activity_runs_finished(reply);
                self.sync();
            }
            UserEvent::SettingsReady => {
                self.settings_poll();
                self.force_dirty = true;
                self.sync();
            }
            UserEvent::PaletteReady => {
                self.poll_palette();
                self.sync();
            }
            UserEvent::ChooseFolder(at) => self.run_folder_chooser(at),
            UserEvent::ActionComplete(name, value) => {
                if self.worktree_form_complete(&name, &value) {
                    self.force_dirty = true;
                    return;
                }
                if self.cx_answered(&name, &value) {
                    return self.sync();
                }
                if self.connection_read_answered(&name, &value) {
                    return self.sync();
                }
                if name == "app.quit_all" && value.get("error").is_none() {
                    el.exit();
                    return;
                }
                if name == "pane.close" {
                    self.finish_pane_close(value.get("error").is_none());
                }
                if name == "worktree.remove" {
                    self.worktree_removed(&value);
                }
                if matches!(name.as_str(), "tab.broadcast" | "pane.multifocus") {
                    self.ask_protected_broadcast(&name, &value);
                }
                if name == "pane.reopen" && value.get("error").is_none() {
                    self.undo_toast = None;
                }
                // The host chip counts hosts' states and open forwards.
                if name.starts_with("host.") || name.starts_with("forward.") {
                    self.hosts_answered();
                }
                self.settings_action_done(&name, &value);
                // A failed task is shown in its reopened form, not as a second notice.
                if !self.task_answered(&name, &value) {
                    self.note_action_result(&name, &value);
                }
                if name.starts_with("pane.")
                    || name.starts_with("tab.")
                    || name.starts_with("workspace.")
                    || name == "diff.view"
                {
                    self.request_layout();
                }
                self.force_dirty = true;
            }
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.event_worker_running.store(false, Ordering::Relaxed);
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        if let (Some(adapter), Some(window)) = (&mut self.accessibility, &self.window) {
            adapter.process_event(window, &e);
        }
        // Any other input ends the shortcut hints, tooltips and the tab card.
        match &e {
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !hints::is_modifier_key(&event.logical_key) =>
            {
                self.dismiss_restart_banner();
                self.dismiss_hints();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => {
                self.dismiss_restart_banner();
                self.dismiss_hints();
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::Focused(false) => self.dismiss_hints(),
            _ => {}
        }
        match e {
            WindowEvent::CloseRequested => self.window_close_requested(el),
            WindowEvent::Resized(z) => self.resize(z, self.scale),
            WindowEvent::HoveredFile(_) => self.drop_hover(),
            WindowEvent::HoveredFileCancelled => self.drop_hover_ended(),
            WindowEvent::DroppedFile(path) => self.dropped_file(&path),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                if let Some(w) = &self.window {
                    self.resize(w.inner_size(), self.scale);
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.hints_modifiers_changed();
                self.update_hover_link();
                if self.force_dirty {
                    self.sync();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                trace::key_pressed();
                if self.input_transition.holds_input() {
                    self.input_transition
                        .push(DeferredInput::Key(event, self.modifiers));
                } else {
                    self.key_pressed(event);
                }
            }
            WindowEvent::Ime(Ime::Commit(t)) => {
                if self.input_transition.holds_input() {
                    self.input_transition.push(DeferredInput::Text(t));
                } else {
                    self.ime_commit(t);
                }
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                self.preedit = text;
                self.force_dirty = true;
                self.sync();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if state == ElementState::Pressed && self.link_modifier_held() => {
                self.press_with_modifier();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                super::kit::set_press(Some(self.logical_pointer()));
                self.force_dirty = true;
                self.left_press();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => self.open_workspace_row_menu(),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Middle,
                ..
            } => {
                self.middle_press();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_moved(position);
            }
            WindowEvent::CursorLeft { .. }
                if self.pane_drag.is_none()
                    && self.resize_drag.is_none()
                    && self.float_drag.is_none()
                    && self.sidebar_drag.is_none()
                    && self.right_drag.is_none() =>
            {
                self.move_pointer((-1.0, -1.0));
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                self.wheel_phased(delta, phase);
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                super::kit::set_press(None);
                self.force_dirty = true;
                self.left_release();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Occluded(occluded) => {
                self.window_occluded = occluded;
                trace::mark(if occluded {
                    "window_occluded"
                } else {
                    "window_unoccluded"
                });
                if !occluded && let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::ThemeChanged(_) => {
                self.settings();
                self.force_dirty = true;
                self.sync();
            }
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                self.hints_modifiers_changed();
                if focused {
                    // X11 leaves the urgency hint set until the client clears it.
                    if let Some(window) = &self.window {
                        window.request_user_attention(None);
                    }
                    self.panels.seen_pane = None;
                    self.mark_focused_seen();
                    self.take_over_sizing();
                } else {
                    self.end_sidebar_drag(false);
                    self.end_right_drag(false);
                }
                self.publish_window_state();
                self.cursor_visible = true;
                self.last_cursor_blink = Instant::now();
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.close_window {
            el.exit();
            return;
        }
        if self
            .pending_key_sequence
            .as_ref()
            .is_some_and(|(_, at)| key_sequence_expired(*at, Instant::now()))
        {
            self.pending_key_sequence = None;
            self.result = None;
            self.force_dirty = true;
        }
        if !self.health_pending
            && self.health.due(Instant::now())
            && let Some(proxy) = self.proxy.clone()
        {
            self.health_pending = true;
            let rt = self.rt.clone();
            let presented = self.presented_interruption().map(str::to_owned);
            std::thread::spawn(move || {
                let health = health_banner::read(|m| rt.call_background(m, json!({})).ok());
                // Retry if the acknowledgment sent on presentation did not reach Core.
                if let Some(boot) = presented
                    && health
                        .as_ref()
                        .and_then(|h| h["service_interruption"].as_str())
                        == Some(boot.as_str())
                {
                    restore_flow::acknowledge_interruption(&rt, &boot);
                }
                let restarts = rt.restarts();
                let _ = proxy.send_event(UserEvent::Continuity(restarts, restore_poll(&rt)));
                let _ = proxy.send_event(UserEvent::Health(health));
            });
        }
        self.poll_os_appearance();
        if self.last_announcement_at.elapsed() >= Duration::from_millis(500)
            && let Some(announcement) = self.pending_announcement.take()
        {
            self.last_announcement = announcement;
            self.last_announcement_at = Instant::now();
            self.force_dirty = true;
        }
        let cursor_should_blink = self.cursor_should_blink();
        if cursor_should_blink && self.last_cursor_blink.elapsed() >= Duration::from_millis(500) {
            self.cursor_visible = !self.cursor_visible;
            self.last_cursor_blink = Instant::now();
            if self.overlay == Overlay::Settings {
                self.force_dirty = true;
            }
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        } else if !cursor_should_blink && !self.cursor_visible {
            // A cursor that stopped blinking (setting off, reduced motion) is left lit.
            self.cursor_visible = true;
            self.force_dirty = true;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        if self
            .result
            .as_ref()
            .is_some_and(|(_, started)| started.elapsed() >= Duration::from_secs(2))
        {
            self.result = None;
            self.force_dirty = true;
        }
        if self
            .bell_until
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.bell_until = None;
            if let (Some(window), Some(screen)) = (&self.window, &self.screen) {
                window.set_title(&screen.title);
            }
        }
        self.open_attention_if_allowed();
        self.toast_tick(Instant::now());
        let hints_due = self.hints_tick(Instant::now());
        self.settings_poll();
        let active = self.active_transition();
        let settings_frame = self.settings_frame_due();
        if settings_frame {
            // The sheet's scene is only rebuilt when something marks it dirty, so a fade or a
            // slide needs a rebuild every frame it runs, and one more when it has ended.
            self.force_dirty = true;
        }
        if self.scene_motion_frame(Instant::now()) {
            // Built from the clock on the CPU: a rebuild per frame, and one when it has ended.
            self.force_dirty = true;
        }
        if active {
            if self.toast_fading(Instant::now()) {
                self.toast_was_animating = true;
                self.force_dirty = true;
            }
            if self.focus_ring_moving(Instant::now())
                || self.sidebar_lens_moving(Instant::now())
                || self.ws_slide_pending()
            {
                // The ring is drawn on the CPU-built layer: rebuild it for this frame.
                self.force_dirty = true;
            }
            self.sync();
            if let Some(w) = &self.window {
                w.request_redraw()
            }
            el.set_control_flow(ControlFlow::Poll)
        } else {
            if self.transition.is_some()
                || self.popover_transition.is_some()
                || !self.focus_ring_settled
                || !self.sidebar_lens_settled
                || self.ws_slide_pending()
                || std::mem::take(&mut self.toast_was_animating)
            {
                self.force_dirty = true;
            }
            if self
                .popover_transition
                .is_some_and(|(started, opening)| started.elapsed() >= self.popover_span(opening))
            {
                let closing = self.popover_transition.is_some_and(|(_, opening)| !opening);
                if closing {
                    if self.overlay == Overlay::Settings {
                        self.settings_sheet = None;
                    }
                    self.overlay = Overlay::None;
                }
                self.popover_transition = None;
                if closing {
                    self.open_attention_if_allowed();
                }
            }
            self.sync();
            if settings_frame && let Some(w) = &self.window {
                w.request_redraw();
            }
            self.transition = None;
            let now = Instant::now();
            let result_deadline = self
                .result
                .as_ref()
                .map(|(_, started)| *started + Duration::from_secs(2));
            let next = result_deadline
                .filter(|deadline| *deadline > now)
                .unwrap_or(now + Duration::from_secs(3600));
            let next = announcement_flush_deadline(
                self.last_announcement_at,
                self.pending_announcement.is_some(),
            )
            .map_or(next, |deadline| next.min(deadline));
            // Signal motion: at most one frame per 33 ms (about 30 a second), only for a visible,
            // focused window with a pane that animates; the scene is not rebuilt, only the
            // shader clock moves. A redraw is requested only when the interval has passed, or
            // the redraw itself would wake the loop again at the display rate.
            let next = if self.signal_frames_due() {
                let due = self.last_signal_frame + Duration::from_millis(33);
                if now >= due {
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                    self.last_signal_frame = now;
                    next.min(now + Duration::from_millis(33))
                } else {
                    next.min(due)
                }
            } else {
                next
            };
            let next = if cursor_should_blink {
                next.min(self.last_cursor_blink + Duration::from_millis(500))
            } else {
                next
            };
            // The card's expiry countdown moves once a second while it is open; a confirmation
            // that fades (toasts `all`) redraws once, when it goes.
            let next = if self.overlay == Overlay::Attention
                && self
                    .eligible_request()
                    .is_some_and(|r| request_card::Card::from_request(r).shows_countdown())
            {
                self.force_dirty = true;
                next.min(now + Duration::from_secs(1))
            } else {
                next
            };
            if self.fade_due.is_some_and(|due| due <= now) {
                self.force_dirty = true;
            }
            self.fade_due = self.notices.next_fade(self.toast_mode, now);
            let next = self.fade_due.map_or(next, |fade| next.min(fade));
            let next = self.poll_drop_hover().map_or(next, |wake| next.min(wake));
            let next = hints_due.map_or(next, |due| next.min(due));
            let next = self.cx_tick(now).map_or(next, |due| next.min(due));
            let next = self.toast_wake(now).map_or(next, |wake| next.min(wake));
            let next = self
                .needs_pulse_tick(now)
                .map_or(next, |wake| next.min(wake));
            let next = self
                .pending_key_sequence
                .as_ref()
                .map(|(_, at)| *at + Duration::from_millis(900))
                .filter(|deadline| *deadline > now)
                .map_or(next, |deadline| next.min(deadline));
            let next = match self.panel_refresh_due() {
                Some(due) if due <= now => {
                    self.refresh_panels();
                    next
                }
                Some(due) => next.min(due),
                None => next,
            };
            // The health poll must wake an idle window too (nothing else would for up to an hour).
            let next = if self.health_pending {
                next
            } else {
                self.health
                    .next_due()
                    .map_or(next, |due| next.min(due.max(now)))
            };
            // A pin stops macOS theme-change events, so an idle window still asks the desktop.
            let next = self
                .os_appearance_poll_due()
                .map_or(next, |due| next.min(due.max(now)));
            el.set_control_flow(ControlFlow::WaitUntil(next))
        }
    }
}

// Reports this window's focus and GPU to the service (moved out of app.rs unchanged).
impl App {
    /// Whether the cursor blinks now. The pane cursor blinks when the focused pane's cursor
    /// does (the setting, or what its program asked for with DECSCUSR); the preview in Settings
    /// blinks with the setting. Both stand still for reduced motion and in an unfocused or
    /// hidden window, and nothing is scheduled while neither is showing.
    pub(super) fn cursor_should_blink(&self) -> bool {
        let blink_wanted = match self.overlay {
            Overlay::None => self
                .screen
                .as_ref()
                .is_some_and(|screen| screen.cursor.is_some() && screen.cursor_blink),
            Overlay::Settings => self.settings_cursor_preview_blinks(),
            _ => false,
        };
        blink_wanted && self.motion_allowed() && self.window_focused && !self.window_occluded
    }

    pub(super) fn publish_window_state(&mut self) {
        // Every sync passes here: Settings returns after a card or form it stepped aside for.
        self.settings_return_check();
        #[cfg(feature = "embedded")]
        self.report_window_state();
    }
    #[cfg(feature = "embedded")]
    fn report_window_state(&mut self) {
        let state = windows::WindowState {
            focused: self.window_focused,
            session: self
                .views
                .iter()
                .find(|view| view.pane == self.focused)
                .map(|view| view.session.clone()),
            gpu: self
                .gpu
                .as_ref()
                .map(|g| diagnostics::gpu_json(&g.adapter_info, g.hardware_adapter)),
        };
        if let Some(link) = &mut self.link
            && link.last != state
        {
            link.reporter.set(state.clone());
            link.last = state;
        }
    }
}

/// Screen-reader text for an `agent.*` runtime event. The agent name and
/// state travel in the event's `data` payload.
fn agent_announcement(event: &serde_json::Value) -> String {
    let data = &event["data"];
    match event["kind"].as_str() {
        Some("agent.mail") => {
            let who = data["to"].as_str().filter(|n| !n.is_empty());
            return who.map_or_else(
                || "New agent mail arrived.".to_owned(),
                |who| format!("New agent mail for {who}."),
            );
        }
        Some("agent.mail_ack") => {
            let who = data["agent"].as_str().filter(|n| !n.is_empty());
            return who.map_or_else(
                || "Agent mail was acknowledged.".to_owned(),
                |who| format!("Mail acknowledged for {who}."),
            );
        }
        _ => {}
    }
    let who = data["agent"].as_str().filter(|n| !n.is_empty());
    match (who, data["state"].as_str()) {
        (Some(who), Some(state)) => format!("Agent {who} is now {state}."),
        (Some(who), None) => format!("Agent {who} changed."),
        _ => "An agent changed state.".to_owned(),
    }
}

/// Whether the tool server may register itself with installed agents: only while both the human
/// switch (`mcp.grant`) and the finer `integrations.auto_register` read on. A setting that cannot be
/// read, or is not a plain `true`, means no registration, so an upgraded install that is off stays
/// unregistered.
#[cfg_attr(not(feature = "embedded"), allow(dead_code))]
fn auto_register_allowed(get: impl Fn(&str) -> Option<serde_json::Value>) -> bool {
    ["integrations.auto_register", "mcp.grant"]
        .iter()
        .all(|key| get(key).and_then(|value| value["value"].as_bool()) == Some(true))
}

#[cfg(test)]
mod auto_register_tests {
    use super::auto_register_allowed;
    use serde_json::json;

    fn reads(grant: Option<bool>, auto: Option<bool>) -> bool {
        auto_register_allowed(|key| {
            let value = match key {
                "mcp.grant" => grant,
                "integrations.auto_register" => auto,
                _ => None,
            };
            value.map(|v| json!({ "value": v }))
        })
    }

    #[test]
    fn registration_follows_the_agent_switch_and_refuses_when_unsure() {
        assert!(reads(Some(true), Some(true)));
        assert!(
            !reads(Some(false), Some(true)),
            "the switch off never registers"
        );
        assert!(
            !reads(Some(true), Some(false)),
            "the finer setting off never registers"
        );
        assert!(
            !reads(None, Some(true)),
            "an unreadable switch never registers"
        );
        assert!(!auto_register_allowed(|_| Some(json!({ "value": "yes" }))));
    }
}

#[cfg(test)]
mod announcement_tests {
    use super::agent_announcement;
    use serde_json::json;

    #[test]
    fn agent_announcement_reads_the_data_payload() {
        let event = json!({"kind":"agent.state","data":{"agent":"w1","state":"blocked"}});
        assert_eq!(agent_announcement(&event), "Agent w1 is now blocked.");
        let event = json!({"kind":"agent.seen","data":{"agent":"w1"}});
        assert_eq!(agent_announcement(&event), "Agent w1 changed.");
        assert_eq!(
            agent_announcement(&json!({"kind":"agent.state"})),
            "An agent changed state."
        );
        let mail = json!({"kind":"agent.mail","data":{"to":"review","body":"secret"}});
        assert_eq!(agent_announcement(&mail), "New agent mail for review.");
        assert!(!agent_announcement(&mail).contains("secret"));
        assert_eq!(
            agent_announcement(
                &json!({"kind":"agent.mail_ack","data":{"agent":"review","unread":0}})
            ),
            "Mail acknowledged for review."
        );
    }
}

/// One read for the restored strips and the resume offer: the sessions' continuity, and, only
/// when a program is waiting to be resumed, the counts and the resume records.
fn restore_poll(rt: &Backend) -> Option<Value> {
    let sessions = rt.call_background("session.list", json!({})).ok()?;
    let waiting = sessions
        .as_array()
        .is_some_and(|l| l.iter().any(|s| s["continuity"] == "agent_unavailable"));
    let card_enabled = waiting
        && rt
            .call_background("settings.get", json!({"key": "core.restore_card"}))
            .map_or(true, |v| v["value"] != false);
    let (summary, records) = if waiting {
        (
            rt.call_background("restore.summary", json!({}))
                .unwrap_or_default(),
            rt.call_background("resume.list", json!({}))
                .unwrap_or_default(),
        )
    } else {
        (Value::Null, Value::Null)
    };
    Some(
        json!({"sessions": sessions, "summary": summary, "records": records, "card_enabled": card_enabled}),
    )
}
