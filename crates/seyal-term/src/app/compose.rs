use super::*;

/// Three cycles of the needs-you pulse (1.25 s each).
pub(super) const NEEDS_PULSE: Duration = Duration::from_millis(3750);

/// How far below its place a tab's cards start when the tab is switched to, in points.
const TAB_SWAP_RISE: f32 = 5.0;

/// The rail's empty tile as a screen reader sees it, and as a tooltip says it.
const A11Y_RAIL_EMPTY: u64 = 0x7801_0100;
pub(super) const RAIL_EMPTY_TEXT: &str = "No agents or processes running";

/// Room kept beside the active tab when the strip scrolls it into view.
const FOLLOW_MARGIN: f32 = 14.0;

/// The empty state of a workspace with no tabs.
const EMPTY_TITLE: &str = "No tabs in this workspace";
const EMPTY_DETAIL: &str = "Open a terminal to start working here.";
const EMPTY_BUTTON: &str = "New Tab";

impl App {
    /// How far a pane's header controls have faded in (0 hidden, 1 shown): `wanted` is whether
    /// they should show now, and a change of mind restarts the 160 ms fade from the other end.
    pub(super) fn controls_reveal(&self, pane: &str, wanted: bool) -> f32 {
        self.reveal(&self.header_reveal, pane, wanted, motion::CONTROLS)
    }

    /// How far the header's grab handle has faded in over the program tile (0 tile, 1 arrows).
    pub(super) fn handle_reveal(&self, pane: &str, wanted: bool) -> f32 {
        self.reveal(&self.handle_reveal, pane, wanted, motion::HANDLE)
    }

    fn reveal(
        &self,
        map: &std::cell::RefCell<HashMap<String, (bool, Instant)>>,
        pane: &str,
        wanted: bool,
        span: Duration,
    ) -> f32 {
        if !self.motion_allowed() {
            return if wanted { 1.0 } else { 0.0 };
        }
        let mut map = map.borrow_mut();
        let now = Instant::now();
        let entry = map.entry(pane.to_owned()).or_insert((wanted, now - span));
        if entry.0 != wanted {
            // Resume from where the other direction had got to, not from a jump.
            let was = Self::reveal_at(*entry, now, span);
            *entry = (
                wanted,
                now - span.mul_f32(if wanted { was } else { 1.0 - was }),
            );
        }
        Self::reveal_at(*entry, now, span)
    }

    fn reveal_at((shown, since): (bool, Instant), now: Instant, span: Duration) -> f32 {
        let t = (now.saturating_duration_since(since).as_secs_f32() / span.as_secs_f32())
            .clamp(0.0, 1.0);
        let eased = motion::Curve::EASE_OUT.at(t);
        if shown { eased } else { 1.0 - eased }
    }

    /// True while a header's controls are fading or a tray, a tooltip or a toast is arriving.
    fn small_motion(&self, now: Instant) -> bool {
        if !self.motion_allowed() {
            return false;
        }
        self.header_reveal
            .borrow()
            .values()
            .any(|(_, since)| now.saturating_duration_since(*since) < motion::CONTROLS)
            || self
                .handle_reveal
                .borrow()
                .values()
                .any(|(_, since)| now.saturating_duration_since(*since) < motion::HANDLE)
            || self
                .tray_at
                .is_some_and(|at| now.saturating_duration_since(at) < motion::TRAY)
            || self.hints.tip.arriving(now, motion::TIP).is_some()
            || self
                .inbox_leaving
                .as_ref()
                .is_some_and(|(_, _, at)| now.saturating_duration_since(*at) < motion::SLIDE_OUT)
    }

    /// True while an animation that is built into the scene from the clock is running: the
    /// header controls, the tab tray, a tooltip, an inbox row leaving, a dialog dropping in, or a
    /// popover's chevron. The GPU does not move these; the scene must be rebuilt for each frame.
    fn scene_motion(&self, now: Instant) -> bool {
        self.small_motion(now)
            || self
                .strip
                .as_ref()
                .is_some_and(|s| self.motion_allowed() && s.opened.elapsed() < motion::DROP)
            || self
                .popover_transition
                .is_some_and(|(started, opening)| started.elapsed() < self.popover_span(opening))
            || self.tab_strip.moving(now)
    }

    /// Whether this tick must rebuild the scene for a clock-driven animation: true for every
    /// frame it runs and once more when it has ended (that frame draws it at rest). Idle, and
    /// with motion off, it is false.
    pub(super) fn scene_motion_frame(&mut self, now: Instant) -> bool {
        if self.scene_motion(now) {
            self.scene_motion_settled = false;
            true
        } else {
            !std::mem::replace(&mut self.scene_motion_settled, true)
        }
    }

    pub(super) fn active_transition(&self) -> bool {
        let pane = self
            .transition
            .as_ref()
            .is_some_and(|(t, _)| t.elapsed() < self.pane_duration());
        let popover = self
            .popover_transition
            .as_ref()
            .is_some_and(|(t, opening)| t.elapsed() < self.popover_span(*opening));
        let strip = self
            .strip
            .as_ref()
            .is_some_and(|s| self.motion_allowed() && s.opened.elapsed() < motion::DROP);
        pane || popover
            || strip
            || self.small_motion(Instant::now())
            || self.toast_fading(Instant::now())
            || self.focus_ring_moving(Instant::now())
            || self.sidebar_lens_moving(Instant::now())
            || self.tab_strip.moving(Instant::now())
            || self.ws_sliding(Instant::now())
            || self.settings_animating()
    }
    /// The terminal area while the active workspace has no tabs, where its empty state stands.
    pub(super) fn empty_workspace_rect(&self) -> Option<Rect> {
        (self.views.is_empty() && !self.workspace.is_empty()).then(|| self.geometry().workspace)
    }
    /// The empty state's "New Tab" button: the same `tab.create` as the + control.
    pub(super) fn empty_workspace_button(&self) -> Option<Rect> {
        self.empty_workspace_rect()
            .map(|rect| kit::empty_state_button(rect, EMPTY_DETAIL, EMPTY_BUTTON))
    }
    /// True while the tab strip slides after a workspace switch. The slide is built into the
    /// scene from the clock, so every frame it runs needs a scene rebuild.
    pub(super) fn ws_sliding(&self, now: Instant) -> bool {
        self.ws_slide
            .is_some_and(|(at, _)| now.saturating_duration_since(at) < motion::SWAP)
    }
    /// True from a workspace switch until the frame that draws the slide at rest: the scene
    /// must be rebuilt for each frame of the slide and once more when it ends.
    pub(super) fn ws_slide_pending(&self) -> bool {
        self.ws_slide.is_some()
    }
    /// True while a tab's cards are entering after a tab or workspace switch.
    pub(super) fn entering_tab(&self) -> bool {
        self.tab_swap.is_some()
            && self.transition.as_ref().map(|(started, _)| *started) == self.tab_swap
    }
    /// The panes born in the running transition (empty unless one is running).
    fn born_panes(&self) -> &[String] {
        match (&self.born, &self.transition) {
            (Some((at, panes)), Some((started, _))) if at == started => panes,
            _ => &[],
        }
    }
    /// True while content fades in with the pane transform: a swapped-to tab or a born pane.
    pub(super) fn fading_in(&self) -> bool {
        self.entering_tab() || !self.born_panes().is_empty()
    }
    /// How long the running pane transition lasts: the swap for a tab switch, the born grow
    /// for a new pane, else `fast`.
    pub(super) fn pane_duration(&self) -> Duration {
        if self.entering_tab() {
            motion::SWAP
        } else if !self.born_panes().is_empty() {
            motion::BORN
        } else {
            motion::FAST
        }
    }
    pub(super) fn pane_progress(&self, now: Instant) -> f32 {
        let (entering, born) = (self.entering_tab(), !self.born_panes().is_empty());
        let duration = self.pane_duration();
        self.transition.as_ref().map_or(1.0, |(started, _)| {
            if entering {
                motion::swap_progress(*started, now)
            } else if born {
                motion::born_progress(*started, now)
            } else {
                animation_progress(*started, now, duration)
            }
        })
    }
    /// True while the open overlay is a dialog, the palette or a sheet (`drop`: it falls into
    /// place from its centre), false for a popover or menu hanging from a control (`popin`).
    pub(super) fn popover_drop(&self) -> bool {
        let inline_rename = self.overlay == Overlay::Palette && self.renaming_sidebar_item();
        !inline_rename
            && !matches!(
                self.overlay,
                Overlay::WorkspaceMenu
                    | Overlay::Bell
                    | Overlay::Workspaces
                    | Overlay::Connections
                    | Overlay::Sessions
            )
    }
    /// How long a popover takes to appear (240 ms, a dialog 300 ms, both on the spring) or to
    /// leave (120 ms). Without motion it is instant.
    pub(super) fn popover_span(&self, opening: bool) -> Duration {
        if !self.motion_allowed() {
            Duration::ZERO
        } else if !opening {
            motion::POPOUT
        } else if self.popover_drop() {
            motion::DROP
        } else {
            motion::POP
        }
    }
    /// The popover's progress, 0 to 1 and eased, and whether it is opening.
    pub(super) fn popover_progress(&self, now: Instant) -> (f32, bool) {
        let (raw, opening) = self.popover_raw_progress(now);
        (raw.clamp(0.0, 1.0), opening)
    }
    /// The same before clamping: an opening surface rides the spring and overshoots a little.
    pub(super) fn popover_raw_progress(&self, now: Instant) -> (f32, bool) {
        self.popover_transition
            .map_or((1.0, true), |(started, opening)| {
                let span = self.popover_span(opening);
                let t = if span.is_zero() {
                    1.0
                } else {
                    now.saturating_duration_since(started).as_secs_f32() / span.as_secs_f32()
                };
                let eased = if opening {
                    motion::Curve::SPRING.at(t)
                } else {
                    motion::Curve::EASE_OUT.at(t)
                };
                (eased, opening)
            })
    }
    pub(super) fn pane_transform(&self, view: &PaneView, pane: &PaneGeometry) -> [f32; 5] {
        let entering_tab = self.entering_tab();
        let born = self.born_panes().contains(&view.pane);
        self.transition
            .as_ref()
            .and_then(|(_, old)| old.get(&view.pane))
            .map_or_else(
                || {
                    if born {
                        // A new pane grows from 97% of its size about its centre.
                        let [x, y, w, h] = pane.card;
                        let from = [x + w * 0.015, y + h * 0.015, w * 0.97, h * 0.97];
                        rect_transform(pane.card, from, self.scale, self.scale)
                    } else if entering_tab {
                        // A tab just switched to: its cards rise into place from a few points
                        // below, on the pane transform the GPU interpolates.
                        let mut from = pane.card;
                        from[1] += TAB_SWAP_RISE;
                        rect_transform(pane.card, from, self.scale, self.scale)
                    } else {
                        [0.0, 0.0, 1.0, 1.0, 1.0]
                    }
                },
                |&old| {
                    let from = self.geometry().pane(old).card;
                    rect_transform(pane.card, from, self.scale, self.scale)
                },
            )
    }
    pub(super) fn resize(&mut self, s: winit::dpi::PhysicalSize<u32>, scale: f32) {
        if s.width == 0 || s.height == 0 {
            return;
        }
        self.scale = scale;
        self.viewport_size = (s.width, s.height);
        if let Some(g) = &mut self.gpu {
            g.painter.set_ui_font(&self.ui_font);
            g.painter.set_font_size(self.font_size);
            g.painter.set_font_options(
                self.font_family.clone(),
                self.font_fallback.clone(),
                self.font_italic,
                self.font_ligatures,
                self.line_height,
            );
            self.cell = g.resize(s.width, s.height, scale);
        }
        self.cell_offsets.clear();
        self.pane_sizes.clear();
        self.generation.clear();
        self.force_dirty = true;
        self.sync();
    }
    /// Brings the active title-bar tab into view when it, the number of tabs or the strip's width
    /// changed: a tab chosen by key, click or a new tab never waits out of sight. A wheel scroll
    /// in between is left alone.
    fn follow_active_tab(&mut self) {
        if !chrome::tabs_in_titlebar(self) {
            return;
        }
        let count = active_workspace_tabs(&self.last_layout).len();
        let width = self.geometry().viewport[2];
        let toolbar = Toolbar::new(self, width);
        let Some(strip) = toolbar.strip() else {
            return;
        };
        if !self.tab_strip.follow_due(&self.tab, count, strip.view[2]) {
            return;
        }
        let Some(&(start, each)) = strip.spans.get(strip.active) else {
            return;
        };
        let target = tabstrip::reveal_offset(
            self.tab_strip.target(),
            start,
            each,
            strip.view[2],
            FOLLOW_MARGIN,
        )
        .min(strip.max_offset());
        let motion = self.motion_allowed();
        self.tab_strip.go_to(target, Instant::now(), motion);
    }

    pub(super) fn sync(&mut self) {
        self.profiler.sync_begin();
        let window = self.window.clone();
        if self.rt.is_remote() {
            let mut shown: Vec<String> = self.views.iter().map(|v| v.session.clone()).collect();
            shown.sort();
            shown.dedup();
            self.rt.follow(shown);
        }
        self.publish_window_state();
        self.report_attention_focus();
        #[cfg(target_os = "macos")]
        self.refresh_menu();
        let restarts = self.rt.restarts();
        if restarts != self.seen_restarts {
            // A different service run: its terminals are new ones, whatever their ids.
            self.seen_restarts = restarts;
            self.themed_sessions.clear();
            self.pane_sizes.clear();
            self.generation.clear();
            self.request_layout();
        }
        let current_generations: Vec<_> = self
            .views
            .iter()
            .filter_map(|v| {
                self.rt
                    .generation(&v.session)
                    .map(|generation| (v.session.clone(), generation))
            })
            .collect();
        // Images whose pixels were still on their way are tried again, and shown once they land.
        let retry_images = std::mem::take(&mut self.images_pending);
        if current_generations == self.generation && !self.force_dirty && !retry_images {
            return;
        }
        self.follow_active_tab();
        let mut images = Vec::new();
        let mut images_pending = false;
        let (width, height) = self.viewport_size;
        let geometry = self.geometry();
        let [_, _, logical_width, logical_height] = geometry.viewport;
        let colors = self.chrome_colors();
        self.signal_budget.set(Self::SIGNAL_MOTION_PANES);
        self.signal_animating.set(false);
        let mut underlay = UiScene::default();
        let mut chrome = UiScene::default();
        chrome::shape(&mut underlay, geometry.viewport, 0.0, colors.canvas, [0; 4]);
        let mut s = Screen {
            background: self.current_theme.background,
            foreground: self.current_theme.foreground,
            cols: (width as f32 / self.cell.0).floor().max(1.0) as u16,
            ..Default::default()
        };
        let cols = s.cols as usize;
        let viewport_rows = usize::from((height as f32 / self.cell.1).floor().max(1.0) as u16);
        let storage_limit = self.gpu.as_ref().map_or_else(
            || GpuPainter::default_storage_row_limit(cols),
            |gpu| gpu.painter.storage_row_limit(cols),
        );
        let rows = viewport_rows.min(storage_limit);
        let storage_clipped = rows != viewport_rows;
        let blank = Cell::default();
        let blank_cell = blank.clone();
        s.rows = vec![vec![blank.clone(); cols]; rows];
        let mut gs = Vec::new();
        let mut accessible_panes = Vec::new();
        let identity = [0.0, 0.0, 1.0, 1.0, 1.0];
        let mut cursor_transform = identity;
        let mut cursor_extent = 0;
        let mut cell_transforms = vec![identity; cols * rows];
        let mut cell_offsets = vec![None; cols * rows];
        // Only the title of the tab holding the panes; the tab list is built when a reader asks.
        let active_tab_title = active_workspace_tabs(&self.last_layout)
            .iter()
            .enumerate()
            .find(|(_, tab)| tab["id"] == self.tab.as_str())
            .map_or_else(String::new, |(index, tab)| {
                super::tab_jump::title_of(self, tab, index)
            });
        let mut focused_card = None;
        let mut float_card: Option<[f32; 4]> = None;
        // An unfocused pane's cursor: a hollow cell, as the focused pane's would be if it lost
        // the focus. Drawn over the text in the chrome layer, so it costs no cell instance.
        let mut hollow_cursors: Vec<([f32; 4], [f32; 4], bool)> = Vec::new();
        for view in &self.views {
            let Some((screen, generation)) = self.rt.screen(&view.session) else {
                continue;
            };
            if !self.themed_sessions.contains(&view.session)
                && self.set_session_theme(
                    &view.session,
                    (!self.shell_palette).then(|| self.current_theme.clone()),
                )
            {
                self.themed_sessions.insert(view.session.clone());
            }
            let snap = ScreenSnap { screen, generation };
            gs.push((view.session.clone(), snap.generation));
            let pane = geometry.view(view);
            if view.pane == self.focused && self.views.len() > 1 {
                focused_card = Some(pane.card);
            }
            if view.floating {
                // The card covers whatever tiles lie under it: their cells go. Around it, up to
                // the reach of its shadow and focus ring, only blank cells go (an opaque blank
                // cell would hide both), so the tiles' text stays.
                const HALO: f32 = 40.0;
                let cover = pane.card;
                float_card = Some(cover);
                let cells = |origin: f32, length: f32, cell: f32, count: usize| {
                    let start = ((origin - HALO) * self.scale / cell).floor().max(0.0) as usize;
                    let end = ((origin + length + HALO) * self.scale / cell)
                        .ceil()
                        .max(0.0) as usize;
                    (start.min(count)..end.min(count)).collect::<Vec<_>>()
                };
                let (cw_pt, ch_pt) = (self.cell.0 / self.scale, self.cell.1 / self.scale);
                for yy in cells(cover[1], cover[3], self.cell.1, rows) {
                    for xx in cells(cover[0], cover[2], self.cell.0, cols) {
                        let (left, top) = (xx as f32 * cw_pt, yy as f32 * ch_pt);
                        let under = left < cover[0] + cover[2]
                            && left + cw_pt > cover[0]
                            && top < cover[1] + cover[3]
                            && top + ch_pt > cover[1];
                        let cell = &s.rows[yy][xx];
                        let blank = cell.text.trim().is_empty() && cell.bg == s.background;
                        if under || blank {
                            let at = yy * cols + xx;
                            s.rows[yy][xx] = blank_cell.clone();
                            cell_transforms[at] = identity;
                            cell_offsets[at] = None;
                        }
                    }
                }
            }
            let [x, y] = pane.slot;
            let [cw, ch] = pane.size;
            let pane_transform = self.pane_transform(view, &pane);
            let motion = [
                pane_transform[0],
                pane_transform[1],
                pane_transform[2],
                pane_transform[3],
            ];
            underlay.set_pane_transform(motion);
            let metadata = self.panels.pane_metadata(&view.pane);
            let process = metadata.and_then(|row| row.process.as_deref());
            let tile = metadata.and_then(|row| row.tile.as_deref());
            let status = metadata.and_then(panels::PaneRow::agent_status);
            let edge_status = status.filter(|_| self.appearance.show_status);
            let card_body = chrome::rgb(if snap.screen.rows.is_empty() {
                self.current_theme.background
            } else {
                snap.screen.background
            });
            let header_colors = colors.on_card(card_body);
            chrome::card(
                &mut underlay,
                pane.card,
                colors,
                card_body,
                Some(colors.pane_edge(edge_status, self.appearance.signals)),
                if view.floating {
                    super::tokens::Elevation::Floating
                } else {
                    super::tokens::Elevation::Card
                },
            );
            let model_pane = self.last_layout["model"]["panes"]
                .as_array()
                .and_then(|panes| panes.iter().find(|pane| pane["id"] == view.pane));
            let cwd = metadata
                .and_then(|row| row.cwd.as_deref())
                .or(snap.screen.cwd.as_deref())
                .or_else(|| model_pane.and_then(|pane| pane["cwd"].as_str()));
            let directory_name = cwd
                .filter(|_| self.appearance.show_cwd)
                .map(tabstrip::cwd_name);
            let title = model_pane
                .and_then(|pane| pane["title_override"].as_str())
                .or(directory_name.as_deref())
                .unwrap_or("Terminal");
            accessible_panes.push(AccessiblePane {
                id: view.pane.clone(),
                screen: Arc::clone(&snap.screen),
                header: pane.header,
                pop_out: self.pop_out_state(&view.pane),
                zoomed: self.zoomed(&view.pane),
                title: title.to_owned(),
                tab: active_tab_title.clone(),
                process_description: {
                    let process = metadata.and_then(|row| {
                        row.process_description(
                            self.appearance.show_process,
                            self.appearance.show_status,
                        )
                    });
                    match self.pane_location(metadata) {
                        Some(place) => {
                            let at = match place.link {
                                Some(link) => format!("Runs on {}, {}", place.label, link.word()),
                                None => format!("Runs on {}", place.label),
                            };
                            Some(match process {
                                Some(process) => format!("{process}. {at}"),
                                None => at,
                            })
                        }
                        None => process,
                    }
                },
            });
            let cwd = cwd.map(display_cwd).filter(|path| path != title);
            let location = self.pane_location(metadata);
            chrome::header(
                &mut underlay,
                self,
                view,
                pane.header,
                chrome::HeaderText {
                    title,
                    cwd: cwd.as_deref(),
                    process,
                    tile,
                    status,
                    location: location.as_ref(),
                },
                header_colors,
            );
            let pulsing = self.needs_pulsing(&view.pane, edge_status, Instant::now());
            chrome::signal_halo_pulsing(
                &mut underlay,
                self,
                pane.card,
                edge_status,
                colors,
                pulsing,
            );
            if self.appearance.show_header && self.broadcasting(&view.pane) {
                chrome::broadcast_badge(&mut underlay, pane.header, colors);
            }
            failed_marks::draw(&mut underlay, pane.content, ch, &snap.screen.marks);
            underlay.set_pane_transform([0.0, 0.0, 1.0, 1.0]);
            if cw == 0 || ch == 0 {
                continue;
            }
            let target_size = (cw as u16, ch as u16);
            if self.pane_sizes.get(&view.pane) != Some(&target_size) {
                let cell = (self.cell.0.round() as u32, self.cell.1.round() as u32);
                let params =
                    self.rt
                        .resize_params(&view.session, target_size.0, target_size.1, cell);
                if let (Some(worker), Some(proxy)) = (&self.resize_dispatch, self.proxy.clone()) {
                    if !self.resizes_pending.contains(&view.session) {
                        let (pane, session) = (view.pane.clone(), view.session.clone());
                        if worker.submit(move |worker| {
                            let applied = resize_terminal(
                                |method, params| worker.call(method, params),
                                params,
                            );
                            let _ = proxy.send_event(UserEvent::ResizeReady(
                                pane,
                                session,
                                target_size,
                                cell,
                                applied,
                            ));
                        }) {
                            self.resizes_pending.insert(view.session.clone());
                        }
                    }
                } else if self.proxy.is_none()
                    && resize_terminal(|method, params| self.rt.call(method, params), params)
                {
                    self.pane_sizes.insert(view.pane.clone(), target_size);
                }
            }
            images_pending |= pane_images(
                &mut images,
                self.gpu.as_mut().map(|g| &mut g.painter),
                &self.rt,
                &view.session,
                &snap.screen,
                PaneArea {
                    origin: [pane.content[0] * self.scale, pane.content[1] * self.scale],
                    size: [cw as f32 * self.cell.0, ch as f32 * self.cell.1],
                    cell: self.cell,
                },
            );
            let cell_index = |xx, yy| (y + yy) * cols + x + xx;
            for (yy, row) in snap.screen.rows.iter().take(ch).enumerate() {
                let start = cell_index(0, yy);
                let len = row.len().min(cw).min((rows * cols).saturating_sub(start));
                if len == 0 {
                    break;
                }
                cell_transforms[start..start + len].fill(pane_transform);
                s.rows[y + yy][x..x + len].clone_from_slice(&row[..len]);
                cell_offsets[start..start + len].fill(Some(pane.offset));
            }
            if view.pane == self.focused {
                s.cursor = snap.screen.cursor.and_then(|cursor| {
                    let (xx, yy) = (usize::from(cursor.x), usize::from(cursor.y));
                    let slot = cell_index(xx, yy);
                    if xx >= cw
                        || yy >= ch
                        || slot >= rows * cols
                        || cell_offsets.get(slot).copied().flatten().is_none()
                    {
                        return None;
                    }
                    cursor_extent = (cw - xx).min(rows * cols - slot);
                    Some(seyal_protocol::screen::Cursor {
                        x: (slot % cols) as u16,
                        y: (slot / cols) as u16,
                    })
                });
                cursor_transform = pane_transform;
                // What the focused terminal reports: the settings' shape and blink, or what its
                // program asked for with DECSCUSR while that is active.
                s.cursor_blink = snap.screen.cursor_blink;
                s.cursor_style = snap.screen.cursor_style;
                s.title = snap.screen.title.clone();
            } else if let Some(cursor) = snap.screen.cursor
                && usize::from(cursor.x) < cw
                && usize::from(cursor.y) < ch
            {
                hollow_cursors.push((
                    [
                        pane.content[0] + f32::from(cursor.x) * self.cell.0 / self.scale,
                        pane.content[1] + f32::from(cursor.y) * self.cell.1 / self.scale,
                        self.cell.0 / self.scale,
                        self.cell.1 / self.scale,
                    ],
                    motion,
                    view.floating,
                ));
            }
        }
        self.draw_focus_ring(&mut underlay, focused_card, colors);
        if let Some(cursor) = s.cursor.filter(|_| self.overlay == Overlay::None) {
            let start = usize::from(cursor.y) * cols + usize::from(cursor.x);
            for (offset, ch) in self.preedit.chars().take(cursor_extent).enumerate() {
                let index = start + offset;
                s.rows[index / cols][index % cols].text = ch.to_string();
            }
        }
        self.panels.slide_spans = Default::default();
        let toolbar = Toolbar::new(self, logical_width);
        toolbar.draw(&mut chrome, self, logical_width, colors);
        if self.overlay == Overlay::None {
            for (rect, motion, on_card) in hollow_cursors {
                // A cursor under the floating card is hidden by it.
                if float_card.is_some_and(|card| {
                    rect[0] < card[0] + card[2]
                        && rect[0] + rect[2] > card[0]
                        && rect[1] < card[1] + card[3]
                        && rect[1] + rect[3] > card[1]
                }) && !on_card
                {
                    continue;
                }
                let mut ink = colors.accent;
                ink[3] = 210;
                chrome.set_pane_transform(motion);
                chrome::shape(&mut chrome, rect, 2.0, [0; 4], ink);
            }
            chrome.set_pane_transform([0.0, 0.0, 1.0, 1.0]);
        }
        if let Some((axis, position)) = self.resize_preview {
            let [x, y, w, h] = geometry.workspace;
            let line = match axis {
                DividerAxis::Vertical => [position - 1.0, y, 2.0, h],
                DividerAxis::Horizontal => [x, position - 1.0, w, 2.0],
            };
            chrome::shape(&mut chrome, line, 1.0, colors.accent, [0; 4]);
        }
        if let Some(pane) = &self.drops.highlight
            && let Some(view) = self.views.iter().find(|view| &view.pane == pane)
        {
            let [r, g, b, _] = colors.accent;
            chrome::shape(
                &mut chrome,
                geometry.view(view).card,
                8.0,
                [r, g, b, 40],
                colors.accent,
            );
        }
        if let Some((target, edge)) = &self.drop_preview
            && let Some(view) = self.views.iter().find(|view| &view.pane == target)
        {
            let rect = pane_drop_indicator(geometry.view(view).card, edge);
            let [r, g, b, _] = colors.accent;
            chrome::shape(&mut chrome, rect, 8.0, [r, g, b, 57], colors.accent);
        }
        if self
            .drop_preview
            .as_ref()
            .is_some_and(|(_, edge)| edge == "newtab")
        {
            let [r, g, b, _] = colors.accent;
            chrome::shape(
                &mut chrome,
                [0.0, 0.0, geometry.viewport[2], super::scene::TITLE_HEIGHT],
                0.0,
                [r, g, b, 40],
                colors.accent,
            );
            chrome::banner(
                &mut chrome,
                geometry.workspace,
                colors,
                "Drop to move into a new tab",
            );
        }
        if let Some(drag) = self.tab_drag.as_ref().filter(|d| d.moved)
            && let Some(to) = drag.to
        {
            let tabs = active_workspace_tabs(&self.last_layout);
            let from = tabs.iter().position(|t| t["id"] == drag.tab);
            let target = tabs.get(to).and_then(|t| t["id"].as_str());
            if let (Some(from), Some(target)) = (from, target)
                && let Some((rect, _)) =
                    toolbar.tab_slots().into_iter().find(|(_, id)| id == target)
            {
                let x = if to > from {
                    rect[0] + rect[2] + 1.0
                } else {
                    rect[0] - 3.0
                };
                chrome::shape(
                    &mut chrome,
                    [x, rect[1], 3.0, rect[3]],
                    1.5,
                    colors.accent,
                    [0; 4],
                );
            }
        }
        if let Some(link) = &self.hover_link
            && let Some(view) = self.views.iter().find(|v| v.session == link.session)
        {
            let pane = geometry.view(view);
            for &(x, y, len) in &link.spans {
                let r = geometry.span_rect(&pane, x, y, len);
                chrome::shape(
                    &mut chrome,
                    [r[0], r[1] + r[3] - 2.0, r[2], 1.5],
                    0.0,
                    colors.accent,
                    [0; 4],
                );
            }
        }
        if self.overlay == Overlay::Find
            && let Some(find) = &self.find
        {
            if let Some((row, start, len)) = find.hit
                && let Some(view) = self.views.iter().find(|v| v.session == find.session)
            {
                let pane = geometry.view(view);
                let r = geometry.span_rect(&pane, start, row, len.max(1));
                let [cr, cg, cb, _] = colors.accent;
                chrome::shape(&mut chrome, r, 2.0, [cr, cg, cb, 70], colors.accent);
            }
            chrome::find_bar(
                &mut chrome,
                geometry.workspace,
                colors,
                &find.query,
                &self.find_status(),
                find.case_sensitive,
            );
        }
        let pointer = self.logical_pointer();
        // The panels' widths ease (300 ms) while the layout beside them has already snapped:
        // the sidebar and the right panel are drawn at the animated width, never the panes.
        let (now, motion_ok) = (Instant::now(), self.motion_allowed());
        let dragging = self.sidebar_drag.is_some() || self.right_drag.is_some();
        let left = Self::glide_panel(
            &mut self.left_panel_tween,
            geometry.left_panel,
            now,
            motion_ok && !dragging,
        );
        let right = Self::glide_panel(
            &mut self.right_panel_tween,
            geometry.right_panel,
            now,
            motion_ok && !dragging,
        );
        let widths_moving = self.panel_widths_moving(now);
        for (full, layout) in self
            .panel_full
            .iter_mut()
            .zip([geometry.left_panel, geometry.right_panel])
        {
            if let Some(rect) = layout {
                *full = rect[2];
            }
        }
        let panel_full = self.panel_full;
        if let Some(rect) = left {
            let lens = &mut self.sidebar_lens;
            // While the width eases the rows move every frame: the lens follows them exactly.
            let lens_motion = motion_ok && !widths_moving;
            let mut glide = |target: Option<[f32; 4]>| {
                let target = target?;
                let tween = lens.get_or_insert_with(|| motion::RectTween::rest(target, now));
                tween.retarget(target, now, motion::MID, motion::Curve::SPRING, lens_motion);
                Some(tween.at(now))
            };
            let start = chrome.len();
            panels::draw_sidebar_with(
                &mut chrome,
                rect,
                &self.panels,
                pointer,
                colors,
                &self.appearance,
                Some(&mut glide),
            );
            // Changing between the full list and the rail fades the new content in over the
            // sidebar's surface (the first command), while the width eases.
            if self.sidebar_rail != Some(self.panels.rail_shown()) {
                if self.sidebar_rail.is_some() && motion_ok {
                    self.sidebar_mode_at = Some(now);
                }
                self.sidebar_rail = Some(self.panels.rail_shown());
            }
            if let Some(at) = self.sidebar_mode_at {
                let t =
                    now.saturating_duration_since(at).as_secs_f32() / motion::FAST.as_secs_f32();
                if t >= 1.0 {
                    self.sidebar_mode_at = None;
                } else {
                    chrome.fade_from(start + 1, motion::Curve::EASE_OUT.at(t));
                }
            }
            let host = self.panels.sidebar_view(rect).host;
            super::connections::draw_chip(
                &mut chrome,
                host,
                &self.host_chip(),
                self.panels.rail_shown(),
                self.overlay == Overlay::Connections
                    || (self.overlay == Overlay::None && super::scene::contains(host, pointer)),
                colors,
            );
            fade_with_width(&mut chrome, start, rect, panel_full[0]);
        }
        if let Some(rect) = right {
            let start = chrome.len();
            panels::draw_right(&mut chrome, rect, &self.panels, pointer, colors);
            fade_with_width(&mut chrome, start, rect, panel_full[1]);
        }
        if let Some(rect) = self.empty_workspace_rect() {
            kit::empty_state(
                &mut chrome,
                rect,
                process_tile::TileKind::Process(None),
                EMPTY_TITLE,
                EMPTY_DETAIL,
                Some((EMPTY_BUTTON, kit::ButtonKind::Secondary)),
                colors,
            );
        }
        agent_ui::draw_cards(
            &mut chrome,
            geometry.workspace,
            colors,
            &agent_ui::cards(&self.handovers),
        );
        let result = self
            .result
            .as_ref()
            .filter(|(_, t)| t.elapsed() < Duration::from_secs(2))
            .map(|(message, _)| message.as_str());
        let target = self
            .hover_link
            .as_ref()
            .and_then(|h| h.target.as_deref())
            .map(|t| format!("Link goes to {t}"));
        let banner = result.or(target.as_deref()).or({
            if storage_clipped {
                Some("GPU buffer limit reached · Some cells are outside the render buffer")
            } else if self.copy_mode {
                Some("Copy mode · arrows move · V select · Y yank · Esc exit")
            } else if self.window_mode {
                Some("Window mode · HJKL focus · D/S split · Esc exit")
            } else {
                self.layout_notice
                    .as_deref()
                    .or_else(|| self.health.text())
                    .or(self.update_notice.as_deref())
            }
        });
        if let Some(message) = banner {
            chrome::banner(&mut chrome, geometry.workspace, colors, message);
        }
        popover::draw_pane_close(self, &mut chrome, &geometry);
        panels::draw_popups(
            &mut chrome,
            &self.popup_layout(),
            pointer,
            colors,
            Instant::now(),
            self.motion_allowed(),
        );
        self.draw_hints(&mut chrome, &toolbar, &geometry, colors);
        if self.overlay != Overlay::None {
            s.cursor = None;
            draw_overlay(self, &mut chrome, logical_width, logical_height);
        } else if self.pane_drag.is_none()
            && self.resize_drag.is_none()
            && self.float_drag.is_none()
            && self.pane_progress(Instant::now()) >= 1.0
            && let Some((pane, rect, control)) = self.header_control_at(self.logical_pointer())
        {
            chrome::header_tooltip(
                &mut chrome,
                rect,
                &format!(
                    "{}  ·  {}",
                    control.label_for(self.zoomed(pane), self.floating_pane() == Some(pane)),
                    control.shortcut()
                ),
                geometry.viewport,
                colors,
            );
        } else if self.appearance.show_cwd
            && let Some((row, cwd)) = geometry
                .left_panel
                .filter(|rect| contains(*rect, pointer))
                .and_then(|rect| self.panels.pane_directory_at(rect, pointer))
                .or_else(|| {
                    let (view, pane, point) = self.pane_at(pointer)?;
                    if !contains(pane.header, point) {
                        return None;
                    }
                    Some((
                        pane.header,
                        self.panels.pane_metadata(&view.pane)?.cwd.as_deref()?,
                    ))
                })
        {
            chrome::header_tooltip(
                &mut chrome,
                row,
                &display_cwd(cwd),
                geometry.viewport,
                colors,
            );
        }
        if gs != self.generation || self.force_dirty || retry_images {
            self.images_pending = images_pending;
            if let Some(g) = &mut self.gpu {
                g.painter.set_images(&images);
            }
            self.images = images;
            let total_rows = s.rows.len();
            let changed_rows = self.screen.as_ref().map_or_else(
                || (0..total_rows).collect(),
                |previous| damage::changed_rows(&previous.rows, &s.rows),
            );
            let changed_rows = damage::with_geometry(
                changed_rows,
                cols,
                total_rows,
                &self.cell_offsets,
                &cell_offsets,
                &self.cell_transforms,
                &cell_transforms,
            );
            self.glide_lenses(&mut chrome, Instant::now());
            self.slide_workspace_tabs(&mut chrome, Instant::now());
            let viewport = [
                self.viewport_size.0 as f32 / self.scale,
                self.viewport_size.1 as f32 / self.scale,
            ];
            self.popover_origin = chrome
                .popover_origin(
                    viewport,
                    if self.popover_drop() {
                        gpu::Anchor::Center
                    } else if self.overlay == Overlay::Connections {
                        gpu::Anchor::BottomLeft
                    } else {
                        gpu::Anchor::TopLeft
                    },
                )
                .map_or([0.0; 2], |[x, y]| [x * self.scale, y * self.scale]);
            self.sidebar_lens_settled = !self.sidebar_lens_moving(Instant::now());
            if let Some(g) = &mut self.gpu {
                g.painter.set_underlay(&underlay, self.scale);
                g.painter.set_ui(&chrome, self.scale);
                if !changed_rows.is_empty() {
                    g.painter.upload_rows_positioned_animated(
                        &s,
                        &changed_rows,
                        &cell_offsets,
                        &cell_transforms,
                    );
                }
            }
            self.generation = gs;
            self.force_dirty = false;
            self.cell_transforms = cell_transforms;
            self.cell_offsets = cell_offsets;
            self.underlay = underlay;
            self.chrome = chrome;
            self.cursor_transform = cursor_transform;
            self.screen = Some(s);
            if let Some(pane) = accessible_panes.iter().find(|pane| pane.id == self.focused)
                && let Some(text) = latest_nonempty_line(&pane.screen)
            {
                (
                    self.last_announcement,
                    self.pending_announcement,
                    self.last_announcement_at,
                ) = throttle_announcement(
                    &self.last_announcement,
                    self.pending_announcement.take(),
                    self.last_announcement_at,
                    text,
                    Instant::now(),
                );
            }
            if let (Some(window), Some(cursor)) = (
                &window,
                self.screen.as_ref().and_then(|screen| screen.cursor),
            ) {
                window.set_ime_cursor_area(
                    winit::dpi::PhysicalPosition::new(
                        {
                            let offset = self.cell_offsets
                                [usize::from(cursor.y) * cols + usize::from(cursor.x)]
                            .unwrap_or_default();
                            f64::from(f32::from(cursor.x) * self.cell.0 + offset[0])
                        },
                        {
                            let offset = self.cell_offsets
                                [usize::from(cursor.y) * cols + usize::from(cursor.x)]
                            .unwrap_or_default();
                            f64::from(f32::from(cursor.y) * self.cell.1 + offset[1])
                        },
                    ),
                    winit::dpi::PhysicalSize::new(
                        self.cell.0.max(1.0) as u32,
                        self.cell.1.max(1.0) as u32,
                    ),
                );
            }
            // Built only when a screen reader is attached: nothing here runs otherwise.
            if let Some(mut adapter) = self.accessibility.take() {
                let mut ids = std::mem::take(&mut self.accessibility_ids);
                adapter.update_if_active(|| {
                    self.accessible_tree(&mut ids, &accessible_panes, &geometry)
                });
                self.accessibility_ids = ids;
                self.accessibility = Some(adapter);
            }
            if let Some(window) = &window {
                window.request_redraw();
            }
        }
        self.profiler.sync_end();
    }
    /// The accessibility tree of the current frame.
    pub(super) fn accessible_tree(
        &self,
        ids: &mut AccessibilityIds,
        accessible_panes: &[AccessiblePane],
        geometry: &Geometry,
    ) -> TreeUpdate {
        // The same request the popover draws and the keys answer; the screen reader gets the
        // same escaped text, in reading order.
        let shown = self.eligible_request().map(|request| {
            let [_, _, w, h] = geometry.viewport;
            let (card, laid) = self.lay_out_card(request, w, h);
            let text = laid
                .items
                .iter()
                .filter_map(|item| match item {
                    super::request_layout::Item::Text { text, .. } if !text.is_empty() => {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(". ");
            let drawn = self
                .drawn_approval
                .borrow()
                .as_ref()
                .is_some_and(|(d, _)| d == request["id"].as_str().unwrap_or(""));
            let question = !matches!(card.kind, super::request_card::Kind::Approve(_));
            let _ = drawn;
            (text, laid.controls, question)
        });
        let (approval_text, card_controls, question) =
            shown.unwrap_or((String::new(), vec![], false));
        // The paste prompt is read the same way: its text and its two buttons.
        let paste = (self.overlay == Overlay::Paste)
            .then_some(self.paste_summary.as_ref())
            .flatten()
            .map(|summary| {
                let [_, _, w, h] = geometry.viewport;
                let laid = super::paste_card::lay_out(summary, self.paste_focus, (w, h));
                let text = laid
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        super::request_layout::Item::Text { text, .. } if !text.is_empty() => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(". ");
                (text, laid.controls)
            });
        let mut panel_nodes =
            panels::accessible_panels(&self.panels, geometry.right_panel.is_some());
        // Pop-ups that are up: one row each (press it to dismiss), so a reader can reach them.
        let popups = self.popup_layout();
        if !popups.is_empty() {
            panel_nodes.push(panels::AccessiblePanel {
                id: accessibility::A11Y_POPUPS,
                label: "Notifications".into(),
                rows: popups
                    .iter()
                    .enumerate()
                    .flat_map(|(i, p)| {
                        let first = (
                            accessibility::A11Y_POPUPS + 1 + i as u64,
                            format!(
                                "{}. {} Press to {}.",
                                p.title,
                                p.rows.join(" "),
                                if p.attention {
                                    "close it for later"
                                } else {
                                    "dismiss"
                                }
                            ),
                            false,
                        );
                        let jump = p.jump.map(|_| {
                            (
                                accessibility::A11Y_POPUPS + 9 + i as u64,
                                format!("Jump to the agent: {}", p.rows.join(" ")),
                                false,
                            )
                        });
                        std::iter::once(first).chain(jump)
                    })
                    .collect(),
            });
        }
        if self.overlay == Overlay::Bell {
            panel_nodes.push(self.accessible_inbox());
        }
        if self.overlay == Overlay::Connections {
            panel_nodes.push(self.accessible_connections());
        }
        if geometry
            .left_panel
            .is_some_and(|rect| self.panels.sidebar_view(rect).host[2] > 0.0)
        {
            panel_nodes.push(self.accessible_host_chip());
        }
        if let Some(rect) = geometry.left_panel
            && self.panels.rail_shown()
            && self.panels.sidebar_view(rect).agents.empty.is_some()
        {
            // The rail's quiet tile has no text: say what it stands for.
            panel_nodes.push(panels::AccessiblePanel {
                id: A11Y_RAIL_EMPTY - 1,
                label: "Agents and processes".into(),
                rows: vec![(A11Y_RAIL_EMPTY, RAIL_EMPTY_TEXT.into(), false)],
            });
        }
        if geometry.left_panel.is_some() {
            panel_nodes.insert(0, ids.navigation_panel(&self.panels, self.appearance));
        } else {
            ids.clear_navigation();
        }
        let accessible_tabs: Vec<AccessibleTab> = active_workspace_tabs(&self.last_layout)
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                let selected = tab["id"] == self.tab.as_str();
                Some(AccessibleTab {
                    key: tab["id"].as_str()?.to_owned(),
                    label: super::tab_jump::title_of(self, tab, index),
                    selected,
                    status: self
                        .panels
                        .tab_status(tab["id"].as_str()?)
                        .filter(|_| self.appearance.show_status)
                        .map(super::appearance::Status::label),
                })
            })
            .collect();
        let (settings_controls, settings_notes) = if self.overlay == Overlay::Settings {
            self.settings_tree()
        } else {
            (Vec::new(), Vec::new())
        };
        let settings_focus = self.settings_sheet.as_ref().and_then(|sheet| {
            settings_controls
                .iter()
                .position(|hit| hit.target == sheet.focus)
        });
        // A closed pane's undo notice is announced like any other status change.
        let toast_announcement = self.undo_toast.as_ref().map(|t| {
            let undo = if t.toast.can_undo {
                " Undo is available."
            } else {
                ""
            };
            format!("{}. {}{undo}", t.toast.title, t.toast.body)
        });
        accessibility_tree(
            ids,
            accessible_panes,
            &self.focused,
            self.scale,
            match self.overlay {
                Overlay::Palette if self.renaming_sidebar_item() => {
                    AccessibleOverlay::WorkspaceRename {
                        labels: self.sidebar_rename_labels(),
                        action: if self.editing_workspace_color() {
                            "Apply"
                        } else {
                            "Rename"
                        },
                        enabled: self.sidebar_edit_can_apply(),
                        name: &self.query,
                        selected: self.selected,
                    }
                }
                Overlay::Palette if self.form.is_some() => self
                    .form
                    .as_ref()
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Form),
                Overlay::Palette => AccessibleOverlay::Palette {
                    query: &self.query,
                    actions: &self.filtered,
                    selected: self.selected,
                    advanced: self.palette_advanced,
                },
                Overlay::Attention => AccessibleOverlay::Attention {
                    approval_text: if approval_text.is_empty() {
                        "Request"
                    } else {
                        &approval_text
                    },
                    controls: &card_controls,
                    focus: self.card_focus,
                    question,
                    focused: self.attention_focused,
                },
                Overlay::Paste => match &paste {
                    Some((text, controls)) => AccessibleOverlay::Attention {
                        approval_text: text,
                        controls,
                        focus: self.paste_focus,
                        question: false,
                        focused: true,
                    },
                    None => AccessibleOverlay::None,
                },
                Overlay::WorkspaceMenu => self
                    .panels
                    .workspace_menu
                    .as_ref()
                    .map_or(AccessibleOverlay::None, |menu| {
                        AccessibleOverlay::SidebarMenu(menu, self.selected)
                    }),
                Overlay::Settings => AccessibleOverlay::Settings {
                    controls: &settings_controls,
                    focused: settings_focus,
                    notes: &settings_notes,
                },
                Overlay::Quit => self
                    .quit
                    .as_ref()
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Quit),
                Overlay::Confirm => self
                    .confirm
                    .as_ref()
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Confirm),
                _ => self
                    .strip
                    .as_ref()
                    .filter(|s| self.views.iter().any(|v| v.pane == s.pane))
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Strip),
            },
            toast_announcement
                .as_deref()
                .unwrap_or_else(|| self.announcement_now()),
            AccessibleLists {
                panels: &panel_nodes,
                tabs: &accessible_tabs,
            },
        )
    }
    pub(super) fn render_snapshot(&self, painter: &mut GpuPainter) -> Result<FrameTexture, String> {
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
                clock: 0.0,
            },
        )
    }
    /// A frame whose approval text the renderer had to cut did not show the request in full:
    /// forget it, so it cannot be answered from that frame (the refusal text explains where to
    /// read it).
    pub(super) fn note_frame_clipped(&self, clipped: bool) {
        if clipped {
            *self.drawn_approval.borrow_mut() = None;
        }
    }

    pub(super) fn draw(&mut self) {
        self.profiler.frame_begin(perf::WakeReason::Other);
        let now = Instant::now();
        let pane_progress = self.pane_progress(now);
        let (popover_progress, popover_opening) = self.popover_progress(now);
        let (popover_raw, _) = self.popover_raw_progress(now);
        let popover_drop = self.popover_drop();
        let clock = self.signal_clock();
        let swap_fade = self.fading_in();
        let popover_origin = self.popover_origin;
        let mut clipped = false;
        if let (Some(w), Some(g), Some(s)) = (&self.window, &mut self.gpu, &self.screen) {
            match g.draw_animated(
                w,
                s,
                self.cursor_visible || !s.cursor_blink,
                FrameAnimation {
                    cursor_transform: self.cursor_transform,
                    pane_progress,
                    popover_progress,
                    popover_opening,
                    swap_fade,
                    popover_origin,
                    popover_raw,
                    popover_drop,
                    clock,
                },
                &mut self.profiler,
            ) {
                Ok(()) => clipped = g.painter.approval_clipped(),
                Err(e) => eprintln!("terminal frame failed: {e}"),
            }
        }
        self.note_frame_clipped(clipped);
        self.profiler.frame_end();
    }
}

/// Adds the inline images a pane shows to `out`, fetching pixels for those the GPU lacks.
/// True if some pixels are still on their way. Cells anchor images, so they scroll with the
/// text; the pane's text area clips them.
pub(super) fn pane_images(
    out: &mut Vec<ImageDraw>,
    mut painter: Option<&mut GpuPainter>,
    rt: &Backend,
    session: &str,
    screen: &Screen,
    area: PaneArea,
) -> bool {
    let mut pending = false;
    let [ox, oy] = area.origin.map(f32::round);
    let clip = [
        ox.max(0.0) as u32,
        oy.max(0.0) as u32,
        area.size[0].round().max(0.0) as u32,
        area.size[1].round().max(0.0) as u32,
    ];
    for p in &screen.images {
        let key = (session.to_owned(), p.id, p.generation);
        let mut pixels = None;
        if !painter.as_deref_mut().is_some_and(|g| g.has_image(&key)) {
            match rt.image(session, p.id, p.generation) {
                ImageFetch::Ready(image) => {
                    if painter
                        .as_deref()
                        .is_some_and(|g| !g.image_fits(image.width, image.height))
                    {
                        continue;
                    }
                    pixels = Some(image);
                }
                ImageFetch::Pending => {
                    pending = true;
                    continue;
                }
                ImageFetch::Failed => continue,
            }
        }
        out.push(ImageDraw {
            key,
            pixels,
            dst: [
                ox + p.col as f32 * area.cell.0 + p.x_offset as f32,
                oy + p.row as f32 * area.cell.1 + p.y_offset as f32,
                p.width as f32,
                p.height as f32,
            ],
            source: p.source,
            clip,
            above: p.z >= 0,
        });
    }
    pending
}
impl App {
    /// The focus ring around the focused card when a tab has more than one pane. It glides
    /// (spring, `motion::MID`) from the card that had focus, on its own layer over the cards, so
    /// no terminal content moves; without motion, or on another tab, it snaps.
    fn draw_focus_ring(
        &mut self,
        underlay: &mut UiScene,
        card: Option<[f32; 4]>,
        colors: chrome::ChromeColors,
    ) {
        let Some(card) = card else {
            self.focus_ring = None;
            self.focus_ring_settled = true;
            return;
        };
        let now = Instant::now();
        let motion_ok = self.motion_allowed();
        let tab = self.tab.clone();
        let ring = match &mut self.focus_ring {
            Some((ring_tab, ring)) if *ring_tab == tab => {
                ring.retarget(card, now, motion::MID, motion::Curve::SPRING, motion_ok);
                *ring
            }
            _ => {
                let ring = motion::RectTween::rest(card, now);
                self.focus_ring = Some((tab, ring));
                ring
            }
        };
        self.focus_ring_settled = ring.is_done(now);
        let [x, y, w, h] = ring.at(now);
        let radius = colors.metrics.pane_radius;
        // The design's focus tokens: a 1.5 pt line at 75% accent, a 14% halo band behind it, and
        // a soft glow of two fainter bands (a blurred shadow would bleed over the card).
        let with_alpha = |alpha: u8| {
            let mut c = colors.accent;
            c[3] = alpha;
            c
        };
        underlay.set_pane_transform([0.0, 0.0, 1.0, 1.0]);
        for (grow, width, alpha) in [(12.0, 4.0, 6), (8.0, 4.0, 14), (4.0, 3.5, 36)] {
            underlay.shape(super::gpu::UiShape {
                rect: [x - grow, y - grow, w + 2.0 * grow, h + 2.0 * grow],
                border: with_alpha(alpha),
                border_width: Some(width),
                radii: [radius + grow; 4],
                ..super::gpu::UiShape::default()
            });
        }
        underlay.shape(super::gpu::UiShape {
            rect: [x - 0.5, y - 0.5, w + 1.0, h + 1.0],
            border: with_alpha(191),
            border_width: Some(1.5),
            radii: [radius + 0.5; 4],
            ..super::gpu::UiShape::default()
        });
    }

    /// The rect a side panel is drawn at: its layout rect, eased from the previous one over
    /// `motion::MID` (a panel that appears grows from, and one that goes shrinks to, zero
    /// width). `None` once it has shrunk away.
    pub(super) fn glide_panel(
        tween: &mut Option<motion::RectTween>,
        layout: Option<[f32; 4]>,
        now: Instant,
        motion_ok: bool,
    ) -> Option<[f32; 4]> {
        let target = match (layout, tween.as_ref()) {
            (Some(rect), _) => rect,
            (None, Some(t)) => {
                let [x, y, _, h] = t.target();
                [x, y, 0.0, h]
            }
            (None, None) => return None,
        };
        let t = tween.get_or_insert_with(|| motion::RectTween::rest(target, now));
        // Only a change of width eases; a window resize moves the edges at once.
        let same_width = (t.target()[2] - target[2]).abs() < 0.5 && t.target()[0] == target[0];
        t.retarget(
            target,
            now,
            motion::MID,
            motion::Curve::EASE_OUT,
            motion_ok && !same_width,
        );
        let rect = t.at(now);
        if layout.is_none() && rect[2] < 0.5 {
            *tween = None;
            return None;
        }
        Some(rect)
    }

    /// A workspace switch: the tab capsules and sidebar rows of the old workspace slide and fade
    /// out as the new ones slide and fade in, over `motion::SWAP` on the same ease. Scene
    /// commands only, so the GPU interpolates; it ends on its own and a frame is asked for only
    /// while it runs.
    fn slide_workspace_tabs(&mut self, scene: &mut UiScene, now: Instant) {
        const TRAVEL: f32 = 28.0;
        let spans = [0, 1].map(|i| self.panels.slide_spans[i].get());
        let running = self
            .ws_slide
            .filter(|(at, _)| now.saturating_duration_since(*at) < motion::SWAP)
            .filter(|_| self.motion_allowed());
        let Some((at, direction)) = running else {
            self.ws_slide = None;
            // At rest: keep what is drawn for the next switch to slide out.
            for (ghost, (start, end)) in self.ws_ghost.iter_mut().zip(spans) {
                *ghost = scene.fragment(start, end);
            }
            return;
        };
        let p = motion::swap_progress(at, now);
        // Later spans first, so an insert never moves the span still to do.
        let mut order = [0, 1];
        order.sort_by_key(|&i| std::cmp::Reverse(spans[i].0));
        for i in order {
            let (start, end) = spans[i];
            if end > start {
                scene.fade_range(start, end, p);
                scene.shift_range(start, end, direction * TRAVEL * (1.0 - p));
            }
            // The old tabs leave the other way: a copy faded and shifted in place.
            let ghost = self.ws_ghost[i].clone();
            let n = ghost.len();
            if n > 0 {
                scene.insert_fragment(end, ghost);
                scene.fade_range(end, end + n, 1.0 - p);
                scene.shift_range(end, end + n, -direction * TRAVEL * p);
            }
        }
    }

    fn panel_widths_moving(&self, now: Instant) -> bool {
        [&self.left_panel_tween, &self.right_panel_tween]
            .into_iter()
            .flatten()
            .any(|t| t.deadline(now).is_some())
    }

    /// Put every running animation `elapsed` after its start (a snapshot script's
    /// `advance_ms`), so a capture shows it part way and the same script always shows the same
    /// frame, however long the capture itself took.
    pub(super) fn anchor_animations(&mut self, elapsed: Duration) {
        let now = Instant::now();
        let anchor = |at: &mut Instant| *at = now.checked_sub(elapsed).unwrap_or(*at);
        if let Some((at, _)) = &mut self.transition {
            anchor(at);
        }
        if let Some(at) = &mut self.tab_swap {
            anchor(at);
        }
        if let Some((at, _)) = &mut self.ws_slide {
            anchor(at);
        }
        if let Some((at, _)) = &mut self.born {
            anchor(at);
        }
        if let Some((at, _)) = &mut self.popover_transition {
            anchor(at);
        }
        if let Some(toast) = &mut self.undo_toast {
            anchor(&mut toast.started);
            toast.dismissed.iter_mut().for_each(anchor);
        }
        if let Some(at) = &mut self.sidebar_mode_at {
            anchor(at);
        }
        for tween in self
            .lens_glides
            .values_mut()
            .chain(self.sidebar_lens.iter_mut())
            .chain(self.left_panel_tween.iter_mut())
            .chain(self.right_panel_tween.iter_mut())
            .chain(self.focus_ring.iter_mut().map(|(_, ring)| ring))
        {
            tween.anchor(now, elapsed);
        }
        for (since, _) in self.needs_since.get_mut().values_mut() {
            anchor(since);
        }
        self.force_dirty = true;
    }

    /// Glide every selection lens (title-bar tab, segment, menu row) from where it was drawn
    /// last frame to where this frame's layout puts it. A lens not drawn last frame appears at
    /// rest, and without motion every lens is at its target.
    fn glide_lenses(&mut self, scene: &mut UiScene, now: Instant) {
        let motion_ok = self.motion_allowed();
        let strip_scrolling = self.tab_strip.scrolling(now);
        let mut previous = std::mem::take(&mut self.lens_glides);
        let mut seen = HashMap::new();
        let mut counts: HashMap<LensKind, usize> = HashMap::new();
        scene.map_lenses(|kind, rect| {
            let n = counts.entry(kind).or_default();
            let key = (kind, *n);
            *n += 1;
            let mut tween = previous
                .remove(&key)
                .unwrap_or_else(|| motion::RectTween::rest(rect, now));
            // The tab and segment lenses spring (`mid`); the menu lens follows the pointer quickly.
            let (duration, curve) = match kind {
                LensKind::Menu => (motion::MENU_LENS, motion::Curve::EASE_OUT),
                _ => (motion::MID, motion::Curve::SPRING),
            };
            // A tab lens stays on its capsule while the strip scrolls under it.
            let follows = kind == LensKind::Tabs && strip_scrolling;
            tween.retarget(rect, now, duration, curve, motion_ok && !follows);
            let at = tween.at(now);
            seen.insert(key, tween);
            at
        });
        self.lens_glides = seen;
    }

    /// Whether the needs-you ring of `pane` may still pulse: for three cycles after the pane
    /// starts needing you (the design's `ring`, 3 times), never for ever.
    pub(super) fn needs_pulsing(
        &self,
        pane: &str,
        status: Option<appearance::Status>,
        now: Instant,
    ) -> bool {
        let mut seen = self.needs_since.borrow_mut();
        if !matches!(
            status,
            Some(appearance::Status::AwaitingInput | appearance::Status::Approval)
        ) {
            seen.remove(pane);
            return false;
        }
        let (since, _) = seen.entry(pane.to_owned()).or_insert((now, false));
        now.saturating_duration_since(*since) < NEEDS_PULSE
    }

    /// Redraws once when a needs-you ring has pulsed its three times (so it holds still), and
    /// returns the next such moment for the idle wake-up.
    pub(super) fn needs_pulse_tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        for (since, settled) in self.needs_since.get_mut().values_mut() {
            if *settled {
                continue;
            }
            let end = *since + NEEDS_PULSE;
            if end <= now {
                *settled = true;
                self.force_dirty = true;
            } else {
                next = Some(next.map_or(end, |n| n.min(end)));
            }
        }
        next
    }

    /// True while a panel width or a selection lens is still gliding.
    pub(super) fn sidebar_lens_moving(&self, now: Instant) -> bool {
        self.sidebar_mode_at
            .is_some_and(|at| now.saturating_duration_since(at) < motion::FAST)
            || self
                .lens_glides
                .values()
                .any(|tween| tween.deadline(now).is_some())
            || self.panel_widths_moving(now)
            || self
                .sidebar_lens
                .as_ref()
                .is_some_and(|lens| lens.deadline(now).is_some())
    }

    /// True while the focus ring is still gliding: the frame loop keeps drawing until it rests.
    pub(super) fn focus_ring_moving(&self, now: Instant) -> bool {
        self.focus_ring
            .as_ref()
            .is_some_and(|(_, ring)| ring.deadline(now).is_some())
    }
}

pub(super) fn animation_progress(start: Instant, now: Instant, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    let t = (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32())
        .clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub(super) fn rect_transform(
    target: [f32; 4],
    animated: [f32; 4],
    width: f32,
    height: f32,
) -> [f32; 5] {
    let sx = (animated[2] / target[2].max(0.0001)).clamp(0.1, 10.0);
    let sy = (animated[3] / target[3].max(0.0001)).clamp(0.1, 10.0);
    [
        (animated[0] - target[0] * sx) * width,
        (animated[1] - target[1] * sy) * height,
        sx,
        sy,
        1.0,
    ]
}

pub(super) fn resize_terminal(
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
    params: Value,
) -> bool {
    let mut reply = call("session.resize", params.clone());
    if reply.as_ref().is_err_and(|error| error.code == "resize_denied")
        && let Some(client) = params["client"].as_str()
        && let Ok(sessions) = call("session.list", json!({}))
        && let Some(owner) = sessions.as_array().into_iter().flatten()
            .find(|session| session["session"] == params["session"])
            .filter(|session| session["guarded_resize_owner"] == true)
            .and_then(|session| session["resize_owner"].as_str())
        && !owner.starts_with(backend::WINDOW_CLIENT_PREFIX)
        && call("session.resize_owner", json!({
            "session": params["session"], "client": client, "takeover": true, "expected_owner": owner,
        })).is_ok()
    {
        reply = call("session.resize", params);
    }
    // A different window owns the terminal. Only window focus can explicitly take it over.
    reply.is_ok() || reply.is_err_and(|error| error.code == "resize_denied")
}

/// A side panel's content while its width eases: cut to the animated rect and faded with it, so
/// nothing of a closing panel hangs in the window and an opening one arrives with its edge.
fn fade_with_width(scene: &mut UiScene, start: usize, rect: [f32; 4], full: f32) {
    if full <= 0.0 || rect[2] >= full - 0.5 {
        return;
    }
    scene.clip_from(start, rect);
    let t = ((rect[2] / full - 0.15) / 0.85).clamp(0.0, 1.0);
    scene.fade_from(start, t * t * (3.0 - 2.0 * t));
}
