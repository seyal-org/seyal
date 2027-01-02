//! The handoff form's review card and the cross-folder handoff (moved out of `palette_input.rs`
//! unchanged).

use super::*;

impl App {
    /// Turns the handoff form into a review card; no target-folder write occurs in this client.
    pub(in crate::app) fn review_handover(&mut self, form: &form::Form) {
        let values = form.values();
        let kind = values
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let cwd = values
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let task = values.get("task").and_then(Value::as_str).unwrap_or("");
        let notes = values.get("notes").and_then(Value::as_str).unwrap_or("");
        if task.len() > 4096 || notes.len() > 4096 {
            self.failed(
                "Couldn’t review hand-off",
                "The brief and selected content must each be at most 4096 UTF-8 bytes.",
            );
            return;
        }
        let task = form::clean_multiline(task);
        let notes = form::clean_multiline(notes);
        if kind.is_empty() || cwd.is_empty() || task.trim().is_empty() {
            return;
        }
        let from = form
            .preset
            .get("from")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut params =
            json!({"from":from,"new":{"kind":kind,"placement":"tab","cwd":cwd},"task":task});
        if !notes.trim().is_empty() {
            params["context"] = json!({"notes":notes});
        }
        let Some(preview_id) = form.preset.get("preview_id").and_then(Value::as_str) else {
            self.failed(
                "Couldn’t review hand-off",
                "The reply preview expired. Open the form again.",
            );
            return;
        };
        let mut preview_params = params.clone();
        preview_params["preview_id"] = json!(preview_id);
        let preview = self.call("agent.handover.preview", preview_params);
        if preview["bound"] != true {
            self.failed(
                "Couldn’t review hand-off",
                "The source or destination changed. Open the form again.",
            );
            return;
        }
        let canonical_cwd = preview["cwd"].as_str().unwrap_or(&cwd).to_owned();
        params["new"]["cwd"] = json!(canonical_cwd);
        params["preview_id"] = json!(preview_id);
        let clean_task = task.clone();
        let clean_notes = notes.clone();
        let mut rows = vec![
            ("Folder".into(), canonical_cwd.clone()),
            ("Agent kind".into(), kind.clone()),
            ("Task brief".into(), clean_task),
        ];
        let reply_source = form
            .preset
            .get("reply_source")
            .and_then(Value::as_str)
            .unwrap_or("unavailable");
        let generation = form
            .preset
            .get("submission_generation")
            .and_then(Value::as_u64);
        let reply_task = form
            .preset
            .get("reply_task")
            .and_then(Value::as_str)
            .unwrap_or("");
        rows.push((
            "Reply source".into(),
            match generation {
                Some(g) if reply_source != "unavailable" => {
                    format!(
                        "{} · generation {g} · {reply_task}",
                        handoff_source_label(reply_source)
                    )
                }
                _ => "Unavailable; brief entered by you".into(),
            },
        ));
        rows.push((
            "Selected content".into(),
            if clean_notes.is_empty() {
                "None".into()
            } else {
                clean_notes
            },
        ));
        rows.push((
            "Scope".into(),
            "Only the reviewed brief and notes are sent.".into(),
        ));
        self.form = None;
        self.confirm = Some(super::confirm::Confirm {
            title: "Pass this task to another folder?".into(),
            subject: canonical_cwd,
            detail:
                "Review the destination, kind, brief and selected content before creating the task."
                    .into(),
            agents: None,
            action: "agent.handover".into(),
            params,
            label: "Hand Off".into(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: None,
            rich: Some(super::confirm::Rich {
                lead: "Start a new agent in this folder.".into(),
                rows: Vec::new(),
                note: None,
                typed: None,
                review: Some(super::confirm::ReviewBody {
                    sections: rows,
                    scroll: 0,
                }),
            }),
        });
        self.set_overlay(Overlay::Confirm);
    }

    /// Opens a bounded, person-editable brief from an exact qualified settled reply.
    pub(in crate::app) fn open_cross_folder_handoff(&mut self, from: &str, pane: &str) {
        let answer = self.call("agent.get", json!({"agent":from}));
        let session = answer["session"].as_str().unwrap_or("");
        let run_id = answer["run_id"].as_str().unwrap_or("");
        if answer["agent"] != from
            || answer["pane"] != pane
            || session.is_empty()
            || run_id.is_empty()
        {
            self.failed(
                "Couldn’t pass the task on",
                "The source pane changed. Open the form again.",
            );
            return;
        }
        let preview = self.call(
            "agent.handover.preview",
            json!({"agent":from,"pane":pane,"session":session,"run_id":run_id}),
        );
        if preview["preview_id"].as_str().is_none() {
            self.failed(
                "Couldn’t pass the task on",
                "A person with full local access must open this hand-off preview.",
            );
            return;
        }
        let reply = preview["reply"].as_str().unwrap_or("");
        let presets = self.call("agent.presets", json!({}));
        let choices = presets
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|preset| {
                let kind = preset["kind"].as_str()?;
                let mut choice = form::Choice::new(kind, kind);
                choice.disabled = preset["installed"] != true;
                Some(choice)
            })
            .collect::<Vec<_>>();
        if choices.is_empty() {
            self.failed("Couldn’t pass the task on", "No agent kinds are available.");
            return;
        }
        let mut agent = form::Field::new("kind", "Agent kind", form::Control::Pick(choices));
        agent.help = Some("Uses the enabled agent profile for this kind.".into());
        let mut folder = form::Field::new("cwd", "Destination folder", form::Control::Folder);
        folder.optional = false;
        folder.placeholder = Some("Choose the other folder".into());
        folder.help = Some(
            "The receiving agent runs in this folder; nothing is written here by the form.".into(),
        );
        let mut task = form::Field::new(
            "task",
            "Brief",
            form::Control::Multiline {
                max_bytes: 4096,
                rows: 3,
            },
        );
        let qualified = preview["availability"] == "qualified";
        task.text = if qualified {
            form::clean_multiline(reply)
        } else {
            String::new()
        };
        task.help = Some(if qualified {
            format!(
                "Prefilled from the qualified settled {} reply, limited to 4096 UTF-8 bytes. Edit before sending.",
                handoff_source_label(preview["reply_source"].as_str().unwrap_or("agent"))
            )
        } else {
            "No qualified settled reply is available. Enter a brief to continue.".into()
        });
        let mut notes = form::Field::new(
            "notes",
            "Selected content",
            form::Control::Multiline {
                max_bytes: 4096,
                rows: 3,
            },
        );
        notes.optional = true;
        notes.help = Some(
            "Optional. Only content entered here is attached, bounded to 4096 UTF-8 bytes.".into(),
        );
        let mut form = form::Form::new(
            "agent.handover",
            "Pass This Task to Another Agent…",
            "Review Handoff",
            vec![agent, folder, task, notes],
        );
        form.kind = form::Kind::Handover;
        form.preset.insert("from".into(), json!(from));
        form.preset
            .insert("preview_id".into(), preview["preview_id"].clone());
        form.preset
            .insert("reply_source".into(), preview["reply_source"].clone());
        form.preset
            .insert("reply_task".into(), preview["reply_task"].clone());
        form.preset.insert(
            "submission_generation".into(),
            preview["submission_generation"].clone(),
        );
        self.form = Some(form);
        self.set_overlay(Overlay::Palette);
    }
}
