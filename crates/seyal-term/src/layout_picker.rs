//! State shared by the native layout picker, its hit targets and its keyboard controls.

use super::*;

#[path = "layout_picker/card.rs"]
mod card;
#[path = "layout_picker/input.rs"]
mod input;
#[cfg(test)]
#[path = "layout_picker/tests.rs"]
mod tests;

pub(super) const ACTION: &str = "layout.choose";
pub(super) const TITLE: &str = "Choose a layout";
const NAME_LIMIT: usize = 128;

const PRESETS: [(&str, &str, &str); 8] = [
    (
        "lead_and_one_agent",
        "Lead and one agent",
        "The one you picked is on the right",
    ),
    (
        "lead_and_all_agents",
        "Lead and all agents",
        "Scrolls, never squeezes",
    ),
    ("side_by_side", "Side by side", "Two panes side by side"),
    (
        "main_and_stack",
        "Main and stack",
        "One large pane, others beside it",
    ),
    ("two_by_two", "Two by two", "Four equal panes"),
    (
        "main_on_top",
        "Main on top",
        "One wide pane above the others",
    ),
    ("three_columns", "Three columns", "Three equal columns"),
    ("one_pane", "One pane", "The others get their own tabs"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Preset(usize),
    Saved(usize),
    Earlier,
    Later,
    Save,
    Rename,
    Delete,
    Undo,
    Field,
    Keep,
    NewTab,
    Cancel,
}

#[derive(Default)]
pub(super) struct State {
    tab: String,
    lease: Option<String>,
    open: Option<Offer>,
    focus: Option<Hit>,
    choice: Option<Hit>,
    preview: Vec<PaneView>,
    preview_focus: Option<String>,
    preview_requested: Option<Hit>,
    apply_after_preview: Option<bool>,
    editing: Option<Editing>,
    pending: Option<(u64, Operation)>,
    message: Option<String>,
    undo: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Open,
    Preview,
    Apply,
    Save,
    Rename,
    Delete,
    Undo,
}

struct Editing {
    old: Option<String>,
    text: String,
    edit: text_edit::TextEditState,
}

struct Offer {
    id: u64,
    count: u64,
    presets: Vec<Choice>,
    saved: Vec<Choice>,
}

struct Choice {
    id: String,
    picture: Vec<Rect>,
    columns: Option<u64>,
    minimum_rect: Option<Rect>,
    overflow: u64,
    unavailable: Option<String>,
}

impl Choice {
    fn warning_columns(&self, geometry: Geometry) -> Option<u64> {
        if let Some(rect) = self.minimum_rect {
            let columns = geometry.pane(rect).size[0] as u64;
            (columns < 50).then_some(columns)
        } else {
            self.columns
        }
    }
}

fn rect(v: &Value) -> Option<Rect> {
    let [x, y, w, h] = v.as_array()?.as_slice() else {
        return None;
    };
    Some([
        x.as_f64()? as f32,
        y.as_f64()? as f32,
        w.as_f64()? as f32,
        h.as_f64()? as f32,
    ])
}

fn choices(value: &Value, key: &str) -> Option<Vec<Choice>> {
    value
        .as_array()?
        .iter()
        .map(|item| {
            Some(Choice {
                id: item[key].as_str()?.to_owned(),
                picture: item["picture"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(rect)
                    .collect(),
                columns: (item["narrow"] == true)
                    .then(|| item["columns"].as_u64())
                    .flatten(),
                minimum_rect: rect(&item["minimum_rect"]),
                overflow: item["overflow"].as_u64().unwrap_or(0),
                unavailable: item["unavailable"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

impl Offer {
    fn read(value: &Value) -> Option<Self> {
        let presets = choices(&value["presets"], "id")?;
        if !presets
            .iter()
            .map(|item| item.id.as_str())
            .eq(PRESETS.iter().map(|item| item.0))
        {
            return None;
        }
        Some(Self {
            id: cx::requests::next(),
            count: value["pane_count"].as_u64()?,
            presets,
            saved: choices(&value["saved"], "name")?,
        })
    }

    fn choice(&self, hit: &Hit) -> Option<(&Choice, &'static str)> {
        match hit {
            Hit::Preset(index) => Some((self.presets.get(*index)?, "preset")),
            Hit::Saved(index) => Some((self.saved.get(*index)?, "saved")),
            _ => None,
        }
    }
}

impl State {
    fn choice(&self) -> Option<(&Choice, &'static str)> {
        self.open.as_ref()?.choice(self.choice.as_ref()?)
    }

    fn saved(&self) -> Option<&Choice> {
        let (choice, key) = self.choice()?;
        (key == "saved").then_some(choice)
    }

    fn applying(&self) -> bool {
        self.pending.as_ref().is_some_and(|(_, op)| {
            matches!(
                op,
                Operation::Apply
                    | Operation::Save
                    | Operation::Rename
                    | Operation::Delete
                    | Operation::Undo
            )
        })
    }

    fn line<'a>(&'a self, preedit: &'a str) -> Option<field_editor::Line<'a>> {
        let editing = self.editing.as_ref()?;
        Some(field_editor::Line {
            text: &editing.text,
            edit: &editing.edit,
            preedit: Some(preedit),
        })
    }

    fn can_open_new_tab(&self) -> bool {
        self.ready()
            || self.lease.is_some()
                && self.pending.is_none()
                && self
                    .saved()
                    .is_some_and(|choice| choice.unavailable.is_some())
    }

    fn ready(&self) -> bool {
        self.lease.is_some()
            && self
                .choice()
                .is_some_and(|(choice, _)| choice.unavailable.is_none())
            && self.pending.is_none()
            && self.message.is_none()
    }
}

impl App {
    pub(super) fn open_layout_picker(&mut self) {
        if self.overlay == Overlay::ChooseLayout {
            self.close_layout_picker();
            return;
        }
        self.set_overlay(Overlay::ChooseLayout);
        self.layout_picker = State {
            tab: self.tab.clone(),
            ..State::default()
        };
        self.read_layout_picker();
    }

    fn read_layout_picker(&mut self) {
        if self.layout_picker.tab.is_empty() {
            self.layout_picker.message = Some("Open a tab to choose its layout.".into());
            self.force_dirty = true;
            return;
        }
        let width = self.geometry().workspace[2] * self.scale;
        let metrics = self.appearance.metrics;
        let padding = (metrics.pane_padding * 2.0 + metrics.pane_gap) * self.scale;
        self.layout_picker_send(
            ACTION,
            Operation::Open,
            json!({
                "operation":"open", "tab":self.layout_picker.tab,
                "columns": (width / self.cell.0).floor() as u16,
                "padding_columns": (padding / self.cell.0).ceil() as u16,
            }),
        );
    }

    pub(super) fn abandon_layout_picker(&mut self) {
        if let Some(lease) = self.layout_picker.lease.take() {
            self.release_layout_lease(lease);
        }
        self.layout_picker = State::default();
        self.force_dirty = true;
    }

    fn release_layout_lease(&mut self, lease: String) {
        let params = json!({"operation":"cancel", "lease":lease});
        if self.proxy.is_some() {
            if let Some(queue) = self.action_queue(ACTION, &params) {
                queue.submit(move |worker| {
                    let _ = worker.call(ACTION, params);
                });
            }
        } else {
            let _ = self.rt.call(ACTION, params);
        }
    }

    pub(super) fn close_layout_picker(&mut self) {
        if self.overlay == Overlay::ChooseLayout {
            self.set_overlay(Overlay::None);
            // Restoring the pane view must also remove the empty card in this frame.
            self.overlay = Overlay::None;
            self.popover_transition = None;
        }
    }

    fn layout_picker_send(&mut self, action: &'static str, operation: Operation, params: Value) {
        let id = cx::requests::next();
        self.layout_picker.pending = Some((id, operation));
        self.layout_picker.message = None;
        self.force_dirty = true;
        let tag = cx::requests::tag("layout-picker", id);
        let reply = |out: backend::CallResult| {
            out.unwrap_or_else(|err| json!({"error":{"code":err.code, "message":err.message}}))
        };
        if let Some(proxy) = self.proxy.clone() {
            if self.action_queue(action, &params).is_some_and(|queue| {
                let tag = tag.clone();
                queue.submit(move |worker| {
                    let mut value = reply(worker.call(action, params));
                    cx::requests::attach(&mut value, &tag);
                    let _ = proxy.send_event(UserEvent::ActionComplete(action.into(), value));
                })
            }) {
                return;
            }
            self.layout_picker.pending = None;
            self.layout_picker.message = Some("Seyal is busy. Try again in a moment.".into());
        } else {
            let mut value = reply(self.rt.call(action, params));
            cx::requests::attach(&mut value, &tag);
            self.layout_picker_answer(&value);
        }
    }

    pub(super) fn layout_picker_answer(&mut self, reply: &Value) -> bool {
        if cx::requests::asked(reply)["owner"] != "layout-picker" {
            return false;
        }
        let body = cx::requests::body(reply);
        let pending = self
            .layout_picker
            .pending
            .filter(|(id, _)| cx::requests::answers(reply, "layout-picker", *id));
        let Some((_, op)) = pending.filter(|_| self.overlay == Overlay::ChooseLayout) else {
            if let Some(lease) = body["lease"].as_str() {
                self.release_layout_lease(lease.to_owned());
            }
            return true;
        };
        self.layout_picker.pending = None;
        self.force_dirty = true;
        if op == Operation::Preview
            && self.layout_picker.preview_requested != self.layout_picker.choice
        {
            self.preview_layout_picker();
            return true;
        }
        if let Some(error) = body["error"]["message"].as_str() {
            self.layout_picker.preview.clear();
            self.layout_picker.apply_after_preview = None;
            if op == Operation::Apply
                || matches!(
                    body["error"]["code"].as_str(),
                    Some("layout_preview_expired" | "conflict")
                ) && op == Operation::Preview
            {
                self.layout_picker.lease = None;
            }
            self.layout_picker.message = Some(text_safe::clean(error));
            return true;
        }
        match op {
            Operation::Open => {
                self.layout_picker.lease = body["lease"].as_str().map(str::to_owned);
                self.layout_picker.open = Offer::read(body);
                if self.layout_picker.open.is_none() || self.layout_picker.lease.is_none() {
                    self.layout_picker.message =
                        Some("The service returned an incomplete list of layouts.".into());
                }
                self.layout_picker.focus = Some(Hit::Preset(0));
                self.layout_picker.choice = Some(Hit::Preset(0));
            }
            Operation::Preview => {
                self.layout_picker.preview = body["rects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| {
                        let id = item["pane"].as_str()?;
                        let p = self.last_layout["model"]["panes"]
                            .as_array()?
                            .iter()
                            .find(|pane| pane["id"] == id)?;
                        Some(PaneView {
                            pane: id.into(),
                            session: p["session"].as_str()?.into(),
                            rect: rect(&item["rect"])?,
                            floating: false,
                        })
                    })
                    .collect();
                self.layout_picker.preview_focus = body["focus"].as_str().map(str::to_owned);
                if self.layout_picker.preview.is_empty() {
                    self.layout_picker.message = Some("The preview is no longer available.".into());
                }
                if let Some(new_tab) = self.layout_picker.apply_after_preview.take()
                    && self.layout_picker.ready()
                {
                    self.apply_layout_picker(new_tab);
                }
            }
            Operation::Apply => {
                self.layout_picker.lease = None;
                if body["tab"].is_string() {
                    self.close_layout_picker();
                    self.request_layout();
                } else {
                    self.layout_picker.preview.clear();
                    self.layout_picker.message =
                        Some("The service could not apply this layout.".into());
                }
            }
            Operation::Save | Operation::Rename | Operation::Delete | Operation::Undo => {
                if op == Operation::Delete {
                    self.layout_picker.undo = body["undo_revision"].as_u64();
                } else if op == Operation::Undo {
                    self.layout_picker.undo = None;
                }
                self.layout_picker.editing = None;
                self.preedit.clear();
                self.reload_layout_picker();
            }
        }
        true
    }

    pub(super) fn reload_layout_picker(&mut self) {
        if let Some(lease) = self.layout_picker.lease.take() {
            self.release_layout_lease(lease);
        }
        self.layout_picker.preview.clear();
        self.layout_picker.preview_focus = None;
        self.layout_picker.open = None;
        self.layout_picker.choice = None;
        self.read_layout_picker();
    }

    /// Only the frame composer uses this view. Resizing, focus, input and Core keep their actual layout.
    pub(super) fn layout_picker_views(&self) -> Option<Vec<PaneView>> {
        let state = &self.layout_picker;
        if self.overlay == Overlay::ChooseLayout
            && state.tab == self.tab
            && !state.preview.is_empty()
        {
            Some(state.preview.clone())
        } else {
            None
        }
    }

    pub(super) fn layout_picker_preview_sessions(&self) -> impl Iterator<Item = &str> {
        self.layout_picker
            .preview
            .iter()
            .filter(|_| self.layout_picker_previewing())
            .map(|view| view.session.as_str())
    }

    pub(super) fn layout_picker_previewing(&self) -> bool {
        self.overlay == Overlay::ChooseLayout
            && self.layout_picker.tab == self.tab
            && !self.layout_picker.preview.is_empty()
    }

    pub(super) fn layout_picker_focused(&self) -> &str {
        self.layout_picker
            .preview_focus
            .as_deref()
            .filter(|_| self.layout_picker_previewing())
            .unwrap_or(&self.focused)
    }

    pub(super) fn layout_picker_forget_if_tab_changed(&mut self, layout: &Value) {
        if self.overlay != Overlay::ChooseLayout || self.layout_picker.tab.is_empty() {
            return;
        }
        let current = active_workspace(layout).and_then(|workspace| {
            let index = workspace["active_tab"].as_u64()? as usize;
            workspace["tabs"].as_array()?.get(index)
        });
        let before = active_workspace_tabs(&self.last_layout)
            .iter()
            .find(|tab| tab["id"] == self.layout_picker.tab);
        if current != before {
            self.close_layout_picker();
        }
    }

    pub(super) fn layout_picker_editable_line(&self) -> Option<field_editor::Line<'_>> {
        self.layout_picker.line(&self.preedit)
    }

    pub(super) fn draw_layout_picker(&self, scene: &mut UiScene) {
        card::draw(self, scene, card::Layout::for_app(self));
    }
}
