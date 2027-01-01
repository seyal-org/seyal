//! Prepare a palette action from its declared parameters, then run the validated form.

use super::*;

impl App {
    /// Builds the form of a chosen command from what the worker fetched.
    pub(super) fn finish_palette_action(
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
        }
        let row = &full;
        let mut form = form_build::generic(row, &ctx);
        form.confirm = form_build::asks_confirmation(row);
        if name == "settings.set" && default_flow && fetched["settings"].is_array() {
            let choices = settings_sheet::palette_settings(&fetched["settings"]);
            if let Some(chosen) =
                pick::Pick::for_settings(choices, form.clone(), from_list, self.list_before.clone())
            {
                self.list_before = pick::Saved::default();
                return self.enter_pick(chosen);
            }
        }
        if name == "layout.template.save" && !form.fields.is_empty() {
            if let Some(revision) = fetched["layout_revision"].as_u64() {
                form.preset
                    .entry("expected_revision")
                    .or_insert(json!(revision));
            } else if !form.preset.contains_key("expected_revision") {
                form.blocked =
                    Some("Couldn’t read the current layout. Close and try again.".into());
            }
            if default_flow
                && form.blocked.is_none()
                && fetched["layouts"].is_array()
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
        if name == "agent.handover"
            && let Some(from) = self.agent_status.get(&self.focused).map(|a| a.0.clone())
        {
            // The agent handing over is not a choice of who receives.
            if let Some(to) = form.fields.iter_mut().find(|f| f.key == "to")
                && let Control::Pick(options) = &mut to.control
            {
                options.retain(|c| c.value != from);
            }
            form.preset.insert("from".into(), json!(from));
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
            if name == "agent.snooze"
                && let Some(duration) = fields
                    .remove("quiet_duration")
                    .and_then(|value| value.as_f64())
            {
                let unit = fields.remove("quiet_unit");
                let factor = match unit.as_ref().and_then(Value::as_str) {
                    Some("seconds") => 1_000.0,
                    Some("hours") => 3_600_000.0,
                    _ => 60_000.0,
                };
                fields.insert("for_ms".into(), json!((duration * factor).round() as u64));
            }
            let mut values = Value::Object(fields);
            if name == "workspace.defaults"
                && values["color"].is_string()
                && values["cwd"].is_null()
                && values["env"].is_null()
                && values["config"].is_null()
                && self.saves_portable_preferences(&name)
            {
                values["config"] = json!(true);
            }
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
