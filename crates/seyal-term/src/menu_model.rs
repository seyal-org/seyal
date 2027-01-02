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
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    OpenSettings,
    /// A default-key command (`keys::Command`), run exactly as its key would run it.
    Command(Command),
    /// The action palette, listing everything.
    Palette,
    /// The action palette, narrowed to workspaces.
    GoToWorkspace,
    UndoEdit,
    RedoEdit,
    RecentlyClosed,
    Copy,
    /// The output, or the command and its output, of the chosen or last finished command.
    CopyOutput,
    CopyCommandAndOutput,
    /// The whole output of the chosen or last finished command, in a read-only view.
    OpenOutput,
    GiveToAgent,
    Paste,
    CloseTab,
    CloseOtherTabs,
    CloseWorkspace,
    CloseWindow,
    ShowNotifications,
    MarkAllRead,
    ClearAllNotices,
    Help(HelpPage),
    /// Brings the window back: out of the Dock, from another Space, in front of other apps.
    RaiseWindow,
    /// Turns Core's `power.keep_awake` on or off.
    ToggleKeepAwake,
    /// Shows the pane of the named agent (Core's `agent.focus`).
    JumpToAgent(String),
    /// Hide Seyal, hide the other apps, minimise the window, quit: Seyal's own items (the system's
    /// ready-made ones carry key equivalents), so no item of the bar can react to a key.
    HideApp,
    HideOthers,
    Minimize,
    Quit,
}

/// An item the system provides and owns (its text, behaviour and enabled state).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    About,
    Services,
    ShowAll,
    Zoom,
    BringAllToFront,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub title: String,
    pub action: MenuAction,
    pub enabled: bool,
    /// `Some` for an item with a checkmark.
    pub checked: Option<bool>,
    pub shortcut: Option<String>,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditLabels {
    pub revision: u64,
    pub supported: bool,
    undo: Option<String>,
    redo: Option<String>,
}

impl EditLabels {
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn from_reply(reply: &serde_json::Value) -> Self {
        let label = |kind: &str| {
            reply[kind]["label"]
                .as_str()
                .map(safe_label)
                .filter(|label| !label.is_empty())
        };
        Self {
            revision: reply["revision"].as_u64().unwrap_or(0),
            supported: reply.get("undo").is_some() && reply.get("redo").is_some(),
            undo: label("undo"),
            redo: label("redo"),
        }
    }
}

/// What the window knows that changes which items are enabled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MenuState {
    pub edits: EditLabels,
    pub shortcuts: Vec<(MenuAction, String)>,
    /// A pane has the focus.
    pub has_pane: bool,
    /// Edit > Copy has something to copy: a pane's, or the page in front's (Output).
    pub can_copy: bool,
    /// Edit > Paste has a place for the text: a pane, or a page's text field.
    pub can_paste: bool,
    /// The focused pane has a finished command whose output can be opened.
    pub has_output: bool,
    /// Tabs in the shown workspace.
    pub tabs: usize,
    pub workspaces: usize,
    /// Agents waiting for a person.
    pub blocked_agents: usize,
    /// Notices in the centre, and the ones not yet seen.
    pub notices: usize,
    pub unseen_notices: usize,
    /// Whether Keep Mac Awake is on; `None` when Core does not offer it here.
    pub keep_awake: Option<bool>,
}

/// The stable id of an item, derived from its action so the two cannot drift apart.
pub(crate) fn id_of(action: &MenuAction) -> String {
    match action {
        MenuAction::JumpToAgent(name) => format!("{AGENT_PREFIX}{name}"),
        other => format!("seyal.menu.{other:?}"),
    }
}

const AGENT_PREFIX: &str = "seyal.menu.agent:";

/// The action an item id stands for, `None` for ids that are not Seyal's (the system's own items).
pub(crate) fn action_for(id: &str) -> Option<MenuAction> {
    if let Some(name) = id.strip_prefix(AGENT_PREFIX) {
        return Some(MenuAction::JumpToAgent(name.to_owned()));
    }
    model(&MenuState::default())
        .iter()
        .flat_map(|menu| &menu.entries)
        .find_map(|entry| match entry {
            Entry::Item(item) if id_of(&item.action) == id => Some(item.action.clone()),
            _ => None,
        })
}

impl MenuAction {
    pub(crate) fn key_command(&self) -> Option<Command> {
        match self {
            Self::Command(command) => Some(*command),
            Self::OpenSettings => Some(Command::OpenSettings),
            Self::UndoEdit => Some(Command::Undo),
            Self::RedoEdit => Some(Command::Redo),
            _ => None,
        }
    }
}

fn item(title: &str, action: MenuAction, enabled: bool) -> Entry {
    Entry::Item(Item {
        title: title.to_owned(),
        action,
        enabled,
        checked: None,
        shortcut: None,
    })
}

fn checked(title: &str, action: MenuAction, enabled: bool, on: bool) -> Entry {
    Entry::Item(Item {
        title: title.to_owned(),
        action,
        enabled,
        checked: Some(on),
        shortcut: None,
    })
}

fn cmd(title: &str, command: Command, enabled: bool) -> Entry {
    item(title, MenuAction::Command(command), enabled)
}

/// The whole menu bar for the current state.
pub(crate) fn model(state: &MenuState) -> Vec<Menu> {
    use Entry::{Separator, System as Sys};
    let app = seyal_client::channel::APP_NAME;
    let pane = state.has_pane;
    let several_tabs = state.tabs > 1;
    let mut menus = vec![
        Menu {
            title: app,
            role: Role::App,
            entries: vec![
                Sys(System::About),
                Separator,
                item("Settings\u{2026}", MenuAction::OpenSettings, true),
                checked(
                    "Keep Mac Awake",
                    MenuAction::ToggleKeepAwake,
                    state.keep_awake.is_some(),
                    state.keep_awake == Some(true),
                ),
                Separator,
                Sys(System::Services),
                Separator,
                item(&format!("Hide {app}"), MenuAction::HideApp, true),
                item("Hide Others", MenuAction::HideOthers, true),
                Sys(System::ShowAll),
                Separator,
                item(&format!("Quit {app}"), MenuAction::Quit, true),
            ],
        },
        Menu {
            title: "File",
            role: Role::Plain,
            entries: vec![
                cmd("New Workspace", Command::NewWorkspace, true),
                cmd("New Tab", Command::NewTab, true),
                cmd("New Agent Task\u{2026}", Command::NewAgentTask, true),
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
                item(
                    state.edits.undo.as_deref().unwrap_or("Undo"),
                    MenuAction::UndoEdit,
                    state.edits.undo.is_some(),
                ),
                item(
                    state.edits.redo.as_deref().unwrap_or("Redo"),
                    MenuAction::RedoEdit,
                    state.edits.redo.is_some(),
                ),
                Separator,
                item("Copy", MenuAction::Copy, state.can_copy),
                item("Copy Command Output", MenuAction::CopyOutput, pane),
                item(
                    "Copy Command and Output",
                    MenuAction::CopyCommandAndOutput,
                    pane,
                ),
                item(
                    if state.has_output {
                        "Open Command Output"
                    } else {
                        "Open Command Output (no finished command here)"
                    },
                    MenuAction::OpenOutput,
                    pane && state.has_output,
                ),
                item("Paste", MenuAction::Paste, state.can_paste),
                Separator,
                item("Give to Agent\u{2026}", MenuAction::GiveToAgent, pane),
                Separator,
                cmd("Find\u{2026}", Command::Find, pane),
            ],
        },
        Menu {
            title: "View",
            role: Role::Plain,
            entries: vec![
                cmd("Sidebar Rail", Command::CompactSidebar, true),
                cmd("Toggle Sidebar", Command::ToggleSidebar, true),
                cmd("Show Changed Files", Command::ToggleChanges, pane),
                cmd("Show Folder", Command::ToggleFiles, pane),
                cmd("Background Activity", Command::Activity, true),
                Separator,
                cmd("Quick Connect", Command::ToggleConnections, true),
                cmd("Connections", Command::OpenConnections, true),
                Separator,
                cmd("Next Tab", Command::NextTab, several_tabs),
                cmd("Previous Tab", Command::PreviousTab, several_tabs),
                cmd("Arrange Panes", Command::ArrangePanes, pane),
                cmd("Choose Layout…", Command::ChooseLayout, state.tabs > 0),
                cmd("Move Pane\u{2026}", Command::MovePane, pane),
                cmd("Next Pane", Command::NextPane, pane),
                cmd("Previous Pane", Command::PreviousPane, pane),
                Separator,
                cmd("Bigger Text", Command::FontLarger, true),
                cmd("Smaller Text", Command::FontSmaller, true),
                cmd("Actual Text Size", Command::FontReset, true),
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
            entries: vec![
                cmd("Reopen Last Closed", Command::ReopenClosed, true),
                item(
                    "Recently Closed…",
                    MenuAction::RecentlyClosed,
                    state.edits.supported,
                ),
            ],
        },
        Menu {
            title: "Window",
            role: Role::Window,
            entries: vec![
                item("Minimize", MenuAction::Minimize, true),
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
    ];
    for menu in &mut menus {
        for entry in &mut menu.entries {
            if let Entry::Item(item) = entry {
                item.shortcut = state
                    .shortcuts
                    .iter()
                    .find(|(action, _)| *action == item.action)
                    .map(|(_, text)| text.clone());
            }
        }
    }
    menus
}

/// How an agent is doing, as the menu-bar icon's menu says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AgentState {
    NeedsYou,
    Failed,
    Finished,
    Working,
    Idle,
}

impl AgentState {
    /// From Core's agent state word.
    pub(crate) fn parse(word: &str) -> Self {
        match word {
            "blocked" => Self::NeedsYou,
            "failed" => Self::Failed,
            "done" => Self::Finished,
            "working" | "running" => Self::Working,
            _ => Self::Idle,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs you",
            Self::Failed => "failed",
            Self::Finished => "finished",
            Self::Working => "working",
            Self::Idle => "idle",
        }
    }
}

const LABEL_MAX: usize = 48;

/// Text that came from outside (agent, workspace and notice names) made safe for a menu: hidden
/// and direction-changing characters removed, one line, bounded.
pub(crate) fn safe_label(text: &str) -> String {
    let clean = super::text_safe::clean(text);
    let mut words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() > LABEL_MAX {
        words = words.chars().take(LABEL_MAX - 1).collect::<String>() + "\u{2026}";
    }
    words
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatusAgent {
    /// Core's agent name (the id the jump uses), unsanitised.
    pub id: String,
    pub name: String,
    pub workspace: String,
    pub state: AgentState,
}

impl StatusAgent {
    pub(crate) fn new(id: &str, workspace: &str, state: AgentState) -> Self {
        Self {
            id: id.to_owned(),
            name: safe_label(id),
            workspace: safe_label(workspace),
            state,
        }
    }
}

/// What the menu-bar icon's menu is made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StatusState {
    pub agents: Vec<StatusAgent>,
    /// Agents, requests and errors that want a person: the notification centre's own count.
    pub needs_you: usize,
    /// Agents waiting for a person (what "jump to the agent that needs you" can reach); the same
    /// number the app menu uses to enable that item.
    pub blocked_agents: usize,
    /// The newest notices, already safe (`safe_label`).
    pub latest_notices: Vec<String>,
    pub notices: usize,
    pub unseen_notices: usize,
    pub keep_awake: Option<bool>,
}

/// The text beside the icon: a count when something needs you, nothing otherwise.
pub(crate) fn status_title(state: &StatusState) -> String {
    match state.needs_you {
        0 => String::new(),
        n => n.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StatusEntry {
    /// A line of text that does nothing.
    Text(String),
    Item(Item),
    Separator,
}

const MAX_LISTED_AGENTS: usize = 8;

/// The menu the menu-bar icon opens.
pub(crate) fn status_menu(state: &StatusState) -> Vec<StatusEntry> {
    use StatusEntry::{Separator, Text};
    let mut out = Vec::new();
    out.push(Text(match state.needs_you {
        0 => "No agents need you".to_owned(),
        1 => "1 needs you".to_owned(),
        n => format!("{n} need you"),
    }));
    let mut agents: Vec<&StatusAgent> = state.agents.iter().collect();
    agents.sort_by_key(|a| a.state);
    // `AgentState` sorts by how much it wants you: NeedsYou first, Idle last.
    for agent in agents.iter().take(MAX_LISTED_AGENTS) {
        let place = if agent.workspace.is_empty() {
            String::new()
        } else {
            format!(" \u{2014} {}", agent.workspace)
        };
        out.push(StatusEntry::Item(Item {
            title: format!("{}{} \u{00b7} {}", agent.name, place, agent.state.label()),
            action: MenuAction::JumpToAgent(agent.id.clone()),
            enabled: true,
            checked: None,
            shortcut: None,
        }));
    }
    if agents.len() > MAX_LISTED_AGENTS {
        out.push(Text(format!(
            "and {} more",
            agents.len() - MAX_LISTED_AGENTS
        )));
    }
    if !state.latest_notices.is_empty() {
        out.push(Separator);
        out.extend(state.latest_notices.iter().take(3).cloned().map(Text));
    }
    out.push(Separator);
    let plain = |title: &str, action: MenuAction, enabled: bool| {
        StatusEntry::Item(Item {
            title: title.to_owned(),
            action,
            enabled,
            checked: None,
            shortcut: None,
        })
    };
    out.push(plain(
        "Show Notifications",
        MenuAction::ShowNotifications,
        true,
    ));
    out.push(plain(
        "Jump to Agent That Needs You",
        MenuAction::Command(Command::JumpToAttention),
        state.blocked_agents > 0,
    ));
    out.push(plain(
        "Mark All as Read",
        MenuAction::MarkAllRead,
        state.unseen_notices > 0,
    ));
    out.push(plain(
        "Clear All Notices",
        MenuAction::ClearAllNotices,
        state.notices > 0,
    ));
    out.push(Separator);
    out.push(StatusEntry::Item(Item {
        title: "Keep Mac Awake".to_owned(),
        action: MenuAction::ToggleKeepAwake,
        enabled: state.keep_awake.is_some(),
        checked: Some(state.keep_awake == Some(true)),
        shortcut: None,
    }));
    out.push(plain(
        "New Workspace",
        MenuAction::Command(Command::NewWorkspace),
        true,
    ));
    out.push(Separator);
    let app = seyal_client::channel::APP_NAME;
    out.push(plain(&format!("Open {app}"), MenuAction::RaiseWindow, true));
    out.push(plain("Settings\u{2026}", MenuAction::OpenSettings, true));
    out.push(plain(&format!("Quit {app}"), MenuAction::Quit, true));
    out
}

/// The icon: a rounded frame holding the "prompt S" of the app icon (a top line, a prompt and a
/// cursor bar), drawn in one colour as a template image (black with alpha) so the menu bar tints it
/// for light and dark. `size` is in pixels.
pub(crate) fn glyph(size: u32) -> Vec<u8> {
    let n = size as f32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let mut set = |x: u32, y: u32, a: f32| {
        let at = ((y * size + x) * 4) as usize;
        rgba[at + 3] = rgba[at + 3].max((a.clamp(0.0, 1.0) * 255.0) as u8);
    };
    let (lo, hi) = (n * 0.10, n * 0.90);
    let radius = n * 0.22;
    let stroke = n * 0.085;
    // Distance to a segment, for soft strokes.
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
    };
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Rounded-rectangle outline.
            let cx = px.clamp(lo + radius, hi - radius);
            let cy = py.clamp(lo + radius, hi - radius);
            let frame = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - radius;
            let mut a = (stroke * 0.5 + 0.5 - frame.abs()).clamp(0.0, 1.0);
            // The top line and prompt as one path, then the cursor bar. The points are those of
            // scripts/make-icon.py, scaled down to sit inside the frame.
            const MARK: [((f32, f32), (f32, f32)); 4] = [
                ((0.57, 0.27), (0.35, 0.41)),
                ((0.35, 0.41), (0.57, 0.56)),
                ((0.57, 0.56), (0.35, 0.71)),
                ((0.62, 0.71), (0.70, 0.71)),
            ];
            let mark = MARK
                .iter()
                .map(|&((ax, ay), (bx, by))| seg(px, py, n * ax, n * ay, n * bx, n * by))
                .fold(f32::MAX, f32::min);
            a = a.max((stroke * 0.5 + 0.5 - mark).clamp(0.0, 1.0));
            if a > 0.0 {
                set(x, y, a);
            }
        }
    }
    rgba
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

    /// I6.3: the Edit menu names each kind of change that Core's history holds (the words are
    /// Core's, asserted per kind in its edit-history tests), and is dimmed when there is none.
    #[test]
    fn the_edit_menu_names_each_kind_of_change_it_undoes_and_redoes() {
        for kind in [
            "Move Tab",
            "Move Pane",
            "Close Pane",
            "Close Tab",
            "Delete Layout",
            "Rename Workspace",
            "Reset Settings",
            "Delete Saved Host",
        ] {
            let state = MenuState {
                edits: EditLabels::from_reply(&serde_json::json!({
                    "revision": 7,
                    "undo": {"label": format!("Undo {kind}")},
                    "redo": {"label": format!("Redo {kind}")},
                })),
                ..MenuState::default()
            };
            assert!(enabled(&state, &format!("Undo {kind}")), "{kind}");
            assert!(enabled(&state, &format!("Redo {kind}")), "{kind}");
        }
        let empty = MenuState {
            edits: EditLabels::from_reply(&serde_json::json!({"undo": null, "redo": null})),
            ..MenuState::default()
        };
        assert!(!enabled(&empty, "Undo") && !enabled(&empty, "Redo"));
    }

    #[test]
    fn every_item_id_maps_back_to_its_action_and_ids_are_unique() {
        let all = items(&MenuState::default());
        let mut seen = std::collections::HashSet::new();
        for item in &all {
            assert!(seen.insert(id_of(&item.action)), "{} repeats", item.title);
            assert_eq!(action_for(&id_of(&item.action)), Some(item.action.clone()));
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
    fn no_item_of_the_bar_or_the_icon_menu_can_carry_a_key_equivalent() {
        // muda gives these ready-made items an accelerator: Hide (Cmd+H), Hide Others, Minimize
        // (Cmd+M), Quit (Cmd+Q), Copy, Paste, Close Window and others. The bar uses only the
        // system items muda leaves without one (read from muda's source, `predefined.rs`
        // `accelerator()`); everything else is a Seyal item, which is built with no accelerator
        // (`MenuItem::with_id(.., None)`). `macos_menu::clear_key_equivalents` then walks the real
        // menu at start-up and takes any that remain off, and a debug build asserts none is left.
        let mut used = Vec::new();
        for menu in model(&MenuState::default()) {
            for entry in menu.entries {
                if let Entry::System(system) = entry {
                    used.push(system);
                }
            }
        }
        // Exactly these, each mapped in `macos_menu::system_item` to the muda item of that name
        // (About, Services, Show All, Zoom, Bring All to Front): a new system item, or one mapped to
        // a different one, has to change this list and be checked for an accelerator first.
        assert_eq!(
            used,
            [
                System::About,
                System::Services,
                System::ShowAll,
                System::Zoom,
                System::BringAllToFront
            ]
        );
        // The four that do carry one are Seyal items.
        let app = seyal_client::channel::APP_NAME;
        for title in [
            format!("Hide {app}"),
            "Hide Others".into(),
            "Minimize".into(),
            format!("Quit {app}"),
        ] {
            assert!(
                items(&MenuState::default())
                    .iter()
                    .any(|i| i.title == title),
                "{title}"
            );
        }
        let icon_quit = status_menu(&StatusState::default())
            .into_iter()
            .any(|e| matches!(e, StatusEntry::Item(i) if i.action == MenuAction::Quit));
        assert!(icon_quit, "the icon's Quit is a plain Seyal item");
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
            can_copy: true,
            can_paste: true,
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

    fn agent(id: &str, state: AgentState) -> StatusAgent {
        StatusAgent::new(id, "Work", state)
    }

    #[test]
    fn the_status_menu_counts_agents_that_need_you_and_lists_them_first() {
        let none = StatusState::default();
        assert_eq!(status_title(&none), "");
        assert!(
            matches!(&status_menu(&none)[0], StatusEntry::Text(t) if t == "No agents need you")
        );
        let busy = StatusState {
            needs_you: 2,
            blocked_agents: 1,
            agents: vec![
                agent("idle-one", AgentState::Idle),
                agent("waits", AgentState::NeedsYou),
                agent("busy", AgentState::Working),
                agent("broke", AgentState::Failed),
            ],
            ..StatusState::default()
        };
        assert_eq!(status_title(&busy), "2");
        let menu = status_menu(&busy);
        assert!(matches!(&menu[0], StatusEntry::Text(t) if t == "2 need you"));
        let listed: Vec<&str> = menu
            .iter()
            .filter_map(|e| match e {
                StatusEntry::Item(i) if matches!(i.action, MenuAction::JumpToAgent(_)) => {
                    Some(i.title.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(listed.len(), 4);
        assert!(listed[0].starts_with("waits") && listed[0].ends_with("needs you"));
        assert!(listed[3].starts_with("idle-one"));
    }

    #[test]
    fn agent_items_round_trip_through_their_ids_and_long_lists_are_cut() {
        let many = StatusState {
            agents: (0..11)
                .map(|i| agent(&format!("a{i}"), AgentState::Idle))
                .collect(),
            ..StatusState::default()
        };
        let menu = status_menu(&many);
        let jumps = menu
            .iter()
            .filter(|e| matches!(e, StatusEntry::Item(i) if matches!(i.action, MenuAction::JumpToAgent(_))))
            .count();
        assert_eq!(jumps, MAX_LISTED_AGENTS);
        assert!(
            menu.iter()
                .any(|e| matches!(e, StatusEntry::Text(t) if t == "and 3 more"))
        );
        let action = MenuAction::JumpToAgent("a3".into());
        assert_eq!(action_for(&id_of(&action)), Some(action));
    }

    #[test]
    fn names_from_outside_are_made_safe_before_they_reach_a_menu() {
        let evil = "build\u{202e}gpj.exe\u{200b}\nsecond line\u{0007}";
        let label = safe_label(evil);
        assert!(!label.contains('\u{202e}') && !label.contains('\u{200b}'));
        assert!(!label.contains('\n') && !label.contains('\u{0007}'));
        let long = safe_label(&"x".repeat(500));
        assert_eq!(long.chars().count(), LABEL_MAX);
        let item = StatusAgent::new("a", evil, AgentState::Idle);
        assert!(!item.workspace.contains('\u{202e}'));
    }

    #[test]
    fn keep_awake_shows_its_state_and_is_disabled_when_unavailable() {
        let off = status_menu(&StatusState {
            keep_awake: Some(false),
            ..StatusState::default()
        });
        let keep = |menu: &[StatusEntry]| {
            menu.iter().find_map(|e| match e {
                StatusEntry::Item(i) if i.action == MenuAction::ToggleKeepAwake => Some(i.clone()),
                _ => None,
            })
        };
        let item = keep(&off).expect("the item is there");
        assert!(item.enabled && item.checked == Some(false));
        let on = status_menu(&StatusState {
            keep_awake: Some(true),
            ..StatusState::default()
        });
        assert_eq!(keep(&on).unwrap().checked, Some(true));
        let gone = keep(&status_menu(&StatusState::default())).unwrap();
        assert!(!gone.enabled);
        // The app menu carries the same item with the same state.
        let bar = model(&MenuState {
            keep_awake: Some(true),
            ..MenuState::default()
        });
        assert!(bar[0].entries.iter().any(|e| matches!(
            e,
            Entry::Item(i) if i.action == MenuAction::ToggleKeepAwake && i.checked == Some(true)
        )));
    }

    #[test]
    fn the_glyph_is_a_template_image_with_something_drawn_and_a_clear_corner() {
        let size = 36;
        let rgba = glyph(size);
        assert_eq!(rgba.len(), (size * size * 4) as usize);
        assert!(rgba.chunks(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));
        assert!(rgba.chunks(4).any(|p| p[3] == 255));
        assert_eq!(rgba[3], 0);
    }
}
