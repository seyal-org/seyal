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
    /// Rewind the focused pane (`ui.rewind`).
    Rewind,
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
            (false, false, Key::Char('t')) => Some(NewTab),
            (false, true, Key::Char('t')) => Some(ReopenClosed),
            (false, true, Key::Char('n')) => Some(NewWorkspace),
            (false, false, Key::Char(c @ '1'..='9')) => digit(c).map(TabAt),
            (false, true, Key::Char(']')) => Some(NextTab),
            (false, true, Key::Char('[')) => Some(PreviousTab),
            (false, false, Key::Char(']')) => Some(NextPane),
            (false, false, Key::Char('[')) => Some(PreviousPane),
            (false, false, Key::Char('d')) => Some(SplitRight),
            (false, true, Key::Char('d')) => Some(SplitDown),
            (false, false, Key::Char('w')) => Some(ClosePane),
            (false, false, Key::Char('j')) => Some(JumpToAttention),
            (false, false, Key::Char('\\')) => Some(ToggleSidebar),
            (false, true, Key::Char('g')) => Some(ToggleChanges),
            (false, true, Key::Char('o')) => Some(ToggleFiles),
            (false, _, Key::Char('=')) => Some(FontLarger),
            (false, false, Key::Char('-')) => Some(FontSmaller),
            (false, false, Key::Char('0')) => Some(FontReset),
            (false, false, Key::Char('f')) => Some(Find),
            (false, false, Key::Up) => Some(ScrollLines(-1)),
            (false, false, Key::Down) => Some(ScrollLines(1)),
            (true, false, Key::Up) => Some(PreviousPrompt),
            (true, false, Key::Down) => Some(NextPrompt),
            (true, false, Key::Char('i')) => Some(ToggleBroadcast),
            (false, true, Key::Char('r')) => Some(Rewind),
            (true, false, Key::Char('0')) => Some(Activity),
            (true, false, Key::Char(c @ '1'..='9')) => digit(c).map(WorkspaceSlot),
            _ => None,
        };
    }
    // Other platforms.
    if mods.ctrl && !mods.alt && !mods.logo {
        if !mods.shift {
            return match key {
                Key::PageDown => Some(NextTab),
                Key::PageUp => Some(PreviousTab),
                _ => None,
            };
        }
        return match key {
            Key::Char('t') => Some(NewTab),
            Key::Char('z') => Some(ReopenClosed),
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
            Key::Char('\\') => Some(ToggleSidebar),
            Key::Char('g') => Some(ToggleChanges),
            Key::Char('o') => Some(ToggleFiles),
            Key::Char('=') => Some(FontLarger),
            Key::Char('-') => Some(FontSmaller),
            Key::Char('0') => Some(FontReset),
            Key::Char('f') => Some(Find),
            Key::Up => Some(ScrollLines(-1)),
            Key::Down => Some(ScrollLines(1)),
            _ => None,
        };
    }
    if mods.ctrl && mods.alt && !mods.logo {
        return match (mods.shift, key) {
            (true, Key::Up) => Some(PreviousPrompt),
            (true, Key::Down) => Some(NextPrompt),
            (false, Key::Char('0')) => Some(Activity),
            (false, Key::Char('r')) => Some(Rewind),
            (false, Key::Char(c @ '1'..='9')) => digit(c).map(WorkspaceSlot),
            _ => None,
        };
    }
    None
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
}
