//! Bounded per-runtime history of explicit user edits. History stores inverse operations,
//! never action payloads from agents or automation, and publishes labels only.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::MutexGuard,
};

use super::*;

mod chooser;
mod hosts;
mod keys;
mod layout;

mod movement;
pub(super) use movement::{MoveKind, Movement};
mod settings;

#[cfg(test)]
mod tests;

const MAX_EDITS: usize = 64;

pub(super) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "edit.history",
        description: "Read the labels of the next undo and redo for the person using Seyal",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "edit.undo",
        description: "Reverse the last applicable personal edit; an edit requiring confirmation can ask again",
        scope: "control",
        params: "{confirm?:bool,expected_revision?:int}",
    },
    ActionSpec {
        name: "edit.redo",
        description: "Repeat the last applicable personal edit that was undone",
        scope: "control",
        params: "{confirm?:bool}",
    },
];

pub(super) fn handles(method: &str) -> bool {
    matches!(method, "edit.history" | "edit.undo" | "edit.redo")
}

#[derive(Default)]
pub(super) struct History {
    gate: Mutex<()>,
    entries: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    revision: u64,
    reopening: bool,
    undo: VecDeque<Edit>,
    redo: VecDeque<Edit>,
}

#[derive(Clone)]
enum Edit {
    Rename(layout::Rename),
    Move(Movement),
    ChosenLayout(chooser::ChosenLayout),
    DeleteLayout(layout::Template),
    Close(layout::Close),
    OpenedLayout(layout::Close),
    Setting(Box<settings::Change>),
    Host(Box<hosts::Change>),
    Keys(Box<keys::Change>),
    DeleteWorkflow(Box<crate::workflows::actions::Deleted>),
}

impl Edit {
    fn label(&self, direction: &str) -> String {
        let action = match self {
            Self::Rename(rename) => rename.label(),
            Self::Move(movement) => movement.label(),
            Self::ChosenLayout(_) => "Choose Layout",
            Self::DeleteLayout(_) => "Delete Layout",
            Self::Close(close) => close.label(),
            Self::OpenedLayout(_) => "Open Layout in New Tab",
            Self::Setting(setting) if setting.reset => "Reset Settings",
            Self::Setting(_) => "Change Setting",
            Self::Host(host) => host.label(),
            Self::Keys(keys) => keys.label(),
            Self::DeleteWorkflow(_) => "Delete Workflow",
        };
        format!("{direction} {action}")
    }
}

impl Entries {
    fn labels(&self) -> Value {
        let undo = self
            .undo
            .back()
            .map(|edit| json!({"label": edit.label("Undo")}));
        let redo = self
            .redo
            .back()
            .map(|edit| json!({"label": edit.label("Redo")}));
        json!({"undo": undo, "redo": redo, "revision": self.revision})
    }

    fn push(&mut self, edit: Edit) {
        if self.undo.len() == MAX_EDITS {
            self.undo.pop_front();
        }
        self.undo.push_back(edit);
        self.redo.clear();
        self.revision = self.revision.saturating_add(1);
    }
}

thread_local! {
    static LOCAL_ADAPTER: Cell<bool> = const { Cell::new(false) };
    static AUTOMATED: Cell<bool> = const { Cell::new(false) };
    static CALL_DEPTH: Cell<usize> = const { Cell::new(0) };
    static EDIT_GATE: Cell<*const Runtime> = const { Cell::new(std::ptr::null()) };
    static AFTER_EDIT: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
}

/// A nested step inside a user's request is still Seyal's own work.
pub(super) struct CallScope;

impl Drop for CallScope {
    fn drop(&mut self) {
        CALL_DEPTH.with(|depth| depth.set(depth.get() - 1));
    }
}

pub(super) struct EditGuard<'a> {
    previous: *const Runtime,
    gate: Option<MutexGuard<'a, ()>>,
    previous_effects: Vec<Box<dyn FnOnce()>>,
    _dispatch: DispatchDeferral<'a>,
}

impl Drop for EditGuard<'_> {
    fn drop(&mut self) {
        let effects =
            AFTER_EDIT.with(|pending| pending.replace(std::mem::take(&mut self.previous_effects)));
        EDIT_GATE.with(|owner| owner.set(self.previous));
        drop(self.gate.take());
        for effect in effects {
            effect();
        }
    }
}

pub(super) struct PendingEdit(Pending);

enum Pending {
    Rename(layout::RenameTarget, layout::Name),
    Template(String, SavedTemplate),
    Close(layout::CloseTarget),
    Settings(settings::Snapshot),
    Host(Box<hosts::Snapshot>),
    Keys(keys::Snapshot),
}

use crate::layout::{Node, SavedTemplate};

fn stale(what: &str) -> ErrorBody {
    err(
        "edit_conflict",
        format!(
            "{what} changed since this edit. Review its current state and make the change directly."
        ),
    )
}

fn with_origin<T>(flag: &'static std::thread::LocalKey<Cell<bool>>, work: impl FnOnce() -> T) -> T {
    struct Restore(&'static std::thread::LocalKey<Cell<bool>>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            self.0.with(|value| value.set(self.1));
        }
    }
    let _restore = Restore(flag, flag.with(|value| value.replace(true)));
    work()
}

impl Runtime {
    fn edit_person(&self) -> bool {
        !self.automated_edit_call()
            && crate::access::ambient().map_or_else(
                || LOCAL_ADAPTER.with(Cell::get),
                |caller| caller.approved_for.is_none() && crate::access::acts_for_person(&caller),
            )
    }

    /// The local client uses the same identity as before. Mark its requests as coming from an
    /// interactive adapter without changing any grant already attached to the thread.
    pub(crate) fn as_local_edit_client<T>(&self, work: impl FnOnce() -> T) -> T {
        with_origin(&LOCAL_ADAPTER, work)
    }

    /// Stored work keeps its creator's authorization, but runs without a person present.
    pub(crate) fn without_edit_recording<T>(&self, work: impl FnOnce() -> T) -> T {
        with_origin(&AUTOMATED, work)
    }

    pub(crate) fn automated_edit_call(&self) -> bool {
        AUTOMATED.with(Cell::get)
    }

    pub(super) fn edit_call_scope(&self) -> CallScope {
        CALL_DEPTH.with(|depth| depth.set(depth.get() + 1));
        CallScope
    }

    /// Orders recorded actions of different kinds and serializes competing calls before their
    /// snapshot. Events dispatch after the gate is released, including for callbacks into Core.
    pub(super) fn edit_guard(&self, method: &str) -> Option<EditGuard<'_>> {
        if !(handles(method)
            || movement::handles(method)
            || keys::handles(method)
            || matches!(
                method,
                "pane.close"
                    | "pane.reopen"
                    | "tab.close"
                    | "workspace.rename"
                    | "tab.rename"
                    | "pane.title"
                    | super::layout_call::chooser::ACTION
                    | "layout.template.save"
                    | "layout.template.delete"
                    | "settings.set"
                    | "settings.reset"
                    | "config.reload"
                    | "host.add"
                    | "host.edit"
                    | "host.remove"
                    | "host.rename_group"
                    | "workflow.save"
                    | "workflow.delete"
            ))
            || EDIT_GATE.with(|owner| std::ptr::eq(owner.get(), self))
        {
            return None;
        }
        let dispatch = self.defer_dispatch();
        let gate = self.edit_history.gate.locked();
        Some(EditGuard {
            previous: EDIT_GATE.with(|owner| owner.replace(self)),
            gate: Some(gate),
            previous_effects: AFTER_EDIT.with(|pending| pending.take()),
            _dispatch: dispatch,
        })
    }

    pub(crate) fn after_saved_host_edit(&self, effect: impl FnOnce() + 'static) {
        if EDIT_GATE.with(|owner| std::ptr::eq(owner.get(), self)) {
            AFTER_EDIT.with(|pending| pending.borrow_mut().push(Box::new(effect)));
        } else {
            effect();
        }
    }

    pub(crate) fn guard_saved_host_edit(&self) -> Option<impl Drop + '_> {
        self.edit_guard("host.edit")
    }

    pub(super) fn capture_edit(&self, method: &str, params: &Value) -> Option<PendingEdit> {
        if !matches!(
            method,
            "workspace.rename"
                | "tab.rename"
                | "pane.title"
                | "layout.template.delete"
                | "pane.close"
                | "tab.close"
                | "settings.set"
                | "settings.reset"
                | "host.add"
                | "host.edit"
                | "host.remove"
        ) && !keys::handles(method)
            || CALL_DEPTH.with(Cell::get) != 1
            || !self.edit_person()
        {
            return None;
        }
        match method {
            "workspace.rename" | "tab.rename" | "pane.title" => {
                let target = layout::RenameTarget::of(method, params)?;
                let before = target.read(&self.model.locked())?;
                Some(Pending::Rename(target, before))
            }
            "layout.template.delete" => {
                let name = params["name"].as_str()?;
                let template = self.model.locked().saved_template(name)?;
                Some(Pending::Template(name.to_owned(), template))
            }
            "pane.close" | "tab.close" => {
                layout::CloseTarget::before(self, method, params).map(Pending::Close)
            }
            "settings.set" | "settings.reset" => {
                settings::Snapshot::before(self, method, params).map(Pending::Settings)
            }
            "host.add" | "host.edit" | "host.remove" => {
                hosts::Snapshot::before(self, method, params)
                    .map(Box::new)
                    .map(Pending::Host)
            }
            m if keys::handles(m) => keys::Snapshot::before(self, m).map(Pending::Keys),
            _ => None,
        }
        .map(PendingEdit)
    }

    pub(super) fn record_edit(
        &self,
        pending: Option<PendingEdit>,
        reply: &CallResult,
    ) -> Option<u64> {
        let (Some(pending), Ok(reply)) = (pending, reply) else {
            return None;
        };
        let inverse = match pending.0 {
            Pending::Rename(target, before) => target.inverse(self, before).map(Edit::Rename),
            Pending::Template(name, tree) => {
                layout::Template::inverse(self, name, tree).map(Edit::DeleteLayout)
            }
            Pending::Close(target) => target.inverse(self, reply).map(Edit::Close),
            Pending::Settings(before) => before.inverse(self).map(Box::new).map(Edit::Setting),
            Pending::Host(before) => before.inverse(self, reply).map(Box::new).map(Edit::Host),
            Pending::Keys(before) => before.inverse(self).map(Box::new).map(Edit::Keys),
        };
        Some(self.push_edit(inverse?))
    }

    fn push_edit(&self, edit: Edit) -> u64 {
        let (revision, labels) = {
            let mut entries = self.edit_history.entries.locked();
            entries.push(edit);
            (entries.revision, entries.labels())
        };
        self.emit("edit.history", labels);
        revision
    }

    pub(crate) fn record_workflow_delete(&self, change: crate::workflows::actions::Deleted) -> u64 {
        let (revision, labels) = {
            let mut entries = self.edit_history.entries.locked();
            entries.push(Edit::DeleteWorkflow(Box::new(change)));
            (entries.revision, entries.labels())
        };
        self.emit("edit.history", labels);
        revision
    }

    /// Privacy: drop the edits that hold layout names (workspace, tab, layout, folder and host
    /// labels of closed items), so an Undo can never bring them back after their data was erased.
    pub(crate) fn forget_layout_edits(&self) {
        let labels = {
            let mut entries = self.edit_history.entries.locked();
            let keep = |edit: &Edit| {
                matches!(
                    edit,
                    Edit::Setting(_) | Edit::Host(_) | Edit::Keys(_) | Edit::DeleteWorkflow(_)
                )
            };
            entries.undo.retain(keep);
            entries.redo.retain(keep);
            entries.revision = entries.revision.saturating_add(1);
            entries.labels()
        };
        self.emit("edit.history", labels);
    }

    pub(super) fn forget_closed_edit(&self, id: u64) {
        if self.replaying_closed_edit(id) {
            return;
        }
        let labels = {
            let mut entries = self.edit_history.entries.locked();
            let was = entries.undo.len() + entries.redo.len();
            let keep = |edit: &Edit| !matches!(edit, Edit::Close(close) | Edit::OpenedLayout(close) if close.reopens(id));
            entries.undo.retain(keep);
            entries.redo.retain(keep);
            if was == entries.undo.len() + entries.redo.len() {
                return;
            }
            entries.revision = entries.revision.saturating_add(1);
            entries.labels()
        };
        self.emit("edit.history", labels);
    }

    pub(super) fn edit_call(self: &Arc<Self>, method: &str, params: Value) -> CallResult {
        // An in-process integration can read and replay through the adapter, which carries
        // the same explicit person identity as the socket client.
        if !self.edit_person() {
            return Err(err(
                "denied",
                "Only the person using Seyal can read or change their edit history.",
            ));
        }
        if method == "edit.history" {
            return Ok(self.edit_history.entries.locked().labels());
        }
        let mut gate = self.edit_guard(method);
        let undo = method == "edit.undo";
        let (edit, revision, reopen) = {
            let mut entries = self.edit_history.entries.locked();
            if let Some(expected) = params.get("expected_revision")
                && expected.as_u64() != Some(entries.revision)
            {
                return Err(err(
                    "conflict",
                    "The next undo has changed. Use the Edit menu to review it.",
                ));
            }
            if entries.reopening {
                return Err(err(
                    "busy",
                    "Wait for the previous undo to finish reopening its item.",
                ));
            }
            let edit = if undo {
                entries.undo.back()
            } else {
                entries.redo.back()
            }
            .cloned()
            .ok_or_else(|| {
                err(
                    "not_found",
                    if undo {
                        "There is no edit to undo."
                    } else {
                        "There is no edit to redo."
                    },
                )
            })?;
            if let Some(question) =
                chooser::new_tab_undo_question(&edit, undo, &params, entries.revision)
            {
                return Ok(question);
            }
            let reopen = match &edit {
                Edit::Close(close) | Edit::OpenedLayout(close) => close.record_id(),
                _ => None,
            };
            entries.reopening = reopen.is_some();
            (edit, entries.revision, reopen)
        };
        if reopen.is_some() {
            drop(gate.take());
        }

        let confirm = params["confirm"] == true;
        let mut durability_warning = None;
        let applied = match edit {
            Edit::Rename(rename) => rename.apply(self).map(Edit::Rename),
            Edit::Move(movement) => movement.replay(self).map(|edit| {
                self.forget_dismissed_shown();
                Edit::Move(edit)
            }),
            Edit::ChosenLayout(layout) => layout.replay(self).map(Edit::ChosenLayout),
            Edit::DeleteLayout(template) => template.apply(self).map(Edit::DeleteLayout),
            Edit::Close(close) => close.apply(self, confirm).map(Edit::Close),
            Edit::OpenedLayout(close) => close.apply(self, confirm).map(Edit::OpenedLayout),
            Edit::Setting(setting) => setting
                .apply(self, confirm)
                .map(|edit| Edit::Setting(Box::new(edit))),
            Edit::Host(host) => host.apply(self).map(|edit| Edit::Host(Box::new(edit))),
            Edit::Keys(keys) => keys.apply(self).map(|edit| Edit::Keys(Box::new(edit))),
            Edit::DeleteWorkflow(change) => change.apply(self, undo).map(|warning| {
                durability_warning = warning;
                Edit::DeleteWorkflow(change)
            }),
        };
        if reopen.is_some() {
            gate = self.edit_guard(method);
        }
        let (mut labels, emit) = {
            let mut entries = self.edit_history.entries.locked();
            entries.reopening = false;
            let inverse = match applied {
                Ok(inverse) => Ok(inverse),
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "edit_conflict" | "not_found" | "denied"
                    ) =>
                {
                    Err(error)
                }
                Err(error) => return Err(error),
            };
            let same_revision = revision == entries.revision;
            let stack = if undo {
                &mut entries.undo
            } else {
                &mut entries.redo
            };
            let removed = if let Some(id) = reopen {
                let was = stack.len();
                stack.retain(|edit| !matches!(edit, Edit::Close(close) | Edit::OpenedLayout(close) if close.reopens(id)));
                stack.len() != was
            } else {
                stack.pop_back().is_some()
            };
            if let Ok(inverse) = inverse {
                // A new edit while the item was starting invalidated redo.
                if same_revision {
                    if undo {
                        entries.redo.push_back(inverse);
                    } else {
                        entries.undo.push_back(inverse);
                    }
                }
            } else if let Err(error) = inverse {
                if removed {
                    entries.revision = entries.revision.saturating_add(1);
                    let labels = entries.labels();
                    drop(entries);
                    self.emit("edit.history", labels);
                }
                return Err(error);
            }
            if removed {
                entries.revision = entries.revision.saturating_add(1);
            }
            (entries.labels(), removed)
        };
        if emit {
            self.emit("edit.history", labels.clone());
        }
        drop(gate);
        if let Some(warning) = durability_warning {
            labels["durability_warning"] = json!(warning);
        }
        Ok(labels)
    }
}
