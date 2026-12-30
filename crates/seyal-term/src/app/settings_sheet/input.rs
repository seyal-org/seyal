use super::*;

impl App {
    /// Moves the keyboard focus through the controls in tab order (the navigator, every control
    /// of the page whether or not it is in view, then the footer). A control of the rows that is
    /// not wholly in view is scrolled into view by the pixels it needs, so focus is always
    /// visible and never goes back to the first control because the page moved.
    fn settings_move_focus(&mut self, delta: i32) {
        if !self.settings_edit_settled() {
            return;
        }
        let Some(sheet) = self.settings_sheet.as_ref() else {
            return;
        };
        let full = draw::build_with(sheet, &self.settings_env(), None, true);
        let order = &full.hits;
        if order.is_empty() {
            return;
        }
        let next = match order.iter().position(|h| h.target == sheet.focus) {
            Some(i) => (i as i32 + delta).rem_euclid(order.len() as i32) as usize,
            None if delta < 0 => order.len() - 1,
            None => 0,
        };
        let target = order[next].target.clone();
        self.settings_focus_target(target);
    }

    /// Puts focus on `target` (a control of the page as it is now), scrolling the rows by the
    /// pixels it needs to be wholly in view.
    pub(super) fn settings_focus_target(&mut self, target: Target) {
        let Some(sheet) = self.settings_sheet.as_ref() else {
            return;
        };
        let full = draw::build_with(sheet, &self.settings_env(), None, true);
        let Some(rect) = full
            .hits
            .iter()
            .find(|h| h.target == target)
            .map(|h| h.rect)
        else {
            return;
        };
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            if target.in_rows() {
                let top = rect[1] - full.rows_top;
                let total: f32 = built.heights.iter().sum();
                let max = (total - built.rows_h).max(0.0);
                // Room above for the row's own title and below for the focus ring.
                let to = if top - 48.0 < built.offset {
                    Some((top - 48.0).max(0.0))
                } else if top + rect[3] + 8.0 > built.offset + built.rows_h {
                    Some(top + rect[3] + 8.0 - built.rows_h)
                } else {
                    None
                };
                if let Some(to) = to {
                    let (item, px) = draw::position_of(&built.heights, to.clamp(0.0, max));
                    sheet.scroll = item;
                    sheet.scroll_px = px;
                }
            }
            sheet.focus = target;
        }
        self.force_dirty = true;
    }

    /// Up and Down between the rows of a page: focus goes to the first control of the row above
    /// or below. False when focus is not on a control of the rows (the caller scrolls).
    fn settings_move_row(&mut self, delta: i32) -> bool {
        if !self.settings_edit_settled() {
            return true;
        }
        let Some(sheet) = self.settings_sheet.as_ref() else {
            return false;
        };
        let full = draw::build_with(sheet, &self.settings_env(), None, true);
        let primary = |t: &Target| {
            t.in_rows()
                && !matches!(
                    t,
                    Target::Reset(_) | Target::CopyToml(_) | Target::ChipRemove(..)
                )
        };
        let order: Vec<&draw::Hit> = full.hits.iter().filter(|h| primary(&h.target)).collect();
        let next = if sheet.focus == Target::Search {
            if delta < 0 {
                return false;
            }
            order.first().map(|h| h.target.clone())
        } else if let Some(cur) = order.iter().position(|h| h.target == sheet.focus) {
            let at = order[cur].rect;
            if delta > 0 {
                order[cur + 1..]
                    .iter()
                    .find(|h| h.rect[1] >= at[1] + at[3] - 2.0)
                    .map(|h| h.target.clone())
                    .or_else(|| Some(order[cur].target.clone()))
            } else {
                let above = order[..cur]
                    .iter()
                    .rposition(|h| h.rect[1] + h.rect[3] <= at[1] + 2.0);
                Some(match above {
                    Some(mut k) => {
                        while k > 0 && (order[k - 1].rect[1] - order[k].rect[1]).abs() < 2.0 {
                            k -= 1;
                        }
                        order[k].target.clone()
                    }
                    None => Target::Search,
                })
            }
        } else {
            return false;
        };
        if let Some(target) = next {
            if target == Target::Search {
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.focus = Target::Search;
                }
                self.force_dirty = true;
            } else {
                self.settings_focus_target(target);
            }
        }
        true
    }

    /// A moved command in the results: its page opens with its control selected.
    pub(super) fn settings_go_to_found(&mut self, i: usize) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(found) = sheet.found.get(i).cloned() else {
            return;
        };
        let from = sheet.section;
        let Some(index) = sheet
            .model
            .sections()
            .iter()
            .position(|s| s.id == found.section)
        else {
            return;
        };
        sheet.go_to(index);
        self.settings_page_changed(from);
        self.settings_focus_target(found.target);
    }

    /// Left and Right on a row of chips choose the neighbouring chip.
    fn settings_arrow_chip(&mut self, back: bool) {
        let Some(sheet) = self.settings_sheet.as_ref() else {
            return;
        };
        let step = |i: usize, len: usize| {
            if back {
                i.checked_sub(1)
            } else {
                Some(i + 1).filter(|n| *n < len)
            }
        };
        let target = match sheet.focus.clone() {
            Target::Option(k, i) => sheet
                .model
                .get(&k)
                .and_then(|s| step(i, s.options.len()).map(|n| Target::Option(k, n))),
            Target::Chosen(p, i) => {
                let len = match p {
                    Pick::ShortcutStyle => sheet.homes.presets.len(),
                    Pick::SplitStyle => sheet.homes.schemes.len(),
                };
                step(i, len).map(|n| Target::Chosen(p, n))
            }
            Target::AgentChip(i) => step(i, sheet.homes.hooks.len()).map(Target::AgentChip),
            _ => None,
        };
        match target {
            // These chips write a whole set of keys, hooks or a layout, so passing over one only
            // moves focus; choosing it is Enter or Space.
            Some(t @ (Target::AgentChip(_) | Target::Chosen(..))) => self.settings_focus_target(t),
            Some(t) => self.settings_activate(t),
            None => {}
        }
    }

    /// Scrolls the sheet by whole items (the arrow keys); positive moves toward the end.
    pub(in crate::app) fn settings_step(&mut self, rows: i32) {
        if !self.settings_edit_settled() {
            return;
        }
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = &mut self.settings_sheet {
            let current = draw::position_of(&built.heights, built.offset).0;
            sheet.scroll =
                (current as i64 + i64::from(rows)).clamp(0, built.last_item as i64) as usize;
            sheet.scroll_px = 0.0;
            sheet.hover = None;
        }
        self.settings_keep_focus_in_view(rows);
        self.force_dirty = true;
        self.sync();
    }

    /// After the page scrolled, a focused control of the rows that is no longer wholly in view
    /// hands focus to the nearest one that is (the first when moving toward the end, the last
    /// when moving back), so the focus ring is never off screen.
    fn settings_keep_focus_in_view(&mut self, rows: i32) {
        let Some(built) = self.settings_built() else {
            return;
        };
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        if !sheet.focus.in_rows() || built.hits.iter().any(|h| h.target == sheet.focus) {
            return;
        }
        let mut visible = built.hits.iter().filter(|h| h.target.in_rows());
        let pick = if rows >= 0 {
            visible.next()
        } else {
            visible.next_back()
        };
        // With no control of the rows in view (only the bindings list), focus goes to Search.
        sheet.focus = pick.map_or(Target::Search, |hit| hit.target.clone());
    }

    /// Scrolls the sheet by `dy` logical points (positive moves toward the end), clamped to the
    /// content. The trackpad gives pixels, so the content moves as far as the fingers do.
    pub(in crate::app) fn settings_wheel(&mut self, dy: f32) {
        if !dy.is_finite() || !self.settings_edit_settled() {
            return;
        }
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(sheet) = &mut self.settings_sheet {
            let (item, px) =
                draw::scroll_position(&built.heights, sheet.scroll, sheet.scroll_px, built.rows_h);
            let before: f32 = built.heights[..item.min(built.heights.len())]
                .iter()
                .sum::<f32>()
                + px;
            let total: f32 = built.heights.iter().sum();
            let to = (before + dy).clamp(0.0, (total - built.rows_h).max(0.0));
            let (item, px) = draw::position_of(&built.heights, to);
            sheet.scroll = item;
            sheet.scroll_px = px;
            sheet.hover = None;
            sheet.note_anim("scroll", "thumb", 0.0);
        }
        self.settings_keep_focus_in_view(if dy > 0.0 { 1 } else { -1 });
        self.force_dirty = true;
        self.sync();
    }

    /// The wheel table's Settings row: a control has the keyboard, the sheet is scrolled to
    /// the end, and whether the control Return presses is still on screen.
    #[cfg(test)]
    pub(in crate::app) fn wheel_probe(&mut self) -> (String, bool) {
        for _ in 0..60 {
            if self
                .settings_sheet
                .as_ref()
                .is_some_and(|s| s.focus.in_rows())
            {
                break;
            }
            self.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
        }
        assert!(
            self.settings_sheet
                .as_ref()
                .is_some_and(|s| s.focus.in_rows())
        );
        self.settings_wheel(1e6);
        let built = self.settings_built().expect("open");
        let focus = self.settings_sheet.as_ref().expect("open").focus.clone();
        let shows = built.hits.iter().any(|h| h.target == focus) || !focus.in_rows();
        (format!("{focus:?}"), shows)
    }

    /// Asks for a frame only when the hovered control changed.
    pub(in crate::app) fn settings_hover_moved(&mut self) {
        if self
            .settings_sheet
            .as_ref()
            .is_some_and(|s| s.drag.is_some())
        {
            self.settings_drag_moved();
            return;
        }
        let point = self.logical_pointer();
        let Some(built) = self.settings_built() else {
            return;
        };
        let now = built
            .hits
            .iter()
            .rev()
            .find(|h| {
                point[0] >= h.rect[0]
                    && point[0] < h.rect[0] + h.rect[2]
                    && point[1] >= h.rect[1]
                    && point[1] < h.rect[1] + h.rect[3]
            })
            .map(|h| h.target.clone());
        if let Some(sheet) = &mut self.settings_sheet
            && sheet.hover != now
        {
            sheet.hover = now;
            self.force_dirty = true;
        }
    }

    pub(in crate::app) fn settings_click(&mut self) {
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.keyboard_focus = false;
        }
        let point = self.logical_pointer();
        let Some(built) = self.settings_built() else {
            return;
        };
        if let Some(hit) = built.hits.iter().rev().find(|h| {
            point[0] >= h.rect[0]
                && point[0] < h.rect[0] + h.rect[2]
                && point[1] >= h.rect[1]
                && point[1] < h.rect[1] + h.rect[3]
        }) {
            if let Target::Slider(key) = &hit.target {
                if self.settings_edit_settled() {
                    self.settings_slider_press(&key.clone(), hit.rect, point[0]);
                }
            } else {
                self.settings_activate(hit.target.clone());
            }
        } else if !self.settings_edit_settled() {
            return;
        } else if self.settings_cancel_recording() {
            // A click on nothing only ends the recorder.
        } else if self
            .settings_sheet
            .as_ref()
            .is_some_and(|s| s.popup.is_some())
        {
            if let Some(sheet) = &mut self.settings_sheet {
                sheet.popup = None;
                sheet.focus = Target::Search;
            }
        } else {
            let p = built.panel;
            if !(point[0] >= p[0]
                && point[0] < p[0] + p[2]
                && point[1] >= p[1]
                && point[1] < p[1] + p[3])
            {
                self.close_settings();
                return;
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    pub(in crate::app) fn settings_activate(&mut self, target: Target) {
        if self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.editing.as_ref())
            .is_some_and(|(k, _)| !matches!(&target, Target::Text(t) if t == k))
            && !self.settings_edit_settled()
        {
            return;
        }
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        // A recorder waits for keys only until the user does anything else.
        let keeps_recording = match (&sheet.recording, &target) {
            (Some(Recording::Setting(r)), Target::Record(k)) => r == k,
            (Some(Recording::Binding(r)), Target::RecordBinding(i)) => r == i,
            _ => false,
        };
        if !keeps_recording {
            sheet.recording = None;
            sheet.record_note = None;
        }
        sheet.focus = target.clone();
        match target {
            Target::Search => {}
            Target::Section(i) => {
                let from = sheet.section;
                sheet.go_to(i);
                self.settings_page_changed(from);
                return;
            }
            Target::Back | Target::Forward => {
                let from = sheet.section;
                let next = if target == Target::Back {
                    sheet.cursor.checked_sub(1)
                } else {
                    Some(sheet.cursor + 1).filter(|n| *n < sheet.history.len())
                };
                if let Some(n) = next {
                    sheet.cursor = n;
                    sheet.section = sheet.history[n];
                    sheet.query.clear();
                    sheet.results.clear();
                    sheet.scroll = 0;
                    sheet.scroll_px = 0.0;
                    self.settings_page_changed(from);
                }
                return;
            }
            Target::Chosen(pick, i) => self.settings_pick(pick, i),
            Target::AgentStatus => self.settings_agent_status(),
            Target::AgentChip(i) => self.settings_agent_chip(i),
            Target::RemoveBinding(i) => self.settings_remove_binding(i),
            Target::Found(i) => self.settings_go_to_found(i),
            Target::Link(id) => {
                let from = sheet.section;
                if let Some(i) = sheet.model.sections().iter().position(|s| s.id == id) {
                    sheet.go_to(i);
                    self.settings_page_changed(from);
                }
                return;
            }
            Target::Close => self.close_settings(),
            Target::Names => sheet.show_names = !sheet.show_names,
            Target::ResetAll => self.open_reset_preview(),
            Target::Config(action) => self.settings_config_action(action),
            Target::BindingFilter => {}
            Target::CopyToml(key) => {
                let Some(toml) = sheet.model.row_toml(&key) else {
                    return;
                };
                let copied = copy_to_clipboard(&toml);
                sheet.copied = Some(toml.clone());
                sheet.notice = Some(if copied {
                    format!("Copied to the clipboard: {}", toml.replace('\n', " "))
                } else {
                    format!(
                        "Could not reach the clipboard. The line is: {}",
                        toml.replace('\n', " ")
                    )
                });
            }
            Target::Slider(_) => {}
            Target::Undo => self.apply_undo(),
            Target::Toggle(key) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let on = !s.is_on();
                self.settings_anim("toggle", &key, if on { 0.0 } else { 1.0 });
                let Some(sheet) = self.settings_sheet.as_mut() else {
                    return;
                };
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let written = s.switch_value(on);
                if on && s.consent && !s.consequence.is_empty() {
                    sheet.popup = Some(Popup::Consent {
                        key,
                        value: written,
                        focus: 0,
                        reset: false,
                        stop: None,
                    });
                    sheet.focus = Target::ConsentCancel;
                } else {
                    self.settings_set(&key, written);
                }
            }
            Target::Option(key, i) => {
                let placed = sheet
                    .model
                    .get(&key)
                    .filter(|s| !s.placement.is_empty())
                    .map(|s| s.placement.get(i).map(|p| p.sets.clone()));
                if let Some(sets) = placed {
                    // One control over several settings: each option writes its own typed changes.
                    for (k, v) in sets.into_iter().flatten() {
                        if self.settings_set(&k, v) != Commit::Applied {
                            break;
                        }
                    }
                    return;
                }
                let value = sheet
                    .model
                    .get(&key)
                    .and_then(|s| s.options.get(i))
                    .map(|o| o.0.clone());
                if let Some(v) = value {
                    // Only tiles move when chosen; a chip changes at once (idle stays at no frames).
                    let tiles = self.settings_is_tiles(&key);
                    if tiles {
                        self.settings_anim("tile", &key, 1.0);
                    }
                    if self.settings_set(&key, v) == Commit::Applied && tiles {
                        self.settings_anim("tile", &format!("{key}:{i}"), 0.0);
                    }
                }
            }
            Target::Step(key, dir) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let (Some(range), Some(now)) = (s.range, s.value.as_i64()) else {
                    return;
                };
                let next = (now + i64::from(dir) * step_for(range))
                    .min(range.1)
                    .max(range.0); // a reversed range must not panic
                if next != now {
                    self.settings_anim("slider", &key, now as f32);
                    self.settings_set(&key, json!(next));
                }
            }
            Target::Select(key) | Target::ChipAdd(key) => {
                let Some(s) = sheet.model.get(&key).cloned() else {
                    return;
                };
                if matches!(s.ctl, Ctl::Font | Ctl::Chips) {
                    sheet.start_font_scan();
                }
                let list = sheet.select_options(&s);
                let highlight = list.iter().position(|(v, _)| *v == s.value).unwrap_or(0);
                sheet.popup = Some(Popup::Select {
                    key,
                    highlight,
                    filter: String::new(),
                });
            }
            Target::Pick(i) => {
                if let Some(Popup::Files { .. }) = &sheet.popup {
                    self.settings_pick_file(i);
                    return;
                }
                let Some(Popup::Select { key, filter, .. }) = sheet.popup.clone() else {
                    return;
                };
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let value = filtered_options(sheet, s, &filter)
                    .get(i)
                    .map(|o| o.0.clone());
                let chips = s.ctl == Ctl::Chips;
                let mut list = s.list();
                sheet.popup = None;
                sheet.focus = if chips {
                    Target::ChipAdd(key.clone())
                } else {
                    Target::Select(key.clone())
                };
                if let Some(v) = value {
                    if chips {
                        if let Some(name) = v.as_str() {
                            list.push(name.to_owned());
                        }
                        self.settings_set(&key, json!(list.join(",")));
                    } else {
                        self.settings_set(&key, v);
                    }
                }
            }
            Target::ChipRemove(key, i) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let mut list = s.list();
                if i < list.len() {
                    list.remove(i);
                    self.settings_set(&key, json!(list.join(",")));
                }
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.focus = Target::ChipAdd(key);
                }
            }
            Target::Record(key) => {
                sheet.recording = Some(Recording::Setting(key));
                sheet.record_note = None;
            }
            Target::RecordBinding(i) => {
                sheet.recording = Some(Recording::Binding(i));
                sheet.record_note = None;
            }
            Target::ChooseFile(key) => self.settings_choose_file(&key),
            Target::Swatch(key, slot) => {
                let Some(s) = sheet.model.get(&key) else {
                    return;
                };
                let hex = if key == "ui.workspace_colors" {
                    s.value
                        .as_str()
                        .unwrap_or("")
                        .split(',')
                        .nth(slot)
                        .unwrap_or("")
                        .trim()
                        .to_owned()
                } else {
                    s.value.as_str().unwrap_or("").to_owned()
                };
                sheet.popup = Some(Popup::Color { key, slot, hex });
                sheet.focus = Target::Hex;
            }
            Target::Reset(key) => self.settings_reset_request(&key),
            Target::Text(key) => {
                let text = sheet
                    .model
                    .get(&key)
                    .and_then(|s| s.value.as_str())
                    .unwrap_or("")
                    .to_owned();
                sheet.editing = Some((key, text));
            }
            Target::Chip(i) => {
                if let Some(p) = PRESETS.get(i) {
                    self.settings_apply_color((*p).to_owned());
                }
            }
            Target::Hex => {}
            Target::HexApply => {
                if let Some(Popup::Color { hex, .. }) = &sheet.popup
                    && parse_hex(hex).is_some()
                {
                    let hex = hex.to_lowercase();
                    self.settings_apply_color(hex);
                }
            }
            Target::UseDefault => {
                let Some(Popup::Color { key, slot, .. }) = sheet.popup.clone() else {
                    return;
                };
                let default = sheet
                    .model
                    .get(&key)
                    .map(|s| s.default.as_str().unwrap_or("").to_owned())
                    .unwrap_or_default();
                let color = if key == "ui.workspace_colors" {
                    default.split(',').nth(slot).unwrap_or("").trim().to_owned()
                } else {
                    default
                };
                self.settings_apply_color(color);
            }
            Target::ConsentCancel => {
                sheet.popup = None;
                sheet.focus = Target::Search;
            }
            Target::ConsentAccept => {
                if let Some(Popup::Consent {
                    key,
                    value,
                    reset,
                    stop,
                    ..
                }) = sheet.popup.take()
                {
                    sheet.focus = sheet
                        .model
                        .get(&key)
                        .map_or(Target::Search, Setting::control_target);
                    if reset {
                        self.settings_reset(&key);
                    } else if stop.is_some() {
                        // The person saw what it stops: repeat the change with `confirm`. The
                        // switch moves only if Core says so.
                        match self.settings_write_with(&key, value, true) {
                            Ok(()) => self.settings_changed(None),
                            Err(e) => {
                                let why = self.settings_plain(&key, &e.message);
                                let label = self.settings_label(&key);
                                self.settings_changed(Some(format!(
                                    "Could not change {label}: {why}"
                                )));
                            }
                        }
                    } else {
                        self.settings_set_confirmed(&key, value);
                    }
                }
            }
            Target::PreviewCancel => {
                sheet.popup = None;
                sheet.focus = Target::ResetAll;
            }
            Target::PreviewApply => {
                if let Some(Popup::ResetPreview { changes, .. }) = sheet.popup.take() {
                    sheet.focus = Target::ResetAll;
                    self.apply_reset_all(&changes);
                }
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    fn settings_apply_color(&mut self, hex: String) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(Popup::Color { key, slot, .. }) = sheet.popup.take() else {
            return;
        };
        sheet.focus = Target::Swatch(key.clone(), slot);
        let value = if key == "ui.workspace_colors" {
            let current = sheet
                .model
                .get(&key)
                .and_then(|s| s.value.as_str())
                .unwrap_or("")
                .to_owned();
            let mut slots: Vec<String> = current.split(',').map(|c| c.trim().to_owned()).collect();
            if let Some(entry) = slots.get_mut(slot) {
                *entry = hex;
            }
            slots.join(",")
        } else {
            hex
        };
        self.settings_set(&key, json!(value));
    }

    /// Typed text goes to the search field, the open text field or the colour field.
    pub(in crate::app) fn settings_text(&mut self, text: &str) {
        if self.settings_sheet.is_none() {
            return;
        }
        // Return can save and act on these fields: the text is taken as it is or not at all.
        let Some(clean) = self.field_text(text) else {
            return;
        };
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        if clean.is_empty() {
            return;
        }
        // Return picks or saves what these hold: all of the text goes in, or none.
        if let Some(Popup::Color { hex, .. }) = &mut sheet.popup {
            // Add the '#'; a colour is seven characters.
            let mut next = format!("{hex}{clean}");
            if !next.starts_with('#') {
                next.insert(0, '#');
            }
            if next.len() > 7 {
                return self.failed("Not added", crate::app::cx::NOT_ADDED);
            }
            *hex = next;
        } else if let Some(Popup::Select {
            filter, highlight, ..
        }) = &mut sheet.popup
        {
            if filter.len() + clean.len() > 60 {
                return self.failed("Not added", crate::app::cx::NOT_ADDED);
            }
            filter.push_str(&clean);
            *highlight = 0;
        } else if sheet.popup.is_none() && sheet.focus == Target::BindingFilter {
            if sheet.binding_filter.len() + clean.len() > 60 {
                return self.failed("Not added", crate::app::cx::NOT_ADDED);
            }
            sheet.binding_filter.push_str(&clean);
        } else if let Some((_, buffer)) = &mut sheet.editing {
            if buffer.len() + clean.len() > 1024 {
                // The limit is in bytes, so the refusal says bytes.
                return self.failed("Not added", "A value here holds at most 1024 bytes");
            }
            buffer.push_str(&clean);
        } else if sheet.popup.is_none() && sheet.focus == Target::Search {
            if sheet.query.len() + clean.len() > 120 {
                return self.failed("Not added", crate::app::cx::NOT_ADDED);
            }
            sheet.query.push_str(&clean);
            sheet.scroll = 0;
            sheet.scroll_px = 0.0;
            self.settings_search();
        }
        self.force_dirty = true;
        self.sync();
    }

    pub(in crate::app) fn settings_key(&mut self, key: &WinitKey, text: Option<&str>, shift: bool) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        sheet.keyboard_focus = true;
        let popup = sheet.popup.clone();
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                if sheet.recording.take().is_some() {
                    sheet.record_note = None;
                } else if popup.is_some() {
                    sheet.popup = None;
                    sheet.focus = Target::Search;
                } else if sheet.editing.take().is_some() {
                } else if !sheet.query.is_empty() {
                    sheet.query.clear();
                    sheet.results.clear();
                } else {
                    self.close_settings();
                    return;
                }
            }
            WinitKey::Named(NamedKey::Tab) => self.settings_move_focus(if shift { -1 } else { 1 }),
            WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp)
                if matches!(popup, Some(Popup::Select { .. } | Popup::Files { .. })) =>
            {
                let down = matches!(key, WinitKey::Named(NamedKey::ArrowDown));
                let n = match &sheet.popup {
                    Some(Popup::Select { key: k, filter, .. }) => sheet
                        .model
                        .get(k)
                        .map_or(0, |s| filtered_options(sheet, s, filter).len()),
                    _ => 0,
                };
                let n = match &sheet.popup {
                    Some(Popup::Files { entries, .. }) => entries.len(),
                    _ => n,
                };
                if let Some(Popup::Select { highlight, .. } | Popup::Files { highlight, .. }) =
                    &mut sheet.popup
                {
                    *highlight = if down {
                        (*highlight + 1).min(n.saturating_sub(1))
                    } else {
                        highlight.saturating_sub(1)
                    };
                }
            }
            WinitKey::Named(NamedKey::Enter) => {
                if sheet.editing.is_some() {
                    let _ = self.settings_commit_edit();
                    self.force_dirty = true;
                    self.sync();
                    return;
                }
                if let Some(Popup::Select { highlight, .. } | Popup::Files { highlight, .. }) =
                    popup
                {
                    self.settings_activate(Target::Pick(highlight));
                    return;
                }
                if matches!(popup, Some(Popup::Color { .. })) && sheet.focus == Target::Hex {
                    self.settings_activate(Target::HexApply);
                    return;
                }
                let focus = sheet.focus.clone();
                self.settings_activate(focus);
                return;
            }
            WinitKey::Named(NamedKey::Space)
                if sheet.focus != Target::Search
                    && sheet.editing.is_none()
                    && !matches!(popup, Some(Popup::Color { .. })) =>
            {
                let focus = sheet.focus.clone();
                self.settings_activate(focus);
                return;
            }
            WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
                if matches!(sheet.focus, Target::Slider(_)) && popup.is_none() =>
            {
                let Target::Slider(k) = sheet.focus.clone() else {
                    return;
                };
                let dir = if matches!(key, WinitKey::Named(NamedKey::ArrowLeft)) {
                    -1
                } else {
                    1
                };
                self.settings_activate(Target::Step(k.clone(), dir));
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.focus = Target::Slider(k);
                }
                return;
            }
            WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
                if sheet.editing.is_none()
                    && sheet.focus != Target::Search
                    && sheet.focus != Target::Hex
                    && popup.is_none() =>
            {
                let back = matches!(key, WinitKey::Named(NamedKey::ArrowLeft));
                self.settings_arrow_chip(back);
            }
            WinitKey::Named(NamedKey::Backspace)
                if matches!(sheet.focus, Target::RecordBinding(_))
                    && popup.is_none()
                    && sheet.editing.is_none()
                    && sheet.recording.is_none() =>
            {
                if let Target::RecordBinding(i) = sheet.focus.clone() {
                    self.settings_remove_binding(i);
                }
            }
            WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => {
                let down = matches!(key, WinitKey::Named(NamedKey::ArrowDown));
                if !matches!(sheet.focus, Target::Section(_))
                    && popup.is_none()
                    && sheet.editing.is_none()
                    && self.settings_move_row(if down { 1 } else { -1 })
                {
                    self.force_dirty = true;
                    self.sync();
                    return;
                }
                let Some(sheet) = self.settings_sheet.as_mut() else {
                    return;
                };
                if let Target::Section(i) = sheet.focus {
                    let n = sheet.model.sections().len();
                    let next = if down {
                        (i + 1).min(n.saturating_sub(1))
                    } else {
                        i.saturating_sub(1)
                    };
                    self.settings_activate(Target::Section(next));
                    return;
                }
                self.settings_step(if down { 1 } else { -1 });
            }
            WinitKey::Named(NamedKey::Backspace) => {
                if let Some(Popup::Color { hex, .. }) = &mut sheet.popup {
                    hex.pop();
                } else if let Some(Popup::Select {
                    filter, highlight, ..
                }) = &mut sheet.popup
                {
                    filter.pop();
                    *highlight = 0;
                } else if sheet.popup.is_none() && sheet.focus == Target::BindingFilter {
                    sheet.binding_filter.pop();
                    sheet.scroll = 0;
                    sheet.scroll_px = 0.0;
                } else if let Some((_, buffer)) = &mut sheet.editing {
                    buffer.pop();
                } else if sheet.popup.is_none() && sheet.focus == Target::Search {
                    sheet.query.pop();
                    sheet.scroll = 0;
                    sheet.scroll_px = 0.0;
                    self.settings_search();
                }
            }
            WinitKey::Named(NamedKey::Space) => self.settings_text(" "),
            WinitKey::Character(c) => {
                let typed = text.unwrap_or(c.as_str()).to_owned();
                self.settings_text(&typed);
                return;
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// A Command (or Control) chord while the sheet is open. It never types its letter:
    /// W closes the sheet, V pastes into the open field, anything else is ignored here (Quit is
    /// the system's, and does not pass through the sheet).
    pub(in crate::app) fn settings_chord(&mut self, bare: &str, clipboard: &mut dyn Clipboard) {
        match bare.to_ascii_lowercase().as_str() {
            "w" => {
                // An open edit is saved, or the sheet stays open and says why.
                if self.settings_edit_settled() {
                    self.close_settings();
                }
            }
            "v" => {
                if let Ok(text) = clipboard.get_text() {
                    self.settings_text(&text);
                }
            }
            _ => {}
        }
    }

    /// Records a fresh change for the renderer to move through, when motion is allowed.
    fn settings_anim(&mut self, kind: &'static str, key: &str, from: f32) {
        if !self.motion_allowed() {
            return;
        }
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.note_anim(kind, key, from);
        }
    }

    /// Whether the setting is drawn as tiles, the one choice control that moves when chosen.
    fn settings_is_tiles(&self, key: &str) -> bool {
        self.settings_sheet
            .as_ref()
            .and_then(|x| x.model.get(key))
            .is_some_and(|s| s.ctl == Ctl::Tiles)
    }

    /// A page was left for another: slide the selection and fade the new page in.
    fn settings_page_changed(&mut self, from: usize) {
        self.settings_anim("nav", "selection", from as f32);
        self.settings_anim("page", "fade", 0.0);
        self.settings_want_hooks();
        self.force_dirty = true;
        self.sync();
    }

    /// Reads which agents report status the first time the Agents page, or a search result that
    /// leads to its switch, is shown.
    pub(in crate::app) fn settings_want_hooks(&mut self) {
        let wanted = self.settings_sheet.as_ref().is_some_and(|s| {
            !s.hooks_asked
                && if s.query.is_empty() {
                    s.model
                        .sections()
                        .get(s.section)
                        .is_some_and(|sec| sec.id == "agents")
                } else {
                    s.found.iter().any(|f| f.target == Target::AgentStatus)
                }
        });
        if wanted {
            self.settings_homes_data(true);
        }
    }

    /// Whether a frame is due only because a control is still moving (idle means no frames).
    /// Whether the open sheet shows the cursor preview with blinking on: the page that holds it
    /// is up (no search over it) and the setting is on.
    pub(in crate::app) fn settings_cursor_preview_blinks(&self) -> bool {
        self.settings_sheet.as_ref().is_some_and(|sheet| {
            sheet.query.is_empty()
                && sheet
                    .model
                    .sections()
                    .get(sheet.section)
                    .is_some_and(|s| s.id == "terminal")
                && sheet
                    .model
                    .get("term.cursor_blink")
                    .is_some_and(|s| s.is_on())
        })
    }

    pub(in crate::app) fn settings_animating(&self) -> bool {
        // Frames while a font list waits for its scan, so it fills in when the scan ends.
        self.settings_sheet.as_ref().is_some_and(|s| {
            (s.fonts_loading() && matches!(s.popup, Some(Popup::Select { .. })))
                || (self.motion_allowed() && s.animating())
        })
    }

    /// The buttons of the "Configuration file" card: each runs the same typed action every
    /// other client uses.
    fn settings_config_action(&mut self, action: ConfigAction) {
        let notice = match action {
            ConfigAction::ResetAll => {
                self.open_reset_preview();
                return;
            }
            ConfigAction::CopyPath => match self.rt.call("config.path", json!({})) {
                Ok(v) => {
                    let path = v["path"].as_str().unwrap_or("").to_owned();
                    if path.is_empty() {
                        "There is no config file in use.".to_owned()
                    } else if copy_to_clipboard(&path) {
                        format!("Copied the config file location: {path}")
                    } else {
                        format!("Your config file is at {path}")
                    }
                }
                Err(e) => format!("Could not find the config file: {}", e.message),
            },
            ConfigAction::Reload => match self.rt.call("config.reload", json!({})) {
                Ok(_) => {
                    self.settings_reload();
                    "Read the config file again.".to_owned()
                }
                Err(e) => format!("Could not reload: {}", e.message),
            },
            ConfigAction::UseThemeColours => {
                let mut params = json!({"name": "app"});
                if self.saves_portable_preferences("theme.apply") {
                    params["config"] = json!(true);
                }
                let error = self
                    .rt
                    .call("theme.apply", params)
                    .err()
                    .map(|e| format!("Could not use the theme colours: {}", e.message));
                self.settings_changed(error);
                return;
            }
            ConfigAction::UseSystemFont => {
                // Saving windows remove the file's line; a window that does not save sets the
                // default over it for this run.
                let result = if self.saves_portable_preferences("settings.reset") {
                    self.rt
                        .call("settings.reset", json!({"key": "ui.font", "config": true}))
                } else {
                    self.rt
                        .call("settings.set", json!({"key": "ui.font", "value": "system"}))
                };
                let error = result
                    .err()
                    .map(|e| format!("Could not use the system font: {}", e.message));
                self.settings_changed(error);
                return;
            }
            ConfigAction::ResetShortcuts => {
                self.settings_reset_shortcuts();
                return;
            }
            ConfigAction::ExportData => {
                self.settings_export();
                return;
            }
            ConfigAction::ClearHistory | ConfigAction::DeleteData => {
                self.settings_data_action(action);
                return;
            }
            ConfigAction::Check => match self.rt.call("config.check", json!({})) {
                Ok(v) => {
                    let errors = v["errors"].as_array().map_or(0, Vec::len);
                    if v["missing"] == true {
                        "There is no config file; every default applies.".to_owned()
                    } else if errors == 0 {
                        "No problems found in the config file.".to_owned()
                    } else {
                        format!(
                            "{errors} problem{} found: run seyalctl config check for the lines.",
                            if errors == 1 { "" } else { "s" }
                        )
                    }
                }
                Err(e) => format!("Could not check: {}", e.message),
            },
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.notice = Some(notice);
            sheet.undo = None;
        }
    }

    /// Opens a file chooser for a setting: the system's where there is one, else a small list of
    /// the real files in a directory.
    fn settings_choose_file(&mut self, key: &str) {
        let start = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(key))
            .and_then(|s| s.value.as_str())
            .unwrap_or("")
            .to_owned();
        #[cfg(all(target_os = "macos", not(test)))]
        {
            if let Some(path) = super::super::folder_picker::choose_file(&start) {
                self.settings_set(key, json!(path));
            }
        }
        #[cfg(any(not(target_os = "macos"), test))]
        {
            let dir = std::path::Path::new(&start)
                .parent()
                .filter(|p| p.is_dir())
                .map(|p| p.to_path_buf())
                .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
                .unwrap_or_else(|| std::path::PathBuf::from("/"));
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.popup = Some(file_popup(key, &dir));
            }
        }
    }

    /// An entry of the file list: a folder opens, a file is chosen.
    fn settings_pick_file(&mut self, i: usize) {
        let Some(Popup::Files {
            key, dir, entries, ..
        }) = self.settings_sheet.as_ref().and_then(|s| s.popup.clone())
        else {
            return;
        };
        let Some((name, is_dir)) = entries.get(i).cloned() else {
            return;
        };
        let target = if name == ".." {
            std::path::Path::new(&dir)
                .parent()
                .map_or_else(|| std::path::PathBuf::from(&dir), |p| p.to_path_buf())
        } else {
            std::path::Path::new(&dir).join(&name)
        };
        if is_dir {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.popup = Some(file_popup(&key, &target));
            }
        } else {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.popup = None;
                sheet.focus = Target::ChooseFile(key.clone());
            }
            self.settings_set(&key, json!(target.display().to_string()));
        }
    }

    /// Ends a shortcut recorder that is waiting; true when there was one.
    fn settings_cancel_recording(&mut self) -> bool {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return false;
        };
        let was = sheet.recording.take().is_some();
        sheet.record_note = None;
        was
    }

    /// Whether a shortcut recorder is waiting for a chord (it takes the next key).
    pub(in crate::app) fn settings_recording(&self) -> bool {
        self.settings_sheet
            .as_ref()
            .is_some_and(|s| s.recording.is_some())
    }

    /// The chord of the next key while recording. Escape cancels; a chord needs Ctrl, Alt or Cmd
    /// so a plain letter can never become a shortcut; one already in use asks to press again.
    pub(in crate::app) fn settings_record_key(&mut self, key: &WinitKey) {
        if matches!(key, WinitKey::Named(NamedKey::Escape)) {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.recording = None;
                sheet.record_note = None;
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        let Some(chord) = super::super::keyboard::key_chord(key, self.modifiers) else {
            return;
        };
        let m = self.modifiers;
        let held = m.control_key() || m.alt_key() || m.super_key();
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(recording) = sheet.recording.clone() else {
            return;
        };
        if !held {
            sheet.record_note = Some("Add Ctrl, Alt or Cmd to the key.".to_owned());
            self.force_dirty = true;
            self.sync();
            return;
        }
        let clash = sheet
            .bindings
            .iter()
            .enumerate()
            .find(|(i, b)| {
                b.chord == chord
                    && match &recording {
                        Recording::Binding(me) => me != i,
                        Recording::Setting(_) => true,
                    }
            })
            .map(|(_, b)| b.title.clone());
        let confirmed = sheet.record_note.as_deref()
            == Some(&format!(
                "Already used by {}. Press the same keys again to take it.",
                clash.clone().unwrap_or_default()
            ));
        if let Some(title) = &clash
            && !confirmed
        {
            sheet.record_note = Some(format!(
                "Already used by {title}. Press the same keys again to take it."
            ));
            self.force_dirty = true;
            self.sync();
            return;
        }
        sheet.recording = None;
        sheet.record_note = None;
        match recording {
            Recording::Setting(k) => {
                self.settings_set(&k, json!(chord));
            }
            Recording::Binding(i) => self.settings_rebind(i, &chord),
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Moves a binding to another chord: bind the new one (taking it from whatever held it),
    /// then free the old one.
    pub(super) fn settings_rebind(&mut self, index: usize, chord: &str) {
        let Some(b) = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.bindings.get(index).cloned())
        else {
            return;
        };
        // The same chord again changes nothing; binding then unbinding it would delete it.
        if b.chord == chord {
            if let Some(sheet) = self.settings_sheet.as_mut() {
                sheet.notice = Some(format!(
                    "{} is already {}.",
                    b.title,
                    rows::pretty_chord(chord)
                ));
            }
            return;
        }
        let params = self
            .key_bindings
            .iter()
            .find(|k| k["chord"] == b.chord.as_str() && k["action"] == b.action.as_str())
            .map_or(Value::Null, |k| k["params"].clone());
        let repeat = self
            .key_bindings
            .iter()
            .find(|k| k["chord"] == b.chord.as_str() && k["action"] == b.action.as_str())
            .is_some_and(|k| k["repeat"] == true);
        let mut args = json!({"chord": chord, "action": b.action, "context": b.context, "replace": true, "repeat": repeat});
        if !params.is_null() {
            args["params"] = params;
        }
        let result = self.rt.call("keys.bind", args).and_then(|_| {
            self.rt.call(
                "keys.unbind",
                json!({"chord": b.chord, "context": b.context}),
            )
        });
        // A busy or failed re-read is not "no bindings": keep the current set rather than clear
        // every custom shortcut while a slow action holds the connection (#420).
        if let Some(bindings) = self.read_bindings() {
            self.key_bindings = bindings;
            self.user_bindings = self.key_bindings.clone();
            self.warm_param_cache();
        }
        self.settings_page_data();
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.notice = Some(match result {
                Ok(_) => format!("{} is now {}.", b.title, rows::pretty_chord(chord)),
                Err(e) => format!("Could not change {}: {}", b.title, e.message),
            });
            sheet.undo = None;
        }
    }

    /// A press on a slider: takes the value under the pointer and starts a drag.
    pub(in crate::app) fn settings_slider_press(&mut self, key: &str, rect: [f32; 4], x: f32) {
        self.settings_slider_move_to(key, rect, x);
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.focus = Target::Slider(key.to_owned());
        }
    }

    fn settings_slider_move_to(&mut self, key: &str, rect: [f32; 4], x: f32) {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return;
        };
        let Some(range) = sheet.model.get(key).and_then(|s| s.range) else {
            return;
        };
        let (x0, x1) = (rect[0] + 10.0, rect[0] + rect[2] - 10.0);
        let frac = ((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
        let span = range.1 - range.0;
        let snap = if span <= 1000 {
            1
        } else {
            (step_for(range) / 10).max(1)
        };
        let raw = range.0 + (frac * span as f32).round() as i64;
        let value = (range.0 + (raw - range.0 + snap / 2) / snap * snap)
            .min(range.1)
            .max(range.0); // a reversed range must not panic
        sheet.drag = Some((key.to_owned(), value));
        self.force_dirty = true;
        self.sync();
    }

    /// The pointer moved while a slider is held.
    pub(in crate::app) fn settings_drag_moved(&mut self) {
        let Some((key, _)) = self.settings_sheet.as_ref().and_then(|s| s.drag.clone()) else {
            return;
        };
        let x = self.logical_pointer()[0];
        let rect = self.settings_built().and_then(|b| {
            b.hits
                .iter()
                .find(|h| h.target == Target::Slider(key.clone()))
                .map(|h| h.rect)
        });
        if let Some(rect) = rect {
            self.settings_slider_move_to(&key, rect, x);
        }
    }

    /// The pointer was released: a held slider writes its value.
    pub(in crate::app) fn settings_release(&mut self) {
        let Some((key, value)) = self.settings_sheet.as_mut().and_then(|s| s.drag.take()) else {
            return;
        };
        let now = self
            .settings_sheet
            .as_ref()
            .and_then(|s| s.model.get(&key))
            .and_then(|s| s.value.as_i64());
        if now != Some(value) {
            self.settings_set(&key, json!(value));
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Whether the sheet is open and holds the keyboard.
    pub(in crate::app) fn settings_open(&self) -> bool {
        self.overlay == Overlay::Settings
            && self.settings_sheet.is_some()
            && !matches!(self.popover_transition, Some((_, false)))
    }
}
