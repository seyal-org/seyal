//! Default keys of the window: which chord means which command, per platform. Pure data so the
//! table is tested without a window; the window turns a [`Command`] into Core actions. Chords a
//! person binds in the `[keys]` config are looked up before this table, so they win.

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
    JumpToAttention,
    ToggleSidebar,
    /// The right panel as the focused pane's changed files, or as its folder.
    ToggleChanges,
    ToggleFiles,
    ToggleFullscreen,
    FontLarger,
    FontSmaller,
    FontReset,
    Find,
    ReopenClosed,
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

/// One default binding: the exact modifiers and key, and the command they run.
pub(crate) type Binding = (Mods, Key, Command);

const fn mods(ctrl: bool, alt: bool, shift: bool, logo: bool) -> Mods {
    Mods {
        ctrl,
        alt,
        shift,
        logo,
    }
}

/// Every default binding of a platform, in one place: [`command`] reads this table and nothing
/// else, so anything that needs to list or label the default keys (the shortcut hints, the menu)
/// reads the same data. `mac` selects the macOS table (Command is the leader); elsewhere
/// Ctrl+Shift is. A chord a person binds in the `[keys]` config is looked up before this table.
pub(crate) fn defaults(mac: bool) -> &'static [Binding] {
    static TABLES: [std::sync::OnceLock<Vec<Binding>>; 2] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    TABLES[usize::from(mac)].get_or_init(|| default_bindings(mac))
}

fn default_bindings(mac: bool) -> Vec<Binding> {
    use Command::*;
    use Key::Char;
    let (plain, shift) = (
        mods(false, false, false, false),
        mods(false, false, true, false),
    );
    // Function keys and shift-scrolling are the same everywhere.
    let mut t: Vec<Binding> = vec![
        (plain, Key::F11, ToggleFullscreen),
        (shift, Key::F11, ToggleFullscreen),
        (shift, Key::PageUp, ScrollPages(-1)),
        (shift, Key::PageDown, ScrollPages(1)),
        (shift, Key::Home, ScrollTop),
        (shift, Key::End, ScrollBottom),
    ];
    let digits = || (1..=9u8).map(|d| (d, char::from(b'0' + d)));
    if mac {
        let (cmd, cmd_shift) = (
            mods(false, false, false, true),
            mods(false, false, true, true),
        );
        let cmd_alt = mods(false, true, false, true);
        t.push((mods(true, false, false, true), Char('f'), ToggleFullscreen));
        t.extend([
            (cmd, Char('t'), NewTab),
            (cmd_shift, Char('t'), ReopenClosed),
            (cmd_shift, Char('n'), NewWorkspace),
            (cmd_shift, Char(']'), NextTab),
            (cmd_shift, Char('['), PreviousTab),
            (cmd, Char(']'), NextPane),
            (cmd, Char('['), PreviousPane),
            (cmd, Char('d'), SplitRight),
            (cmd_shift, Char('d'), SplitDown),
            (cmd, Char('w'), ClosePane),
            (cmd, Char('j'), JumpToAttention),
            (cmd, Char('\\'), ToggleSidebar),
            (cmd_shift, Char('g'), ToggleChanges),
            (cmd_shift, Char('o'), ToggleFiles),
            (cmd, Char('='), FontLarger),
            (cmd_shift, Char('='), FontLarger),
            (cmd, Char('-'), FontSmaller),
            (cmd, Char('0'), FontReset),
            (cmd, Char('f'), Find),
            (cmd, Key::Up, ScrollLines(-1)),
            (cmd, Key::Down, ScrollLines(1)),
            (cmd_alt, Key::Up, PreviousPrompt),
            (cmd_alt, Key::Down, NextPrompt),
            (cmd_alt, Char('i'), ToggleBroadcast),
            (cmd_alt, Char('0'), Activity),
        ]);
        t.extend(digits().map(|(d, c)| (cmd, Char(c), TabAt(d))));
        t.extend(digits().map(|(d, c)| (cmd_alt, Char(c), WorkspaceSlot(d))));
        return t;
    }
    // Other platforms.
    let (ctrl, lead) = (
        mods(true, false, false, false),
        mods(true, false, true, false),
    );
    let (ctrl_alt, ctrl_alt_shift) = (
        mods(true, true, false, false),
        mods(true, true, true, false),
    );
    t.extend([
        (ctrl, Key::PageDown, NextTab),
        (ctrl, Key::PageUp, PreviousTab),
        (lead, Char('t'), NewTab),
        (lead, Char('z'), ReopenClosed),
        (lead, Char('n'), NewWorkspace),
        (lead, Key::PageDown, NextTab),
        (lead, Key::PageUp, PreviousTab),
        (lead, Char(']'), NextPane),
        (lead, Char('['), PreviousPane),
        (lead, Char('d'), SplitRight),
        (lead, Char('e'), SplitDown),
        (lead, Char('w'), ClosePane),
        (lead, Char('j'), JumpToAttention),
        (lead, Char('\\'), ToggleSidebar),
        (lead, Char('g'), ToggleChanges),
        (lead, Char('o'), ToggleFiles),
        (lead, Char('='), FontLarger),
        (lead, Char('-'), FontSmaller),
        (lead, Char('0'), FontReset),
        (lead, Char('f'), Find),
        (lead, Key::Up, ScrollLines(-1)),
        (lead, Key::Down, ScrollLines(1)),
        (ctrl_alt_shift, Key::Up, PreviousPrompt),
        (ctrl_alt_shift, Key::Down, NextPrompt),
        (ctrl_alt, Char('0'), Activity),
    ]);
    t.extend(digits().map(|(d, c)| (lead, Char(c), TabAt(d))));
    t.extend(digits().map(|(d, c)| (ctrl_alt, Char(c), WorkspaceSlot(d))));
    t
}

/// The command a chord runs by default (see [`defaults`]).
pub(crate) fn command(mac: bool, m: Mods, key: Key) -> Option<Command> {
    defaults(mac)
        .iter()
        .find(|(bound, k, _)| *bound == m && *k == key)
        .map(|(_, _, command)| *command)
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
        SplitRight => ("pane.split", Some(("dir", "right"))),
        SplitDown => ("pane.split", Some(("dir", "down"))),
        ClosePane => ("pane.close", None),
        JumpToAttention => ("attention.jump", None),
        FontLarger => ("font.adjust", None),
        Find => ("session.find", None),
        ReopenClosed => ("pane.reopen", None),
        ToggleBroadcast => ("tab.broadcast", None),
        _ => return None,
    })
}

/// The default chord of `action` (with `dir` for a split), found by asking [`command`] itself, so
/// the table above stays the only source. Fewest modifiers first.
pub(crate) fn default_chord(mac: bool, action: &str, dir: Option<&str>) -> Option<(Mods, Key)> {
    type Entry = (&'static str, Option<&'static str>, Mods, Key);
    static TABLES: [std::sync::OnceLock<Vec<Entry>>; 2] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    // The table of default keys is fixed code, so every chord is found once per platform; a
    // user's own bindings come from Core's live key table, not from here.
    let table = TABLES[usize::from(mac)].get_or_init(|| default_table(mac));
    table
        .iter()
        .find(|(name, variant, _, _)| *name == action && (variant.is_none() || *variant == dir))
        .map(|(_, _, mods, key)| (*mods, *key))
}

/// Every default chord with its action, fewest modifiers first.
fn default_table(mac: bool) -> Vec<(&'static str, Option<&'static str>, Mods, Key)> {
    let named = [Key::PageUp, Key::PageDown, Key::Up, Key::Down, Key::F11];
    let keys: Vec<Key> = ('a'..='z')
        .chain('0'..='9')
        .chain(['=', '-', '[', ']', '\\'])
        .map(Key::Char)
        .chain(named)
        .collect();
    let mut combos: Vec<Mods> = (0u8..16)
        .map(|bits| Mods {
            ctrl: bits & 1 != 0,
            alt: bits & 2 != 0,
            shift: bits & 4 != 0,
            logo: bits & 8 != 0,
        })
        .collect();
    combos.sort_by_key(|m| {
        [m.ctrl, m.alt, m.shift, m.logo]
            .iter()
            .filter(|b| **b)
            .count()
    });
    let mut out = Vec::new();
    for mods in combos {
        for key in &keys {
            if let Some((name, fixed)) = command(mac, mods, *key).and_then(command_action) {
                out.push((name, fixed.map(|(_, v)| v), mods, *key));
            }
        }
    }
    out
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
    fn macos_table_matches_the_documented_keys() {
        let mac = |m, k| command(true, m, k);
        assert_eq!(mac(CMD, c('t')), Some(NewTab));
        assert_eq!(mac(CMD_SHIFT, c('n')), Some(NewWorkspace));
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
        assert_eq!(mac(CMD, c('\\')), Some(ToggleSidebar));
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
        assert_eq!(mac(CMD_ALT, Key::Up), Some(PreviousPrompt));
        assert_eq!(mac(CMD_ALT, Key::Down), Some(NextPrompt));
        assert_eq!(mac(CMD_ALT, c('3')), Some(WorkspaceSlot(3)));
        assert_eq!(mac(CMD_ALT, c('0')), Some(Activity));
    }

    #[test]
    fn other_platform_table_matches_the_documented_keys() {
        let other = |m, k| command(false, m, k);
        assert_eq!(other(CTRL_SHIFT, c('t')), Some(NewTab));
        assert_eq!(other(CTRL_SHIFT, c('n')), Some(NewWorkspace));
        assert_eq!(other(CTRL_SHIFT, c('4')), Some(TabAt(4)));
        assert_eq!(other(CTRL, Key::PageDown), Some(NextTab));
        assert_eq!(other(CTRL, Key::PageUp), Some(PreviousTab));
        assert_eq!(other(CTRL_SHIFT, c(']')), Some(NextPane));
        assert_eq!(other(CTRL_SHIFT, c('[')), Some(PreviousPane));
        assert_eq!(other(CTRL_SHIFT, c('d')), Some(SplitRight));
        assert_eq!(other(CTRL_SHIFT, c('e')), Some(SplitDown));
        assert_eq!(other(CTRL_SHIFT, c('w')), Some(ClosePane));
        assert_eq!(other(CTRL_SHIFT, c('j')), Some(JumpToAttention));
        assert_eq!(other(CTRL_SHIFT, c('z')), Some(ReopenClosed));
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
            Some(PreviousPrompt)
        );
        assert_eq!(other(CTRL_ALT, c('2')), Some(WorkspaceSlot(2)));
        // Broadcast has no default key here; it is in the palette.
        assert_eq!(other(CTRL_SHIFT, c('i')), None);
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
        assert!(labels(true, "pane.zoom_toggle", None).is_none());
    }

    #[test]
    fn the_default_table_is_what_command_reads_and_has_no_duplicate_chord() {
        for mac in [true, false] {
            let table = defaults(mac);
            for (i, (m, key, command_)) in table.iter().enumerate() {
                assert_eq!(command(mac, *m, *key), Some(*command_));
                assert!(
                    table[..i].iter().all(|(m2, k2, _)| (m2, k2) != (m, key)),
                    "{mac} {m:?} {key:?} is bound twice"
                );
            }
            // The tab and workspace slots the shortcut hints list are all there.
            for d in 1..=9 {
                assert!(table.iter().any(|b| b.2 == Command::TabAt(d)));
                assert!(table.iter().any(|b| b.2 == Command::WorkspaceSlot(d)));
            }
        }
    }
}
