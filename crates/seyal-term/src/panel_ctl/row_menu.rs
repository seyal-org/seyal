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
                actions.push(StopAgent);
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
    pub(in crate::app) fn run_core_row_item(&mut self, kind: &str, id: &str, action: &str) {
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
        if let Some(at) = menu.items.iter().position(|item| item.action == action) {
            self.set_overlay(Overlay::Palette);
            self.reset_palette_items();
            self.run_row_item(&menu, at);
        }
    }
}
