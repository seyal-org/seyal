//! Default keys of the window: which chord means which command, per platform. Pure data so the
//! table is tested without a window; the window turns a [`Command`] into Core actions. Chords a
//! person binds in the `[keys]` config are looked up before this table, so they win.

#[path = "keys/window.rs"]
pub(crate) mod window;

/// What a chord is, independent of how the platform spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Command on macOS, the logo key elsewhere.
    pub logo: bool,
}

/// A key without its modifiers' effect: lower-case letter, unshifted symbol, or a named key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Char(char),
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Left,
    Right,
    Up,
    Down,
    F11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    NewTab,
    NewWorkspace,
    /// 1-based tab position.
    TabAt(u8),
    NextTab,
    PreviousTab,
    SplitRight,
    SplitDown,
    NextPane,
    PreviousPane,
    ClosePane,
    /// Lifts the focused pane out of the tiling to float, or docks it back.
    PopOutPane,
    JumpToAttention,
    /// The bell's inbox: open it, or close it.
    ToggleInbox,
    /// Quick Connect: open it, or close it.
    ToggleConnections,
    ChooseLayout,
    /// The picker for moving the focused pane: a new tab, beside a pane, another tab or a new
    /// workspace.
    MovePane,
    /// The Connections view: open it, or close it.
    OpenConnections,
    /// Full sidebar and compact rail, one after the other (the sidebar stays on screen).
    CompactSidebar,
    /// Shows or hides the sidebar.
    ToggleSidebar,
    /// The right panel as the focused pane's changed files, or as its folder.
    ToggleChanges,
    ToggleFiles,
    ToggleFullscreen,
    FontLarger,
    FontSmaller,
    FontReset,
    Find,
    Undo,
    Redo,
    ReopenClosed,
    ZoomPane,
    ArrangePanes,
    FocusPane(&'static str),
    ToggleBroadcast,
    ScrollLines(i32),
    ScrollPages(i32),
    ScrollTop,
    ScrollBottom,
    PreviousPrompt,
    NextPrompt,
    /// 1-based workspace quick slot.
    WorkspaceSlot(u8),
    Activity,
    /// The Settings window (Command+, on macOS, Ctrl+, elsewhere).
    OpenSettings,
    /// New Agent Task (Option+Command+N on macOS).
    NewAgentTask,
    /// The workflows list: open it, or close it (Shift+Command+R on macOS).
    RunWorkflow,
}

/// The legacy Reopen key freed by the shortcut update.
pub(crate) fn released_reopen_key(mac: bool) -> Option<(Mods, Key)> {
    mac.then_some((
        Mods {
            logo: true,
            ctrl: false,
            alt: false,
            shift: false,
        },
        Key::Char('p'),
    ))
}

/// The base key for a typed character: shifted symbols map back to the key that makes them.
pub(crate) fn base_char(c: char) -> char {
    match c {
        '}' => ']',
        '{' => '[',
        '+' => '=',
        '_' => '-',
        ')' => '0',
        '|' => '\\',
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        c => c.to_ascii_lowercase(),
    }
}

/// The command a chord runs by default. `mac` selects the macOS table (Command is the leader);
/// elsewhere Ctrl+Shift is.
pub(crate) fn command(mac: bool, mods: Mods, key: Key) -> Option<Command> {
    use Command::*;
    // Function keys and shift-scrolling are the same everywhere.
    if key == Key::F11 && !mods.ctrl && !mods.alt && !mods.logo {
        return Some(ToggleFullscreen);
    }
    if mods.shift && !mods.ctrl && !mods.alt && !mods.logo {
        return match key {
            Key::PageUp => Some(ScrollPages(-1)),
            Key::PageDown => Some(ScrollPages(1)),
            Key::Home => Some(ScrollTop),
            Key::End => Some(ScrollBottom),
            _ => None,
        };
    }
    let digit = |c: char| c.to_digit(10).filter(|d| *d >= 1).map(|d| d as u8);
    if mac {
        if mods.ctrl && mods.logo && !mods.alt && !mods.shift && key == Key::Char('f') {
            return Some(ToggleFullscreen);
        }
        if !mods.logo || mods.ctrl {
            return None;
        }
        return match (mods.alt, mods.shift, key) {
            (false, false, Key::Char(',')) => Some(OpenSettings),
            (false, false, Key::Char('t')) => Some(NewTab),
            (false, true, Key::Char('t')) => Some(ReopenClosed),
            (false, true, Key::Char('n')) => Some(NewWorkspace),
            (true, false, Key::Char('n')) => Some(NewAgentTask),
            (false, false, Key::Char(c @ '1'..='9')) => digit(c).map(TabAt),
            (false, true, Key::Char(']')) => Some(NextTab),
            (false, true, Key::Char('[')) => Some(PreviousTab),
            (false, false, Key::Char(']')) => Some(NextPane),
            (false, false, Key::Char('[')) => Some(PreviousPane),
            (false, false, Key::Char('d')) => Some(SplitRight),
            (false, true, Key::Char('d')) => Some(SplitDown),
            (false, false, Key::Char('w')) => Some(ClosePane),
            (false, false, Key::Char('j')) => Some(JumpToAttention),
            (false, true, Key::Char('b')) => Some(ToggleInbox),
            (false, true, Key::Char('k')) => Some(ToggleConnections),
            (false, true, Key::Char('l')) => Some(ChooseLayout),
            (false, false, Key::Char('i')) => Some(MovePane),
            (false, true, Key::Char('r')) => Some(RunWorkflow),
            (true, true, Key::Char('k')) => Some(OpenConnections),
            (false, false, Key::Char('\\')) => Some(CompactSidebar),
            (true, false, Key::Char('\\')) => Some(ToggleSidebar),
            (false, true, Key::Char('g')) => Some(ToggleChanges),
            (false, true, Key::Char('o')) => Some(ToggleFiles),
            (false, _, Key::Char('=')) => Some(FontLarger),
            (false, false, Key::Char('-')) => Some(FontSmaller),
            (false, false, Key::Char('0')) => Some(FontReset),
            (false, false, Key::Char('f')) => Some(Find),
            (false, false, Key::Char('z')) => Some(Undo),
            (false, true, Key::Char('z')) => Some(Redo),
            (false, true, Key::Enter) => Some(ZoomPane),
            (false, false, Key::Up) => Some(ScrollLines(-1)),
            (false, false, Key::Down) => Some(ScrollLines(1)),
            (false, true, Key::Up) => Some(PreviousPrompt),
            (false, true, Key::Down) => Some(NextPrompt),
            (true, false, Key::Left) => Some(FocusPane("left")),
            (true, false, Key::Right) => Some(FocusPane("right")),
            (true, false, Key::Up) => Some(FocusPane("up")),
            (true, false, Key::Down) => Some(FocusPane("down")),
            (true, false, Key::Char('i')) => Some(ToggleBroadcast),
            (true, false, Key::Char('o')) => Some(PopOutPane),
            (true, false, Key::Char('0')) => Some(Activity),
            (true, false, Key::Char(c @ '1'..='9')) => digit(c).map(WorkspaceSlot),
            _ => None,
        };
    }
    // Other platforms.
    // Run a Workflow: Ctrl+Alt+Shift+R (Ctrl+Shift+R still rotates a split).
    if mods.ctrl && mods.alt && mods.shift && !mods.logo && key == Key::Char('r') {
        return Some(RunWorkflow);
    }
    if mods.ctrl && !mods.alt && !mods.logo {
        if !mods.shift {
            return match key {
                Key::PageDown => Some(NextTab),
                Key::PageUp => Some(PreviousTab),
                Key::Char(',') => Some(OpenSettings),
                _ => None,
            };
        }
        return match key {
            Key::Char('t') => Some(NewTab),
            Key::Char('z') => Some(Undo),
            Key::Char('n') => Some(NewWorkspace),
            Key::Char(c @ '1'..='9') => digit(c).map(TabAt),
            Key::PageDown => Some(NextTab),
            Key::PageUp => Some(PreviousTab),
            Key::Char(']') => Some(NextPane),
            Key::Char('[') => Some(PreviousPane),
            Key::Char('d') => Some(SplitRight),
            Key::Char('e') => Some(SplitDown),
            Key::Char('w') => Some(ClosePane),
            Key::Char('j') => Some(JumpToAttention),
            Key::Char('b') => Some(ToggleInbox),
            Key::Char('k') => Some(ToggleConnections),
            Key::Char('i') => Some(MovePane),
            Key::Char('\\') => Some(CompactSidebar),
            Key::Char('g') => Some(ToggleChanges),
            Key::Char('o') => Some(ToggleFiles),
            Key::Char('=') => Some(FontLarger),
            Key::Char('-') => Some(FontSmaller),
            Key::Char('0') => Some(FontReset),
            Key::Char('f') => Some(Find),
            Key::Left => Some(FocusPane("left")),
            Key::Right => Some(FocusPane("right")),
            Key::Up => Some(ScrollLines(-1)),
            Key::Down => Some(ScrollLines(1)),
            _ => None,
        };
    }
    if mods.ctrl && mods.alt && !mods.logo {
        return match (mods.shift, key) {
            (true, Key::Up) => Some(FocusPane("up")),
            (true, Key::Down) => Some(FocusPane("down")),
            (true, Key::PageUp) => Some(PreviousPrompt),
            (true, Key::PageDown) => Some(NextPrompt),
            (true, Key::Char('k')) => Some(OpenConnections),
            (true, Key::Char('l')) => Some(ChooseLayout),
            (true, Key::Char('i')) => Some(ToggleBroadcast),
            (true, Key::Char('t')) => Some(ReopenClosed),
            (true, Key::Char('z')) => Some(Redo),
            (false, Key::Char('0')) => Some(Activity),
            (false, Key::Char('\\')) => Some(ToggleSidebar),
            (false, Key::Char('o')) => Some(PopOutPane),
            (false, Key::Char(c @ '1'..='9')) => digit(c).map(WorkspaceSlot),
            _ => None,
        };
    }
    // Pending picker packages. Install each default when its typed picker is available:
    // Move Pane: Cmd+I (Ctrl+Shift+I) opens the move picker (Command::MovePane).
    None
}

/// Chords whose window meaning changed in the shortcut update. Wait for the user's map
/// before either a new command or an older fallback can consume one.
pub(crate) fn waits_for_keymap(mac: bool, mods: Mods, key: Key) -> bool {
    if released_reopen_key(mac) == Some((mods, key)) {
        return true;
    }
    use Command::*;
    match command(mac, mods, key) {
        Some(
            ChooseLayout
            | Undo
            | Redo
            | ZoomPane
            | FocusPane("up" | "down")
            | PreviousPrompt
            | NextPrompt
            | ReopenClosed,
        ) => true,
        Some(ToggleBroadcast) => !mac,
        _ => false,
    }
}

/// The registry action (and the one fixed parameter that tells variants apart) a default-key
/// command runs, so the palette can show the key beside the action. Commands without a palette
/// action of their own are left out.
fn command_action(
    command: Command,
) -> Option<(&'static str, Option<(&'static str, &'static str)>)> {
    use Command::*;
    Some(match command {
        NewTab => ("tab.create", None),
        NewWorkspace => ("workspace.create", None),
        NewAgentTask => ("agent.start", None),
        SplitRight => ("pane.split", Some(("dir", "right"))),
        SplitDown => ("pane.split", Some(("dir", "down"))),
        ClosePane => ("pane.close", None),
        PopOutPane => ("pane.float_toggle", None),
        JumpToAttention => ("attention.jump", None),
        FontLarger => ("font.adjust", None),
        FontSmaller => ("font.adjust", Some(("step", "out"))),
        FontReset => ("font.adjust", Some(("step", "reset"))),
        NextTab => ("tab.navigate", Some(("direction", "next"))),
        PreviousTab => ("tab.navigate", Some(("direction", "previous"))),
        NextPane => ("pane.cycle", Some(("direction", "next"))),
        PreviousPane => ("pane.cycle", Some(("direction", "previous"))),
        Find => ("session.find", None),
        Undo => ("edit.undo", None),
        Redo => ("edit.redo", None),
        ReopenClosed => ("closed.reopen_last", None),
        ZoomPane => ("pane.zoom_toggle", None),
        ArrangePanes => ("keys.mode", Some(("mode", "pane"))),
        FocusPane(direction) => ("pane.focus_directional", Some(("direction", direction))),
        PreviousPrompt => ("session.prompt_jump", Some(("direction", "previous"))),
        NextPrompt => ("session.prompt_jump", Some(("direction", "next"))),
        ToggleBroadcast => ("tab.broadcast", None),
        ChooseLayout => ("layout.choose", None),
        MovePane => ("pane.move", None),
        RunWorkflow => ("workflow.list", None),
        ToggleConnections => ("connections.show", Some(("view", "quick"))),
        OpenConnections => ("connections.show", Some(("view", "manage"))),
        _ => return None,
    })
}

/// The default chord of `action` (with `variant`: a split's `dir`, or the `view` of
/// `connections.show`), found by asking [`command`] itself, so
/// the table above stays the only source. Fewest modifiers first.
pub(crate) fn default_chord(mac: bool, action: &str, variant: Option<&str>) -> Option<(Mods, Key)> {
    type Entry = (&'static str, Option<&'static str>, Mods, Key);
    static TABLES: [std::sync::OnceLock<Vec<Entry>>; 2] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    // The table of default keys is fixed code, so every chord is found once per platform; a
    // user's own bindings come from Core's live key table, not from here.
    let table = TABLES[usize::from(mac)].get_or_init(|| default_table(mac));
    table
        .iter()
        .find(|(name, fixed, _, _)| *name == action && (fixed.is_none() || *fixed == variant))
        .map(|(_, _, mods, key)| (*mods, *key))
}

/// Window defaults, sorted by modifier count. Alternate chords for a command follow its first.
pub(crate) fn default_commands(mac: bool) -> &'static [(Command, Mods, Key)] {
    type Entry = (Command, Mods, Key);
    static TABLES: [std::sync::OnceLock<Vec<Entry>>; 2] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    TABLES[usize::from(mac)].get_or_init(|| {
        let mut entries = Vec::new();
        for bits in 0u8..16 {
            let mods = Mods {
                ctrl: bits & 1 != 0,
                alt: bits & 2 != 0,
                shift: bits & 4 != 0,
                logo: bits & 8 != 0,
            };
            for key in command_keys() {
                if let Some(command) = command(mac, mods, key) {
                    entries.push((command, mods, key));
                }
            }
        }
        entries.sort_by_key(|(_, m, _)| {
            [m.ctrl, m.alt, m.shift, m.logo]
                .iter()
                .filter(|b| **b)
                .count()
        });
        entries
    })
}

pub(crate) fn chord_of_command(mac: bool, wanted: Command) -> Option<(Mods, Key)> {
    default_commands(mac)
        .iter()
        .find_map(|(command, mods, key)| (*command == wanted).then_some((*mods, *key)))
}

/// The registry action and its fixed parameters that a default-key command stands for, so a
/// chord the person bound to that action can replace the default one in a hint.
pub(crate) fn command_equivalent(
    command: Command,
) -> Option<(&'static str, Option<(&'static str, &'static str)>)> {
    use Command::*;
    match command {
        FontLarger => Some(("font.adjust", Some(("step", "in")))),
        ToggleSidebar => Some(("panel.toggle", Some(("panel", "sidebar")))),
        ToggleChanges => Some(("panel.toggle", Some(("panel", "changes")))),
        ToggleFiles => Some(("panel.toggle", Some(("panel", "files")))),
        Activity => Some(("panel.toggle", Some(("panel", "activity")))),
        other => command_action(other),
    }
}

/// Every default chord with its action, fewest modifiers first.
fn default_table(mac: bool) -> Vec<(&'static str, Option<&'static str>, Mods, Key)> {
    default_commands(mac)
        .iter()
        .filter_map(|(command, mods, key)| {
            let (name, fixed) = command_action(*command)?;
            Some((name, fixed.map(|(_, value)| value), *mods, *key))
        })
        .collect()
}

fn command_keys() -> impl Iterator<Item = Key> {
    ('a'..='z')
        .chain('0'..='9')
        .chain(['=', '-', '[', ']', '\\', ','])
        .map(Key::Char)
        .chain([
            Key::Enter,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::PageUp,
            Key::PageDown,
            Key::Home,
            Key::End,
            Key::F11,
        ])
}

/// A readable name for a platform shortcut even before the action catalogue has loaded.
pub(crate) fn command_title(command: Command) -> String {
    use Command::*;
    match command {
        TabAt(number) => return format!("Go to Tab {number}"),
        WorkspaceSlot(number) => return format!("Go to Workspace {number}"),
        FocusPane(direction) => return format!("Focus Pane {direction}"),
        NewTab => "New Tab",
        NewWorkspace => "New Workspace",
        NextTab => "Next Tab",
        PreviousTab => "Previous Tab",
        SplitRight => "Split Pane Right",
        SplitDown => "Split Pane Below",
        NextPane => "Next Pane",
        PreviousPane => "Previous Pane",
        ClosePane => "Close Pane",
        PopOutPane => "Pop Out Pane",
        JumpToAttention => "Go to What Needs You",
        ToggleInbox => "Notifications",
        ChooseLayout => "Choose Layout…",
        MovePane => "Move Pane\u{2026}",
        RunWorkflow => "Run a Workflow\u{2026}",
        ToggleConnections => "Quick Connect",
        OpenConnections => "Connections",
        CompactSidebar => "Sidebar Rail",
        ToggleSidebar => "Toggle Sidebar",
        ToggleChanges => "Show Changed Files",
        ToggleFiles => "Show Folder",
        ToggleFullscreen => "Toggle Full Screen",
        FontLarger => "Bigger Text",
        FontSmaller => "Smaller Text",
        FontReset => "Actual Text Size",
        Find => "Find",
        Undo => "Undo",
        Redo => "Redo",
        ReopenClosed => "Reopen Last Closed",
        ZoomPane => "Expand or Restore Pane",
        ArrangePanes => "Arrange Panes",
        ToggleBroadcast => "Type in All Panes",
        ScrollLines(n) | ScrollPages(n) if n < 0 => "Scroll Up",
        ScrollLines(_) | ScrollPages(_) => "Scroll Down",
        ScrollTop => "Scroll to Top",
        ScrollBottom => "Scroll to Bottom",
        PreviousPrompt => "Previous Prompt",
        NextPrompt => "Next Prompt",
        Activity => "Background Activity",
        OpenSettings => "Settings",
        NewAgentTask => "New Agent Task",
    }
    .to_owned()
}

/// A chord as separate labels for key caps: `["⌘", "⇧", "D"]` on macOS, `["Ctrl", "Shift", "D"]`
/// elsewhere.
pub(crate) fn chord_labels(mac: bool, mods: Mods, key: Key) -> Vec<String> {
    let mut out = Vec::new();
    let modifiers = [
        (mods.logo, "\u{2318}", "Super"),
        (mods.ctrl, "\u{2303}", "Ctrl"),
        (mods.alt, "\u{2325}", "Alt"),
        (mods.shift, "\u{21e7}", "Shift"),
    ];
    for (on, mac_label, label) in modifiers {
        if on {
            out.push((if mac { mac_label } else { label }).to_owned());
        }
    }
    out.push(match key {
        Key::Char(c) => c.to_ascii_uppercase().to_string(),
        Key::PageUp => "PgUp".into(),
        Key::PageDown => "PgDn".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::Enter => (if mac { "↵" } else { "Enter" }).into(),
        Key::Left => "←".into(),
        Key::Right => "→".into(),
        Key::Up => "\u{2191}".into(),
        Key::Down => "\u{2193}".into(),
        Key::F11 => "F11".into(),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;

    const NONE: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
        logo: false,
    };
    const CMD: Mods = Mods { logo: true, ..NONE };
    const CMD_SHIFT: Mods = Mods {
        logo: true,
        shift: true,
        ..NONE
    };
    const CMD_ALT: Mods = Mods {
        logo: true,
        alt: true,
        ..NONE
    };
    const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        ..NONE
    };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const SHIFT: Mods = Mods {
        shift: true,
        ..NONE
    };
    const CTRL_ALT: Mods = Mods {
        ctrl: true,
        alt: true,
        ..NONE
    };
    const CTRL_CMD: Mods = Mods {
        ctrl: true,
        logo: true,
        ..NONE
    };
    fn c(ch: char) -> Key {
        Key::Char(ch)
    }

    #[test]
    fn p08_macos_defaults_and_labels() {
        for (action, variant, labels) in [
            ("edit.undo", None, &["⌘", "Z"][..]),
            ("edit.redo", None, &["⌘", "⇧", "Z"]),
            ("pane.zoom_toggle", None, &["⌘", "⇧", "↵"]),
            ("pane.focus_directional", Some("up"), &["⌘", "⌥", "↑"]),
            ("pane.focus_directional", Some("down"), &["⌘", "⌥", "↓"]),
            ("session.prompt_jump", Some("previous"), &["⌘", "⇧", "↑"]),
            ("session.prompt_jump", Some("next"), &["⌘", "⇧", "↓"]),
            ("attention.jump", None, &["⌘", "J"]),
            ("tab.broadcast", None, &["⌘", "⌥", "I"]),
            ("closed.reopen_last", None, &["⌘", "⇧", "T"]),
        ] {
            let (mods, key) = default_chord(true, action, variant).expect(action);
            assert_eq!(
                chord_labels(true, mods, key),
                labels,
                "{action} {variant:?}"
            );
        }
        for (mods, key) in [(CMD, 'z'), (CMD, 'p'), (CMD_SHIFT, 'l')] {
            assert_eq!(
                window::window_chord(true, mods, window::Press::Text(&key.to_string())),
                None
            );
            assert_eq!(
                window::pane_chord(true, mods, window::Press::Text(&key.to_string())),
                None
            );
        }
        assert_eq!(command(true, CMD, c('p')), None);
        assert_eq!(command(true, CMD_SHIFT, c('r')), Some(RunWorkflow));
        assert_eq!(
            window::pane_chord(true, CMD, window::Press::Text("i"))
                .unwrap()
                .action,
            window::PaneAction::Palette("pane.move")
        );
        assert_eq!(
            window::window_chord(true, CMD, window::Press::Text("r")),
            Some(window::WindowChord::RotateSplit)
        );
    }

    #[test]
    fn p08c_reopen_waits_for_the_keymap_on_both_platforms() {
        let (mods, key) = chord_of_command(true, ReopenClosed).unwrap();
        assert!(waits_for_keymap(true, mods, key));
        let (mods, key) = chord_of_command(false, ReopenClosed).unwrap();
        assert!(waits_for_keymap(false, mods, key));
        let (mods, key) = released_reopen_key(true).unwrap();
        assert!(waits_for_keymap(true, mods, key));
        assert!(!waits_for_keymap(false, CTRL_SHIFT, Key::Enter));
    }

    #[test]
    fn only_shortcuts_reassigned_since_1_0_0_wait_for_the_keymap() {
        let linux_alt = Mods {
            alt: true,
            ..CTRL_SHIFT
        };
        let changed_mac = [
            (CMD_SHIFT, c('l')),
            (CMD, c('z')),
            (CMD_SHIFT, c('z')),
            (CMD_SHIFT, c('t')),
            (CMD_SHIFT, Key::Enter),
            (CMD_SHIFT, Key::Up),
            (CMD_SHIFT, Key::Down),
            (CMD_ALT, Key::Up),
            (CMD_ALT, Key::Down),
        ];
        let changed_linux = [
            (linux_alt, c('l')),
            (CTRL_SHIFT, c('z')),
            (linux_alt, c('z')),
            (linux_alt, c('t')),
            (linux_alt, c('i')),
            (linux_alt, Key::Up),
            (linux_alt, Key::Down),
            (linux_alt, Key::PageUp),
            (linux_alt, Key::PageDown),
        ];
        for (mac, changed) in [(true, changed_mac), (false, changed_linux)] {
            for &(command, mods, key) in default_commands(mac) {
                assert_eq!(
                    waits_for_keymap(mac, mods, key),
                    changed.contains(&(mods, key)),
                    "mac={mac}: {command:?} {mods:?} {key:?}"
                );
            }
        }
    }

    #[test]
    fn p08_linux_defaults_preserve_unmodified_terminal_chords() {
        let alt_leader = Mods {
            alt: true,
            ..CTRL_SHIFT
        };
        assert_eq!(command(false, CTRL_SHIFT, Key::Enter), None);
        assert_eq!(default_chord(false, "pane.zoom_toggle", None), None);
        for (action, variant, mods, key) in [
            ("edit.undo", None, CTRL_SHIFT, c('z')),
            ("edit.redo", None, alt_leader, c('z')),
            ("pane.focus_directional", Some("up"), alt_leader, Key::Up),
            (
                "pane.focus_directional",
                Some("down"),
                alt_leader,
                Key::Down,
            ),
            (
                "session.prompt_jump",
                Some("previous"),
                alt_leader,
                Key::PageUp,
            ),
            (
                "session.prompt_jump",
                Some("next"),
                alt_leader,
                Key::PageDown,
            ),
            ("attention.jump", None, CTRL_SHIFT, c('j')),
            ("tab.broadcast", None, alt_leader, c('i')),
            ("closed.reopen_last", None, alt_leader, c('t')),
        ] {
            assert_eq!(default_chord(false, action, variant), Some((mods, key)));
        }
        assert_eq!(
            window::pane_chord(false, CTRL_SHIFT, window::Press::Text("y"))
                .unwrap()
                .action,
            window::PaneAction::CopyMode
        );
        for key in [c('z'), c('y'), c('i'), Key::Up, Key::Down] {
            assert_eq!(command(false, CTRL, key), None, "{key:?}");
        }
    }

    #[test]
    fn macos_table_matches_the_documented_keys() {
        let mac = |m, k| command(true, m, k);
        assert_eq!(mac(CMD, c('t')), Some(NewTab));
        assert_eq!(mac(CMD_SHIFT, c('n')), Some(NewWorkspace));
        assert_eq!(mac(CMD_ALT, c('n')), Some(NewAgentTask));
        assert_eq!(mac(CMD, c('1')), Some(TabAt(1)));
        assert_eq!(mac(CMD, c('9')), Some(TabAt(9)));
        assert_eq!(mac(CMD, c('0')), Some(FontReset));
        assert_eq!(mac(CMD_SHIFT, c(']')), Some(NextTab));
        assert_eq!(mac(CMD_SHIFT, c('[')), Some(PreviousTab));
        assert_eq!(mac(CMD, c(']')), Some(NextPane));
        assert_eq!(mac(CMD, c('[')), Some(PreviousPane));
        assert_eq!(mac(CMD, c('d')), Some(SplitRight));
        assert_eq!(mac(CMD_SHIFT, c('d')), Some(SplitDown));
        assert_eq!(mac(CMD, c('w')), Some(ClosePane));
        assert_eq!(mac(CMD, c('j')), Some(JumpToAttention));
        assert_eq!(mac(CMD_SHIFT, c('b')), Some(ToggleInbox));
        assert_eq!(mac(CMD_SHIFT, c('k')), Some(ToggleConnections));
        assert_eq!(mac(CMD_SHIFT, c('l')), Some(ChooseLayout));
        assert_eq!(mac(CMD, c('\\')), Some(CompactSidebar));
        assert_eq!(mac(CMD_ALT, c('\\')), Some(ToggleSidebar));
        assert_eq!(mac(CMD_SHIFT, c('g')), Some(ToggleChanges));
        assert_eq!(mac(CMD_SHIFT, c('o')), Some(ToggleFiles));
        assert_eq!(mac(CTRL_CMD, c('f')), Some(ToggleFullscreen));
        assert_eq!(mac(CMD, c('=')), Some(FontLarger));
        assert_eq!(mac(CMD_SHIFT, c('=')), Some(FontLarger));
        assert_eq!(mac(CMD, c('-')), Some(FontSmaller));
        assert_eq!(mac(CMD, c('f')), Some(Find));
        assert_eq!(mac(CMD_SHIFT, c('t')), Some(ReopenClosed));
        assert_eq!(mac(CMD_ALT, c('i')), Some(ToggleBroadcast));
        assert_eq!(mac(CMD, Key::Up), Some(ScrollLines(-1)));
        assert_eq!(mac(CMD, Key::Down), Some(ScrollLines(1)));
        assert_eq!(mac(CMD_ALT, Key::Up), Some(FocusPane("up")));
        assert_eq!(mac(CMD_ALT, Key::Down), Some(FocusPane("down")));
        assert_eq!(mac(CMD_SHIFT, Key::Up), Some(PreviousPrompt));
        assert_eq!(mac(CMD_SHIFT, Key::Down), Some(NextPrompt));
        assert_eq!(mac(CMD_ALT, c('3')), Some(WorkspaceSlot(3)));
        assert_eq!(mac(CMD_ALT, c('0')), Some(Activity));
    }

    /// The menu bar gets a key press before the window does. `scripts/test-macos-app.py` checks
    /// that the running app's menus hold these chords and no others (#373).
    #[test]
    fn the_chords_macos_adds_to_the_menus_take_no_other_command() {
        // View > Enter Full Screen, which does the same.
        assert_eq!(command(true, CTRL_CMD, c('f')), Some(ToggleFullscreen));
        // Edit > Emoji & Symbols.
        assert_eq!(command(true, CTRL_CMD, c(' ')), None);
    }

    #[test]
    fn command_comma_opens_settings_and_never_switches_tabs() {
        // Command+, (Ctrl+, elsewhere) is Settings, as everywhere on the platform; it used to
        // fall through to the leader keys, where comma moved to the previous workspace.
        assert_eq!(command(true, CMD, c(',')), Some(OpenSettings));
        assert_eq!(command(false, CTRL, c(',')), Some(OpenSettings));
        assert_eq!(chord_of_command(true, OpenSettings), Some((CMD, c(','))));
        assert_eq!(chord_of_command(false, OpenSettings), Some((CTRL, c(','))));
        for mac in [true, false] {
            assert!(!matches!(
                command(mac, if mac { CMD } else { CTRL }, c(',')),
                Some(PreviousTab | NextTab | PreviousPane | NextPane)
            ));
        }
    }

    #[test]
    fn other_platform_table_matches_the_documented_keys() {
        let other = |m, k| command(false, m, k);
        assert_eq!(other(CTRL_SHIFT, c('t')), Some(NewTab));
        assert_eq!(other(CTRL_SHIFT, c('n')), Some(NewWorkspace));
        assert_eq!(
            other(CTRL_ALT, c('n')),
            None,
            "no default for New Agent Task"
        );
        assert_eq!(other(CTRL_SHIFT, c('4')), Some(TabAt(4)));
        assert_eq!(other(CTRL, Key::PageDown), Some(NextTab));
        assert_eq!(other(CTRL, Key::PageUp), Some(PreviousTab));
        assert_eq!(other(CTRL_SHIFT, c(']')), Some(NextPane));
        assert_eq!(other(CTRL_SHIFT, c('[')), Some(PreviousPane));
        assert_eq!(other(CTRL_SHIFT, c('d')), Some(SplitRight));
        assert_eq!(other(CTRL_SHIFT, c('e')), Some(SplitDown));
        assert_eq!(other(CTRL_SHIFT, c('w')), Some(ClosePane));
        assert_eq!(other(CTRL_SHIFT, c('j')), Some(JumpToAttention));
        assert_eq!(other(CTRL_SHIFT, c('b')), Some(ToggleInbox));
        assert_eq!(other(CTRL_SHIFT, c('k')), Some(ToggleConnections));
        assert_eq!(other(CTRL_SHIFT, c('l')), None);
        assert_eq!(
            other(
                Mods {
                    alt: true,
                    ..CTRL_SHIFT
                },
                c('l')
            ),
            Some(ChooseLayout)
        );
        assert_eq!(other(CTRL_SHIFT, c('z')), Some(Undo));
        assert_eq!(other(CTRL_SHIFT, c('f')), Some(Find));
        assert_eq!(other(CTRL_SHIFT, c('g')), Some(ToggleChanges));
        assert_eq!(other(CTRL_SHIFT, c('o')), Some(ToggleFiles));
        assert_eq!(other(CTRL_SHIFT, c('=')), Some(FontLarger));
        assert_eq!(other(CTRL_SHIFT, c('-')), Some(FontSmaller));
        assert_eq!(other(CTRL_SHIFT, c('0')), Some(FontReset));
        assert_eq!(other(NONE, Key::F11), Some(ToggleFullscreen));
        assert_eq!(other(CTRL_SHIFT, Key::Up), Some(ScrollLines(-1)));
        assert_eq!(
            other(
                Mods {
                    shift: true,
                    ..CTRL_ALT
                },
                Key::Up
            ),
            Some(FocusPane("up"))
        );
        assert_eq!(other(CTRL_ALT, c('2')), Some(WorkspaceSlot(2)));
        // Ctrl+Shift+I opens the move picker; Alt distinguishes broadcasting.
        assert_eq!(other(CTRL_SHIFT, c('i')), Some(MovePane));
        assert_eq!(
            other(
                Mods {
                    shift: true,
                    ..CTRL_ALT
                },
                c('i')
            ),
            Some(ToggleBroadcast)
        );
    }

    #[test]
    fn scrolling_and_f11_are_the_same_on_every_platform() {
        for mac in [true, false] {
            assert_eq!(command(mac, SHIFT, Key::PageUp), Some(ScrollPages(-1)));
            assert_eq!(command(mac, SHIFT, Key::PageDown), Some(ScrollPages(1)));
            assert_eq!(command(mac, SHIFT, Key::Home), Some(ScrollTop));
            assert_eq!(command(mac, SHIFT, Key::End), Some(ScrollBottom));
            assert_eq!(command(mac, NONE, Key::F11), Some(ToggleFullscreen));
            // Plain keys belong to the program.
            assert_eq!(command(mac, NONE, Key::PageUp), None);
            assert_eq!(command(mac, NONE, c('t')), None);
            assert_eq!(command(mac, NONE, Key::Up), None);
        }
    }

    #[test]
    fn near_misses_are_not_commands() {
        assert_eq!(command(true, CTRL, c('t')), None);
        assert_eq!(command(true, CMD_ALT, c('t')), None);
        assert_eq!(command(false, CMD, c('t')), None);
        assert_eq!(command(false, CTRL, c('t')), None);
        assert_eq!(command(true, CMD, c('0')), Some(FontReset));
        assert_eq!(command(true, CMD, Key::Char('x')), None);
    }

    #[test]
    fn shifted_symbols_map_back_to_their_key() {
        assert_eq!(base_char('}'), ']');
        assert_eq!(base_char('{'), '[');
        assert_eq!(base_char('+'), '=');
        assert_eq!(base_char('_'), '-');
        assert_eq!(base_char(')'), '0');
        assert_eq!(base_char('D'), 'd');
        assert_eq!(base_char('|'), '\\');
    }

    #[test]
    fn the_default_chord_of_an_action_comes_from_the_command_table() {
        let labels = |mac, action, dir| {
            default_chord(mac, action, dir).map(|(m, k)| chord_labels(mac, m, k))
        };
        assert_eq!(labels(true, "tab.create", None).unwrap(), ["\u{2318}", "T"]);
        assert_eq!(
            labels(true, "pane.split", Some("down")).unwrap(),
            ["\u{2318}", "\u{21e7}", "D"]
        );
        assert_eq!(
            labels(false, "pane.split", Some("right")).unwrap(),
            ["Ctrl", "Shift", "D"]
        );
        // Fewest modifiers first: Command and = rather than Command, Shift and =.
        assert_eq!(
            labels(true, "font.adjust", None).unwrap(),
            ["\u{2318}", "="]
        );
        assert_eq!(
            labels(true, "pane.zoom_toggle", None).unwrap(),
            ["⌘", "⇧", "↵"]
        );
    }

    #[test]
    fn a_command_finds_its_default_chord_with_fewest_modifiers() {
        let cmd = Mods {
            ctrl: false,
            alt: false,
            shift: false,
            logo: true,
        };
        assert_eq!(
            chord_of_command(true, Command::TabAt(3)),
            Some((cmd, Key::Char('3')))
        );
        let alt_cmd = Mods { alt: true, ..cmd };
        assert_eq!(
            chord_of_command(true, Command::WorkspaceSlot(2)),
            Some((alt_cmd, Key::Char('2')))
        );
        assert_eq!(
            chord_of_command(true, Command::CompactSidebar),
            Some((cmd, Key::Char('\\')))
        );
        let ctrl_shift = Mods {
            ctrl: true,
            alt: false,
            shift: true,
            logo: false,
        };
        assert_eq!(
            chord_of_command(false, Command::NewTab),
            Some((ctrl_shift, Key::Char('t')))
        );
    }
}
