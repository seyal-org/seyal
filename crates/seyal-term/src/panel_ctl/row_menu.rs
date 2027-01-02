//! One list of actions for each kind of row, used by right-click and ⌘K alike. Core describes
//! what a kind of row can do (`actions.search {row}`); this adds what only the window does
//! (copy the id, pick a colour, show the run) and is also what the right-click menu lists, so
//! the two never differ. A test holds them together for every kind.

use super::panels::SidebarMenuAction::{self, *};
use super::*;
use crate::app::row_actions::{Item, Menu, Subject};

/// The target of the right-click menu that a row of `kind` with `id` stands for.
pub(in crate::app) fn target_of(kind: &str, id: &str) -> Option<NavigationTarget> {
    Some(match kind {
        "tab" => NavigationTarget::Tab(id.to_owned()),
        "pane" => NavigationTarget::Pane(id.to_owned()),
        "workspace" => NavigationTarget::Workspace(id.to_owned()),
        "agent" => NavigationTarget::Agent(format!("agent:{id}")),
        _ => return None,
    })
}

impl App {
    /// The run an agent row's key (`agent:NAME`) stands for, when it has one.
    pub(in crate::app) fn agent_run_id(&self, key: &str) -> Option<String> {
        let name = key.strip_prefix("agent:")?;
        self.panels
            .activity
            .agents
            .iter()
            .find(|agent| agent.name == name)?
            .run_id
            .clone()
    }

    /// Everything a row of this target can do, in menu order: the one list of the kind.
    pub(in crate::app) fn row_menu_actions(
        &self,
        target: &NavigationTarget,
    ) -> Vec<SidebarMenuAction> {
        match target {
            NavigationTarget::Workspace(id) => {
                let mut actions = vec![RenameWorkspace];
                if cfg!(unix) && self.workspace_directory(id).is_some() {
                    actions.push(RevealDirectory);
                }
                actions.push(CopyWorkspaceId);
                actions.extend((0..super::panels::SWATCHES).map(Color));
                actions.push(CustomColor);
                actions.push(CloseWorkspace);
                actions
            }
            NavigationTarget::Tab(_) => vec![
                RenameTab,
                MoveTab,
                CloseOtherTabs,
                CloseTab,
                if self.panels.tabs_titlebar {
                    MoveTabsToSidebar
                } else {
                    MoveTabsToTitleBar
                },
            ],
            NavigationTarget::Pane(id) => {
                let mut actions = vec![
                    RenamePane,
                    MovePaneToTab,
                    SetObjective,
                    ViewObjective,
                    ClearObjective,
                ];
                let row = self.panels.pane_metadata(id);
                if row.is_some_and(|row| row.agent.is_some()) {
                    actions.push(HandoffAgent);
                } else {
                    actions.push(GiveToAgent);
                }
                if self.transfer_host(id).is_some() {
                    actions.push(DownloadFromHost);
                }
                // A finished, failed or exited outcome the pane shows, which Core lets a person
                // clear. An outcome nobody can see (a shell command that worked) has nothing to
                // clear.
                if let Some(a) = row
                    .filter(|row| row.attention.key.is_some() && row.shows_outcome())
                    .map(|row| &row.attention)
                {
                    if a.hidden.is_some() {
                        actions.push(RestoreStatus);
                    } else {
                        actions.extend([ClearStatus, SnoozeStatus]);
                    }
                }
                actions.extend([ConfigureRecovery, ClosePane]);
                actions
            }
            NavigationTarget::Agent(key) => {
                let mut actions = vec![GoToAgent, ShowAgentChanges];
                if self.agent_run_id(key).is_some() {
                    actions.push(ShowAgentRun);
                }
                actions.extend([
                    PassToAgent,
                    QuietAlerts,
                    RenameAgent,
                    InterruptAgent,
                    StopAgent,
                ]);
                actions
            }
            _ => Vec::new(),
        }
    }

    /// ⌘K's menu gets the window's items beside Core's: each one the right-click menu has and
    /// Core's list does not (same title: Core's stands).
    pub(in crate::app) fn add_window_items(&self, menu: &mut Menu) {
        let Some(target) = target_of(&menu.subject.kind, &menu.subject.id) else {
            return;
        };
        for action in self.row_menu_actions(&target) {
            let title = action.label();
            if menu.items.iter().any(|item| item.title == title) {
                continue;
            }
            menu.items.push(Item {
                action: "window".to_owned(),
                title: title.to_owned(),
                description: String::new(),
                core: Value::Null,
                preset: serde_json::Map::new(),
                destructive: action.destructive(),
                unavailable: None,
                own: Some(action),
            });
        }
    }

    /// Runs an item of the window's own, as the right-click menu does.
    pub(in crate::app) fn run_window_item(&mut self, subject: &Subject, action: SidebarMenuAction) {
        let Some(target) = target_of(&subject.kind, &subject.id) else {
            return;
        };
        let run_id = match &target {
            NavigationTarget::Agent(key) => self.agent_run_id(key),
            _ => None,
        };
        self.apply_sidebar_action(&action, target, run_id);
    }

    /// Runs Core's item `action` of the row menu of `kind` for `id`, asking only for what the
    /// row does not decide (the same path ⌘K takes).
    /// The live agents, for the forms that name one (a window whose palette was never opened has
    /// not read them).
    pub(in crate::app) fn read_palette_agents(&mut self) {
        if let Ok(Value::Array(agents)) = self.rt.call("agent.list", json!({})) {
            self.palette_agents = agents;
        }
    }

    pub(in crate::app) fn run_core_row_item(&mut self, kind: &str, id: &str, action: &str) {
        if kind == "agent" {
            self.read_palette_agents();
        }
        let asked = json!({"row": kind, "context": self.palette_scope(), "limit": 20});
        let Ok(reply) = self.rt.call("actions.search", asked) else {
            return;
        };
        let subject = Subject {
            kind: kind.to_owned(),
            id: id.to_owned(),
            label: id.to_owned(),
        };
        let menu = Menu::from_reply(subject, &reply);
        // Only an item that can run opens anything: an unavailable one leaves the window as it is.
        if let Some(at) = menu
            .items
            .iter()
            .position(|item| item.action == action && item.unavailable.is_none())
        {
            self.set_overlay(Overlay::Palette);
            self.reset_palette_items();
            self.run_row_item(&menu, at);
        }
    }
}

/// An item the window lists itself: `window:NAME`, run by [`App::run_named_window_item`].
fn named_item(name: &str, title: &str, description: &str, core: Value) -> Item {
    Item {
        action: format!("window:{name}"),
        title: title.to_owned(),
        description: description.to_owned(),
        core,
        preset: serde_json::Map::new(),
        destructive: false,
        unavailable: None,
        own: None,
    }
}

/// The menu of a row in Recently Closed: what it does is what Return does.
pub(in crate::app) fn closed_menu(subject: Subject, row: &Value) -> Menu {
    let mut reopen = named_item(
        "closed.reopen",
        "Reopen",
        "Bring it back as it was closed.",
        row.clone(),
    );
    if row["available"] == false {
        reopen.unavailable = Some(
            row["reason"]
                .as_str()
                .unwrap_or("This item can\u{2019}t be brought back right now.")
                .to_owned(),
        );
    }
    Menu {
        subject,
        items: vec![reopen],
    }
}

/// A saved layout can also open in a tab of its own (`tab.create`, then `layout.template.load`
/// on that tab). Pin, Rename and Open in a Split have no action behind them and are not listed.
pub(in crate::app) fn add_layout_items(menu: &mut Menu) {
    if menu.subject.kind == "layout" {
        menu.items.insert(
            0,
            named_item(
                "layout.newtab",
                "Open in a New Tab",
                "Open the layout in a tab of its own.",
                json!({}),
            ),
        );
    }
}

/// The menu of a pod row: the three things its buttons do. `index` is the pod's place in the list.
pub(in crate::app) fn pod_menu(name: &str, index: usize) -> Menu {
    let words = [
        ("pod.shell", "Open Shell", "Open a shell in the pod."),
        ("pod.logs", "Show Logs", "Follow the pod\u{2019}s logs."),
        (
            "pod.forward",
            "Forward Port\u{2026}",
            "Forward a port of the pod to this computer.",
        ),
    ];
    Menu {
        subject: Subject {
            kind: "pod".into(),
            id: name.to_owned(),
            label: name.to_owned(),
        },
        items: words
            .into_iter()
            .map(|(id, title, about)| {
                named_item(id, title, about, json!({"index": index, "pod": name}))
            })
            .collect(),
    }
}

/// The menu of a run row in Activity.
pub(in crate::app) fn run_menu(run_id: &str, label: &str, has_place: bool) -> Menu {
    let mut items = vec![named_item(
        "run.show",
        "Show Run",
        "Open what the run asked, changed and ended with.",
        json!({}),
    )];
    items.push(named_item(
        "run.export",
        "Export Run",
        "Copy this run as Markdown.",
        json!({}),
    ));
    if has_place {
        items.push(named_item(
            "run.goto",
            "Go to Pane",
            "Show the pane where it ran.",
            json!({}),
        ));
    }
    Menu {
        subject: Subject {
            kind: "run".into(),
            id: run_id.to_owned(),
            label: label.to_owned(),
        },
        items,
    }
}

impl App {
    /// Shows `menu` as ⌘K shows a row's: its items in the palette's list.
    pub(in crate::app) fn open_window_menu(&mut self, menu: Menu) {
        let Some(chosen) = crate::app::pick::Pick::for_window_menu(menu) else {
            return;
        };
        self.set_overlay(Overlay::Palette);
        self.reset_palette_items();
        self.enter_pick(chosen);
        self.force_dirty = true;
    }

    /// Runs an item of a kind the window lists itself (`window:NAME`).
    pub(in crate::app) fn run_named_window_item(&mut self, subject: &Subject, item: &Item) {
        let name = item.action.trim_start_matches("window:").to_owned();
        // The list the menu came from, for the item that needs it.
        let closed = self
            .pick
            .as_ref()
            .and_then(|pick| pick.previous.as_ref())
            .and_then(|pick| pick.closed.clone());
        self.pick = None;
        match name.as_str() {
            "closed.reopen" => {
                if let Some(list) = closed {
                    self.activate_recently_closed(&list, &item.core);
                }
            }
            "pod.shell" | "pod.logs" | "pod.forward" => {
                let index = item.core["index"].as_u64().unwrap_or(0) as usize;
                let pod = item.core["pod"].as_str().unwrap_or("").to_owned();
                self.set_overlay(Overlay::None);
                crate::app::cx::run_pod_action(self, index, &pod, &name);
            }
            "layout.newtab" => {
                self.set_overlay(Overlay::None);
                // The layout chooser's own way (`layout.choose`: open a session, apply with
                // `new_tab`), which checks the layout fits and leaves no empty tab behind.
                let width = self.geometry().workspace[2] * self.scale;
                let metrics = self.appearance.metrics;
                let padding = (metrics.pane_padding * 2.0 + metrics.pane_gap) * self.scale;
                let opened = self.rt.call(
                    "layout.choose",
                    json!({
                        "operation": "open", "tab": self.tab,
                        "columns": (width / self.cell.0).floor() as u16,
                        "padding_columns": (padding / self.cell.0).ceil() as u16,
                    }),
                );
                let lease = opened
                    .as_ref()
                    .ok()
                    .and_then(|reply| reply["lease"].as_str().map(str::to_owned));
                let Some(lease) = lease else {
                    self.failed(
                        "Couldn\u{2019}t open the layout",
                        opened.err().map_or_else(String::new, |e| e.message),
                    );
                    return;
                };
                let applied = self.rt.call(
                    "layout.choose",
                    json!({"operation": "apply", "lease": lease, "new_tab": true, "saved": subject.id}),
                );
                if let Err(error) = applied {
                    let _ = self.rt.call(
                        "layout.choose",
                        json!({"operation": "cancel", "lease": lease}),
                    );
                    self.failed("Couldn\u{2019}t open the layout", error.message);
                }
                self.refresh_layout();
            }
            "run.show" => {
                self.set_overlay(Overlay::None);
                self.open_run_changes(&subject.id);
            }
            "run.export" => {
                self.set_overlay(Overlay::None);
                if !self.start_run_io(&subject.id, "", None, RunIoOperation::Export) {
                    self.failed("Run action busy", "Try again shortly");
                }
            }
            "run.goto" => {
                self.set_overlay(Overlay::None);
                let place = self
                    .panels
                    .act_rows()
                    .iter()
                    .find(|row| row.run_id.as_deref() == Some(subject.id.as_str()))
                    .and_then(|row| row.place.clone());
                if let Some(place) = place {
                    self.goto_place(&place);
                }
            }
            _ => {}
        }
    }

    /// ⌘K or a right press on the Activity row `row`: the menu of its run.
    pub(in crate::app) fn open_activity_run_menu(&mut self, row: usize) -> bool {
        let Some(found) = self.panels.act_rows().get(row).cloned() else {
            return false;
        };
        let Some(run_id) = found.run_id.clone() else {
            return false;
        };
        self.panels.act_sel = row;
        self.open_window_menu(run_menu(&run_id, &found.name, found.place.is_some()));
        true
    }
}
