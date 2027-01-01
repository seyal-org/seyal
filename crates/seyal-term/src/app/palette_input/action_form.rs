//! Prepare a palette action from its declared parameters, then run the validated form.

use super::*;

impl App {
    /// Builds the form of a chosen command from what the worker fetched.
    pub(in crate::app) fn finish_palette_action(
        &mut self,
        name: String,
        row: Value,
        from_list: bool,
        fetched: Value,
    ) {
        if name == pick::recently_closed::LIST {
            return self.recently_closed_loaded(fetched);
        }
        if let Some(agents) = fetched["agents"].as_array() {
            self.palette_agents = agents.clone();
        }
        let probing = std::mem::take(&mut self.probing);
        if name == "kube.pane_set" && self.place_menu_from_palette(&row) {
            return;
        }
        let mut ctx = self.form_context();
        ctx.layouts = fetched["layouts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|n| Choice::new(n, panels::plain(n, 60)))
            .collect();
        worktree_flow::add_repositories(&mut ctx, &fetched["repositories"]);
        if name == "agent.start" {
            if probing {
                return self.leave_probe();
            }
            let presets = fetched["presets"].as_array().cloned().unwrap_or_default();
            let repo = fetched["repo"].as_str().map(str::to_owned);
            let mut form = agent_form::start_agent(presets, &ctx, repo, &self.agent_task_draft);
            form.can_back = from_list;
            // Esc brings back the list that was showing: same rows, text and row.
            self.leave_probe();
            self.form = Some(form);
            self.force_dirty = true;
            return;
        }
        // The list holds short rows; the parameters come with the fetch.
        let mut full = row;
        if full["args"].is_null()
            && let Some(found) = Self::row_in_search(&fetched["search"], &name)
        {
            full["args"] = found["args"].clone();
            // A row opened by id alone has no words of its own yet: take the registry's.
            if full["title"].as_str().is_none_or(|t| t == name) {
                for key in ["title", "description", "submit", "labels", "hints"] {
                    full[key] = found[key].clone();
                }
            }
            for key in ["form", "fields", "require", "preset"] {
                if full[key].is_null() {
                    full[key] = found[key].clone();
                }
            }
        }
        if name == "pane.move" && full["preset"]["tab"].is_null() {
            // The current tab is never an implicit destination. A pane menu supplies its own
            // source pane, even when another pane has focus.
            ctx.tab = None;
            let source = full["preset"]["pane"].as_str().or(ctx.pane.as_deref());
            ctx.tabs = source.map_or_else(Vec::new, |pane| self.pane_move_destinations(pane));
            if let Some(source) = source {
                full["preset"]["pane"] = json!(source);
            }
        }
        if name == "tab.move"
            && full["preset"]["workspace"].is_null()
            && let Some(source) = ctx.workspace.take()
        {
            ctx.workspaces.retain(|choice| choice.value != source);
        }
        form_build::catalogue::fill_choices(self.chrome_colors(), &full, &fetched, &mut ctx);
        let default_flow = form_build::default_flow(&full);
        if full["key"] == "workspace.defaults#Workspace Colour…" && default_flow {
            full["fields"] = json!(["color"]);
            full["require"] = json!(["color"]);
            if self.saves_portable_preferences(&name) {
                full["preset"]["config"] = json!(true);
            }
        }
        let row = &full;
        let mut form = form_build::generic(row, &ctx);
        form.confirm = form_build::asks_confirmation(row);
        if row["key"] == palette_rows::THEME_FILE_ROW {
            form.preset.insert("create_if_absent".into(), json!(true));
        }
        if name == "settings.set" && default_flow && fetched["settings"].is_array() {
            let choices = settings_sheet::palette_settings(&fetched["settings"]);
            if let Some(chosen) =
                pick::Pick::for_settings(choices, form.clone(), from_list, self.list_before.clone())
            {
                self.list_before = pick::Saved::default();
                return self.enter_pick(chosen);
            }
        }
        if name == "layout.template.save" {
            form.preset.insert("create_if_absent".into(), json!(true));
            if default_flow
                && form.blocked.is_none()
                && let Some(chosen) = pick::Pick::for_layout_save(
                    form.clone(),
                    &ctx,
                    from_list,
                    self.list_before.clone(),
                )
            {
                self.list_before = pick::Saved::default();
                return self.enter_pick(chosen);
            }
        }
        if name == "agent.snooze"
            && default_flow
            && let Some(chosen) =
                pick::Pick::for_quiet_alerts(form.clone(), from_list, self.list_before.clone())
        {
            self.list_before = pick::Saved::default();
            return self.enter_pick(chosen);
        }
        if name == "worktree.remove" {
            worktree_flow::shape_remove(&mut form, &fetched["repositories"]);
        }
        // The agent of the pane the palette was opened for, not of the one focused now.
        let handing = row["preset"]["from"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| self.agent_status.get(&self.focused).map(|a| a.0.clone()));
        if name == "agent.handover"
            && let Some(from) = handing
        {
            // The agent handing over is not a choice of who receives.
            if let Some(to) = form.fields.iter_mut().find(|f| f.key == "to")
                && let Control::Pick(options) = &mut to.control
            {
                options.retain(|c| c.value != from);
            }
            form.preset.insert("from".into(), json!(from));
        }
        if name == "agent.handover"
            && let Some(text) = self.handover_fill.take()
            && let Some(task) = form.fields.iter_mut().find(|f| f.key == "task")
        {
            task.text = form::clean_multiline(&text);
        }
        if pick::wants(&form) {
            let saved = std::mem::take(&mut self.list_before);
            if let Some(chosen) = pick::Pick::new(form, from_list, saved) {
                return self.enter_pick(chosen);
            }
            return;
        }
        if probing {
            return self.leave_probe();
        }
        if form.fields.is_empty() && form.blocked.is_none() {
            self.run_form(form);
        } else {
            form.can_back = from_list;
            self.leave_probe();
            self.form = Some(form);
            self.force_dirty = true;
        }
    }

    /// Runs a validated form: the confirmation card for a destructive action, else the action.
    pub(in crate::app) fn run_form(&mut self, form: form::Form) {
        if form.kind == form::Kind::Handover {
            return self.review_handover(&form);
        }
        if matches!(form.kind, form::Kind::Give(_)) {
            return self.give_run(form);
        }
        if matches!(form.kind, form::Kind::Waiting(_)) {
            return self.waiting_edit_run(form);
        }
        if form.kind == form::Kind::Pods {
            return self.pods_form_run(form);
        }
        if matches!(form.kind, form::Kind::Forward(_)) {
            return self.forward_form_run(form);
        }
        let (name, mut params) = if let Some(started) = agent_form::submit(&form) {
            started
        } else {
            let mut fields = form.values();
            let name = form.action.clone();
            if name == "agent.snooze" {
                snooze_values(&mut fields, panels::run_now::now_ms());
            }
            let mut values = Value::Object(fields);
            // Saving a visual setting from the UI follows the same path as a preset.
            if matches!(name.as_str(), "settings.set" | "settings.reset")
                && values["client"].is_null()
                && values["config"].is_null()
                && self.saves_portable_preferences(&name)
                && values["key"]
                    .as_str()
                    .is_some_and(|key| self.is_portable_setting(key))
            {
                values["config"] = json!(true);
            }
            (name.clone(), agent_ui::shape_params(&name, values))
        };
        if form.kind == form::Kind::Created {
            self.open_created_worktree(&form);
            return;
        }
        if name == "theme.import"
            && form
                .fields
                .iter()
                .any(|field| field.kind.as_deref() == Some("file"))
        {
            return self.import_palette_theme(params);
        }
        if worktree_flow::is_worktree_form(&name) && !form.confirm {
            // The form stays up, with what was typed, until Core answers.
            if let Some(open) = self.form.as_mut() {
                open.busy = true;
            }
            self.launch_action(name, params);
            self.force_dirty = true;
            return;
        }
        self.form = None;
        if matches!(form.kind, form::Kind::StartAgent { .. }) {
            self.agent_task_draft.clear();
            self.agent_task_started.push_back(form.clone());
        }
        if form.confirm {
            if name != "resume.recovery" {
                self.open_confirm(&name, params);
                return;
            }
            // Save Recovery confirms from the form where every argument can be read and edited.
            self.row_item_words = None;
            params["confirm"] = json!(true);
        }
        // Closed first: a task that fails at once (no event loop) reopens its form.
        self.set_overlay(Overlay::None);
        if name == "layout.template.save" && self.proxy.is_none() {
            self.action(&name, params);
        } else {
            self.launch_action(name, params);
        }
        self.force_dirty = true;
    }
}

fn snooze_values(fields: &mut serde_json::Map<String, Value>, now: u64) {
    if let Some(duration) = fields.remove("quiet_duration").and_then(|v| v.as_f64()) {
        let unit = fields.remove("quiet_unit");
        let factor = match unit.as_ref().and_then(Value::as_str) {
            Some("seconds") => 1_000.0,
            Some("hours") => 3_600_000.0,
            _ => 60_000.0,
        };
        fields.insert("for_ms".into(), json!((duration * factor).round() as u64));
    }
    if !fields.contains_key("until_ms")
        && let Some(ms) = fields
            .get("for_ms")
            .and_then(Value::as_u64)
            .filter(|ms| *ms > 0)
    {
        // Use the time of submission even if the window's action queue is busy.
        const MAX_SNOOZE_MS: u64 = 7 * 24 * 60 * 60 * 1000;
        fields.insert(
            "until_ms".into(),
            json!(now.saturating_add(ms.min(MAX_SNOOZE_MS))),
        );
    }
}

#[cfg(test)]
#[test]
fn p20c_snooze_submission_uses_absolute_deadlines() {
    let now = 12_345;
    for (mut values, expected) in [
        (json!({"for_ms": 900_000}), json!(now + 900_000)),
        (
            json!({"quiet_duration": 0.5, "quiet_unit": "hours"}),
            json!(now + 1_800_000),
        ),
        (json!({"for_ms": 0, "until_ms": 50_000}), json!(50_000)),
        (json!({"for_ms": 0}), Value::Null),
    ] {
        snooze_values(values.as_object_mut().unwrap(), now);
        assert_eq!(values["until_ms"], expected);
        assert!(values["for_ms"].is_u64());
        assert!(values.get("quiet_duration").is_none() && values.get("quiet_unit").is_none());
    }
}
