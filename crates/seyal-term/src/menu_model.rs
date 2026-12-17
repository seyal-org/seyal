//! The macOS menu bar as plain data: which menus and items exist, what each one does and whether it
//! is enabled right now. It carries no AppKit types, so it is tested everywhere; `macos_menu.rs`
//! turns it into the real menu bar.
//!
//! Every item is backed by something the window can already do (a Core action, a default-key
//! command or a window action). Items show no key equivalent: the window's own keymap, which a
//! person can change, stays the only thing that reacts to keys, so a menu can neither steal a
//! terminal chord nor fire a command twice.

use super::keys::Command;

/// A page of the customer documentation the Help menu opens in the default browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HelpPage {
    QuickStart,
    Configuration,
    Keyboard,
}

impl HelpPage {
    /// Where the page lives on the documentation site.
    pub(crate) fn url(self) -> &'static str {
        match self {
            Self::QuickStart => "https://seyal-org.github.io/seyal/start/quick-start/",
            Self::Configuration => "https://seyal-org.github.io/seyal/configure/configuration/",
            Self::Keyboard => "https://seyal-org.github.io/seyal/start/keyboard/",
        }
    }
}

/// What choosing an item asks the window to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    OpenSettings,
    /// A default-key command (`keys::Command`), run exactly as its key would run it.
    Command(Command),
    /// The action palette, listing everything.
    Palette,
    /// The action palette, narrowed to workspaces.
    GoToWorkspace,
    Copy,
    Paste,
    CloseTab,
    CloseOtherTabs,
    CloseWorkspace,
    CloseWindow,
    ShowNotifications,
    MarkAllRead,
    ClearAllNotices,
    Help(HelpPage),
}

/// An item the system provides and owns (its text, behaviour and enabled state).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    About,
    Services,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    Minimize,
    Zoom,
    BringAllToFront,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub title: String,
    pub action: MenuAction,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Item(Item),
    System(System),
    Separator,
}

/// Menus the system treats specially.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// The first menu, named after the app.
    App,
    Plain,
    /// Lists the open windows.
    Window,
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    pub title: &'static str,
    pub role: Role,
    pub entries: Vec<Entry>,
}

/// What the window knows that changes which items are enabled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MenuState {
    /// A pane has the focus.
    pub has_pane: bool,
    /// Tabs in the shown workspace.
    pub tabs: usize,
    pub workspaces: usize,
    /// Agents waiting for a person.
    pub blocked_agents: usize,
    /// Notices in the centre, and the ones not yet seen.
    pub notices: usize,
    pub unseen_notices: usize,
}

/// The stable id of an item, derived from its action so the two cannot drift apart.
pub(crate) fn id_of(action: MenuAction) -> String {
    format!("seyal.menu.{action:?}")
}

/// The action an item id stands for, `None` for ids that are not Seyal's (the system's own items).
pub(crate) fn action_for(id: &str) -> Option<MenuAction> {
    model(&MenuState::default())
        .iter()
        .flat_map(|menu| &menu.entries)
        .find_map(|entry| match entry {
            Entry::Item(item) if id_of(item.action) == id => Some(item.action),
            _ => None,
        })
}

fn item(title: &str, action: MenuAction, enabled: bool) -> Entry {
    Entry::Item(Item {
        title: title.to_owned(),
        action,
        enabled,
    })
}

fn cmd(title: &str, command: Command, enabled: bool) -> Entry {
    item(title, MenuAction::Command(command), enabled)
}

/// The whole menu bar for the current state.
pub(crate) fn model(state: &MenuState) -> Vec<Menu> {
    use Entry::{Separator, System as Sys};
    let pane = state.has_pane;
    let several_tabs = state.tabs > 1;
    vec![
        Menu {
            title: "Seyal",
            role: Role::App,
            entries: vec![
                Sys(System::About),
                Separator,
                item("Settings\u{2026}", MenuAction::OpenSettings, true),
                Separator,
                Sys(System::Services),
                Separator,
                Sys(System::Hide),
                Sys(System::HideOthers),
                Sys(System::ShowAll),
                Separator,
                Sys(System::Quit),
            ],
        },
        Menu {
            title: "File",
            role: Role::Plain,
            entries: vec![
                cmd("New Workspace", Command::NewWorkspace, true),
                cmd("New Tab", Command::NewTab, true),
                Separator,
                cmd("Split Pane Right", Command::SplitRight, pane),
                cmd("Split Pane Down", Command::SplitDown, pane),
                Separator,
                item("Command Palette\u{2026}", MenuAction::Palette, true),
                item(
                    "Go to Workspace\u{2026}",
                    MenuAction::GoToWorkspace,
                    state.workspaces > 0,
                ),
                Separator,
                cmd("Close Pane", Command::ClosePane, pane),
                item("Close Tab", MenuAction::CloseTab, state.tabs > 0),
                item("Close Other Tabs", MenuAction::CloseOtherTabs, several_tabs),
                item(
                    "Close Workspace",
                    MenuAction::CloseWorkspace,
                    state.workspaces > 0,
                ),
                Separator,
                item("Close Window", MenuAction::CloseWindow, true),
            ],
        },
        Menu {
            title: "Edit",
            role: Role::Plain,
            entries: vec![
                item("Copy", MenuAction::Copy, pane),
                item("Paste", MenuAction::Paste, pane),
                Separator,
                cmd("Find\u{2026}", Command::Find, pane),
            ],
        },
        Menu {
            title: "View",
            role: Role::Plain,
            entries: vec![
                cmd("Toggle Sidebar", Command::ToggleSidebar, true),
                cmd("Show Changed Files", Command::ToggleChanges, pane),
                cmd("Show Folder", Command::ToggleFiles, pane),
                cmd("Background Activity", Command::Activity, true),
                Separator,
                cmd("Next Tab", Command::NextTab, several_tabs),
                cmd("Previous Tab", Command::PreviousTab, several_tabs),
                cmd("Next Pane", Command::NextPane, pane),
                cmd("Previous Pane", Command::PreviousPane, pane),
                Separator,
                cmd("Bigger Text", Command::FontLarger, true),
                cmd("Smaller Text", Command::FontSmaller, true),
                cmd("Actual Text Size", Command::FontReset, true),
                Separator,
                cmd("Toggle Full Screen", Command::ToggleFullscreen, true),
            ],
        },
        Menu {
            title: "Notifications",
            role: Role::Plain,
            entries: vec![
                item("Show Notifications", MenuAction::ShowNotifications, true),
                cmd(
                    "Jump to Agent That Needs You",
                    Command::JumpToAttention,
                    state.blocked_agents > 0,
                ),
                Separator,
                item(
                    "Mark All as Read",
                    MenuAction::MarkAllRead,
                    state.unseen_notices > 0,
                ),
                item(
                    "Clear All Notices",
                    MenuAction::ClearAllNotices,
                    state.notices > 0,
                ),
            ],
        },
        Menu {
            title: "History",
            role: Role::Plain,
            entries: vec![cmd("Reopen Closed Pane", Command::ReopenClosed, true)],
        },
        Menu {
            title: "Window",
            role: Role::Window,
            entries: vec![
                Sys(System::Minimize),
                Sys(System::Zoom),
                Separator,
                Sys(System::BringAllToFront),
            ],
        },
        Menu {
            title: "Help",
            role: Role::Help,
            entries: vec![
                item(
                    "Getting Started",
                    MenuAction::Help(HelpPage::QuickStart),
                    true,
                ),
                item(
                    "Configuration",
                    MenuAction::Help(HelpPage::Configuration),
                    true,
                ),
                item(
                    "Keyboard Shortcuts",
                    MenuAction::Help(HelpPage::Keyboard),
                    true,
                ),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(state: &MenuState) -> Vec<Item> {
        model(state)
            .into_iter()
            .flat_map(|menu| menu.entries)
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item),
                _ => None,
            })
            .collect()
    }

    fn enabled(state: &MenuState, title: &str) -> bool {
        items(state)
            .iter()
            .find(|item| item.title == title)
            .unwrap_or_else(|| panic!("no item {title}"))
            .enabled
    }

    #[test]
    fn every_item_id_maps_back_to_its_action_and_ids_are_unique() {
        let all = items(&MenuState::default());
        let mut seen = std::collections::HashSet::new();
        for item in &all {
            assert!(seen.insert(id_of(item.action)), "{} repeats", item.title);
            assert_eq!(action_for(&id_of(item.action)), Some(item.action));
        }
        assert_eq!(action_for("seyal.menu.Nope"), None);
        assert_eq!(action_for("quit"), None);
    }

    #[test]
    fn settings_is_in_the_app_menu_and_nothing_shows_a_shortcut() {
        let bar = model(&MenuState::default());
        assert_eq!(bar[0].role, Role::App);
        assert!(bar[0].entries.iter().any(|e| matches!(
            e,
            Entry::Item(i) if i.action == MenuAction::OpenSettings
        )));
        // The model has no key-equivalent field at all: the keymap alone reacts to keys.
        assert!(
            items(&MenuState::default())
                .iter()
                .all(|i| !i.title.contains('\u{2318}'))
        );
    }

    #[test]
    fn pane_items_follow_the_focus_and_tab_items_follow_the_tab_count() {
        let none = MenuState::default();
        assert!(!enabled(&none, "Copy"));
        assert!(!enabled(&none, "Close Pane"));
        assert!(!enabled(&none, "Close Other Tabs"));
        assert!(enabled(&none, "New Tab"));
        let one = MenuState {
            has_pane: true,
            tabs: 1,
            workspaces: 1,
            ..MenuState::default()
        };
        assert!(enabled(&one, "Copy"));
        assert!(enabled(&one, "Close Tab"));
        assert!(!enabled(&one, "Next Tab"));
        assert!(!enabled(&one, "Close Other Tabs"));
        let two = MenuState { tabs: 2, ..one };
        assert!(enabled(&two, "Next Tab"));
        assert!(enabled(&two, "Close Other Tabs"));
    }

    #[test]
    fn notification_items_follow_the_real_counts() {
        let quiet = MenuState::default();
        for title in [
            "Jump to Agent That Needs You",
            "Mark All as Read",
            "Clear All Notices",
        ] {
            assert!(!enabled(&quiet, title), "{title}");
        }
        assert!(enabled(&quiet, "Show Notifications"));
        let busy = MenuState {
            blocked_agents: 1,
            notices: 3,
            unseen_notices: 2,
            ..MenuState::default()
        };
        for title in [
            "Jump to Agent That Needs You",
            "Mark All as Read",
            "Clear All Notices",
        ] {
            assert!(enabled(&busy, title), "{title}");
        }
    }

    #[test]
    fn help_links_are_https_pages_of_the_documentation_site() {
        for page in [
            HelpPage::QuickStart,
            HelpPage::Configuration,
            HelpPage::Keyboard,
        ] {
            assert!(page.url().starts_with("https://seyal-org.github.io/seyal/"));
        }
    }
}
