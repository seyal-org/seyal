use super::*;

mod chooser;

#[derive(Clone)]
pub(super) enum RenameTarget {
    Workspace(String),
    Tab(String),
    Pane(String),
}

#[derive(Clone, PartialEq)]
pub(super) enum Name {
    Workspace(String),
    Tab { name: String, custom: bool },
    Pane(Option<String>),
}

#[derive(Clone)]
pub(super) struct Rename {
    target: RenameTarget,
    expected: Name,
    restore: Name,
}

impl RenameTarget {
    pub(super) fn of(method: &str, params: &Value) -> Option<Self> {
        Some(match method {
            "workspace.rename" => Self::Workspace(params["workspace"].as_str()?.into()),
            "tab.rename" => Self::Tab(params["tab"].as_str()?.into()),
            "pane.title" => Self::Pane(params["pane"].as_str()?.into()),
            _ => return None,
        })
    }

    pub(super) fn read(&self, model: &Model) -> Option<Name> {
        match self {
            Self::Workspace(id) => model
                .workspaces
                .iter()
                .find(|w| w.id == *id)
                .map(|w| Name::Workspace(w.name.clone())),
            Self::Tab(id) => model.tab_ref(id).ok().map(|t| Name::Tab {
                name: t.name.clone(),
                custom: t.name_is_custom,
            }),
            Self::Pane(id) => model
                .panes
                .iter()
                .find(|p| p.id == *id)
                .map(|p| Name::Pane(p.title_override.clone())),
        }
    }

    pub(super) fn inverse(self, rt: &Runtime, restore: Name) -> Option<Rename> {
        let expected = self.read(&rt.model.locked())?;
        (expected != restore).then_some(Rename {
            target: self,
            expected,
            restore,
        })
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Workspace(_) => "Rename Workspace",
            Self::Tab(_) => "Rename Tab",
            Self::Pane(_) => "Rename Pane",
        }
    }

    fn action(&self) -> (&'static str, &'static str) {
        match self {
            Self::Workspace(_) => ("workspace.changed", "workspace.rename"),
            Self::Tab(_) => ("tab.changed", "tab.rename"),
            Self::Pane(_) => ("pane.changed", "pane.title"),
        }
    }
}

impl Rename {
    pub(super) fn label(&self) -> &'static str {
        self.target.label()
    }

    pub(super) fn apply(mut self, rt: &Runtime) -> Result<Self, ErrorBody> {
        let (event, action) = self.target.action();
        rt.apply_history_layout(event, action, |model| {
            if self.target.read(model).as_ref() != Some(&self.expected) {
                return Err(stale("The name"));
            }
            match (&self.target, &self.restore) {
                (RenameTarget::Workspace(id), Name::Workspace(name)) => {
                    model
                        .rename_workspace(id, name)
                        .map_err(LayoutError::into_error)?;
                }
                (RenameTarget::Tab(id), Name::Tab { name, custom }) => {
                    model
                        .rename_tab(id, name)
                        .map_err(LayoutError::into_error)?;
                    model
                        .workspaces
                        .iter_mut()
                        .flat_map(|ws| &mut ws.tabs)
                        .filter(|tab| tab.id == *id)
                        .for_each(|tab| tab.name_is_custom = *custom);
                }
                (RenameTarget::Pane(id), Name::Pane(title)) => {
                    model
                        .set_title(id, title.clone())
                        .map_err(LayoutError::into_error)?;
                }
                _ => {
                    return Err(err(
                        "invalid_state",
                        "The edit history entry has a different target kind.",
                    ));
                }
            }
            Ok(())
        })?;
        std::mem::swap(&mut self.expected, &mut self.restore);
        Ok(self)
    }
}

#[derive(Clone)]
pub(super) struct Template {
    name: String,
    template: SavedTemplate,
    restored_version: Option<u64>,
}

impl Template {
    pub(super) fn inverse(rt: &Runtime, name: String, template: SavedTemplate) -> Option<Self> {
        (!rt.model.locked().templates.contains_key(&name)).then_some(Self {
            name,
            template,
            restored_version: None,
        })
    }

    pub(super) fn apply(mut self, rt: &Runtime) -> Result<Self, ErrorBody> {
        let action = if self.restored_version.is_none() {
            "layout.template.restore"
        } else {
            "layout.template.delete"
        };
        rt.apply_history_layout("layout.changed", action, |model| {
            let current = model.saved_template(&self.name);
            if let Some(version) = self.restored_version {
                if model.template_version(&self.name) != Some(version)
                    || current.as_ref() != Some(&self.template)
                {
                    return Err(stale("The saved layout"));
                }
                model
                    .template_delete(&self.name)
                    .map_err(LayoutError::into_error)?;
                self.restored_version = None;
            } else {
                if current.is_some() {
                    return Err(stale("The saved layout"));
                }
                model.put_template(self.name.clone(), self.template.clone());
                self.restored_version = model.template_version(&self.name);
            }
            Ok(())
        })?;
        Ok(self)
    }
}

impl Runtime {
    pub(super) fn apply_history_layout(
        &self,
        event: &str,
        action: &str,
        apply: impl FnOnce(&mut Model) -> Result<(), ErrorBody>,
    ) -> Result<(), ErrorBody> {
        let _dispatch = self.defer_dispatch();
        let _gate = self.st.gate.locked();
        self.refuse_layout_if_handed_off()?;
        apply(&mut self.model.locked())?;
        self.st.revision.fetch_add(1, Ordering::SeqCst);
        self.save_layout();
        self.emit(event, json!({"action": action}));
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct CloseTarget {
    workspace: String,
    tab: String,
    kind: CloseKind,
}

#[derive(Clone)]
enum CloseKind {
    Pane {
        pane: String,
        close_empty_workspace: bool,
    },
    Tab,
}

#[derive(Clone, PartialEq)]
struct CloseState {
    workspace_exists: bool,
    tab: Option<TabState>,
}

#[derive(Clone, PartialEq)]
struct TabState {
    workspace: String,
    root: Option<Node>,
    name: String,
    sessions: Vec<(String, String, Option<String>)>,
}

fn workspace_of<'a>(model: &'a Model, tab_id: &str) -> Option<&'a crate::layout::Workspace> {
    model
        .workspaces
        .iter()
        .find(|workspace| workspace.tabs.iter().any(|tab| tab.id == tab_id))
}

impl CloseTarget {
    pub(super) fn before(rt: &Runtime, method: &str, params: &Value) -> Option<Self> {
        let model = rt.model.locked();
        if method == "tab.close" {
            let tab = params["tab"].as_str()?;
            return Some(Self {
                workspace: workspace_of(&model, tab)?.id.clone(),
                tab: tab.into(),
                kind: CloseKind::Tab,
            });
        }
        let pane = params["pane"].as_str()?;
        let (workspace, tab) = model.workspaces.iter().find_map(|workspace| {
            workspace
                .tabs
                .iter()
                .find(|tab| {
                    tab.root.as_ref().is_some_and(|root| {
                        let mut panes = Vec::new();
                        root.panes(&mut panes);
                        panes.iter().any(|id| id == pane)
                    })
                })
                .map(|tab| (workspace, tab))
        })?;
        Some(Self {
            workspace: workspace.id.clone(),
            tab: tab.id.clone(),
            kind: CloseKind::Pane {
                pane: pane.into(),
                close_empty_workspace: params["close_empty_workspace"] == true,
            },
        })
    }

    fn state(&self, rt: &Runtime) -> CloseState {
        self.state_in(&rt.model.locked())
    }

    fn state_in(&self, model: &Model) -> CloseState {
        let tab = workspace_of(model, &self.tab).and_then(|workspace| {
            let tab = workspace.tabs.iter().find(|tab| tab.id == self.tab)?;
            let mut ids = Vec::new();
            if let Some(root) = &tab.root {
                root.panes(&mut ids);
            }
            let sessions = ids
                .iter()
                .filter_map(|id| model.panes.iter().find(|p| p.id == *id))
                .map(|p| (p.id.clone(), p.session.clone(), p.title_override.clone()))
                .collect();
            Some(TabState {
                workspace: workspace.id.clone(),
                root: tab.root.clone(),
                name: tab.name.clone(),
                sessions,
            })
        });
        CloseState {
            workspace_exists: model.workspaces.iter().any(|w| w.id == self.workspace),
            tab,
        }
    }

    fn action(&self) -> (&'static str, Value) {
        match &self.kind {
            CloseKind::Pane {
                pane,
                close_empty_workspace,
            } => (
                "pane.close",
                json!({"pane": pane, "confirm": true, "close_empty_workspace": close_empty_workspace}),
            ),
            CloseKind::Tab => ("tab.close", json!({"tab": self.tab, "confirm": true})),
        }
    }

    /// What closing would end right now (programs and agents in the panes that close), in plain
    /// words; none when only idle shells are there.
    fn running_impact(&self, rt: &Arc<Runtime>) -> Option<String> {
        let panes: Vec<String> = match &self.kind {
            CloseKind::Pane { pane, .. } => vec![pane.clone()],
            CloseKind::Tab => self
                .state(rt)
                .tab?
                .sessions
                .into_iter()
                .map(|(pane, ..)| pane)
                .collect(),
        };
        let mut what = Vec::new();
        for pane in panes {
            let Ok(found) = rt.running_items(Some(&pane), true) else {
                continue;
            };
            for item in found["items"].as_array().into_iter().flatten() {
                let name = item["name"].as_str().unwrap_or("A program");
                what.push(if item["kind"] == "agent" {
                    format!("the agent {name}")
                } else {
                    name.to_owned()
                });
            }
        }
        if what.is_empty() {
            return None;
        }
        what.truncate(8);
        let target = match self.kind {
            CloseKind::Pane { .. } => "pane",
            CloseKind::Tab => "tab",
        };
        Some(format!(
            "Closing this {target} again ends {}. Confirm to close it.",
            what.join(", ")
        ))
    }

    pub(super) fn inverse(self, rt: &Runtime, reply: &Value) -> Option<Close> {
        let id = reply["closed_id"].as_u64()?;
        let expected = self.state(rt);
        Some(Close {
            target: self,
            expected,
            reopen: Some(id),
        })
    }
}

#[derive(Clone)]
pub(super) struct Close {
    target: CloseTarget,
    expected: CloseState,
    reopen: Option<u64>,
}

impl Close {
    fn matches(&self, actual: CloseState) -> bool {
        actual == self.expected
            || (self.reopen.is_some()
                && matches!(self.target.kind, CloseKind::Pane { .. })
                && actual.workspace_exists
                && self.expected.workspace_exists
                && actual.tab.is_none()
                && self.expected.tab.as_ref().is_some_and(|tab| {
                    tab.workspace == self.target.workspace && tab.root.is_none()
                }))
    }

    pub(super) fn reopens(&self, id: u64) -> bool {
        self.reopen == Some(id)
    }

    pub(super) fn record_id(&self) -> Option<u64> {
        self.reopen
    }

    pub(super) fn label(&self) -> &'static str {
        match self.target.kind {
            CloseKind::Pane { .. } => "Close Pane",
            CloseKind::Tab => "Close Tab",
        }
    }

    pub(super) fn apply(self, rt: &Arc<Runtime>, confirm: bool) -> Result<Self, ErrorBody> {
        let revision = rt.layout_revision();
        if !self.matches(self.target.state(rt)) {
            return Err(stale("The tab or its workspace"));
        }
        if let Some(id) = self.reopen {
            let _replay =
                CloseReplayGuard(CLOSE_REPLAY.with(|state| state.replace(Some(self.clone()))));
            let reply = rt.call(
                "closed.reopen",
                json!({"id": id.to_string(), "confirm": confirm}),
            )?;
            let tab = reply["tab"].as_str().ok_or_else(|| {
                err(
                    "outcome_uncertain",
                    "The restored tab is unknown. Review Recently Closed before retrying.",
                )
            })?;
            let workspace = workspace_of(&rt.model.locked(), tab)
                .map(|workspace| workspace.id.clone())
                .ok_or_else(|| {
                    err(
                        "outcome_uncertain",
                        "The restored workspace is unknown. Review Recently Closed before retrying.",
                    )
                })?;
            let kind = match self.target.kind {
                CloseKind::Pane {
                    close_empty_workspace,
                    ..
                } => {
                    let pane = reply["pane"].as_str().ok_or_else(|| {
                        err(
                            "outcome_uncertain",
                            "The restored pane is unknown. Review Recently Closed before retrying.",
                        )
                    })?;
                    CloseKind::Pane {
                        pane: pane.into(),
                        close_empty_workspace,
                    }
                }
                CloseKind::Tab => CloseKind::Tab,
            };
            let target = CloseTarget {
                workspace,
                tab: tab.into(),
                kind,
            };
            return Ok(Self {
                expected: target.state(rt),
                target,
                reopen: None,
            });
        }
        if !confirm && let Some(impact) = self.target.running_impact(rt) {
            // Closing again ends what has started since: ask as an ordinary close does.
            return Err(err("confirmation_required", impact));
        }
        let (action, mut params) = self.target.action();
        params["expected_revision"] = revision.into();
        let reply = rt.call(action, params)?;
        self.target.inverse(rt, &reply).ok_or_else(|| {
            err(
                "outcome_uncertain",
                "The item closed without a history record. Review Recently Closed before retrying.",
            )
        })
    }
}

thread_local! {
    static CLOSE_REPLAY: std::cell::RefCell<Option<Close>> = const { std::cell::RefCell::new(None) };
}

struct CloseReplayGuard(Option<Close>);

impl Drop for CloseReplayGuard {
    fn drop(&mut self) {
        CLOSE_REPLAY.with(|state| state.replace(self.0.take()));
    }
}

impl Runtime {
    pub(in crate::runtime) fn replaying_closed_edit(&self, id: u64) -> bool {
        CLOSE_REPLAY.with(|state| {
            state
                .borrow()
                .as_ref()
                .is_some_and(|close| close.reopens(id))
        })
    }

    pub(in crate::runtime) fn check_closed_edit_place(
        &self,
        model: &Model,
    ) -> Result<(), ErrorBody> {
        CLOSE_REPLAY.with(|state| {
            if let Some(close) = state.borrow().as_ref()
                && !close.matches(close.target.state_in(model))
            {
                return Err(stale("The tab or its workspace"));
            }
            Ok(())
        })
    }
}
