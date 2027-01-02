//! The window's chords that are not in [`super::command`]: the leader and palette-leader chords,
//! clipboard chords, window mode, copy mode, the Sessions list and the hints list. Pure data, so
//! the table is tested without a window; the window turns each answer into Core actions.
//!
//! Text entry and list navigation (arrows, Enter, Escape, Backspace in a list) are not shortcuts
//! and stay with the surface that owns them.

use super::Mods;

/// Whether this build's default table is the macOS one.
pub(crate) const MAC: bool = cfg!(target_os = "macos");

/// Common system-wide chords macOS handles before the application. See docs/term-keys.md.
pub(crate) const SYSTEM_KEYS: &[&str] = &[
    "cmd+tab",
    "shift+cmd+tab",
    "alt+cmd+escape",
    "cmd+space",
    "ctrl+cmd+f",
    "ctrl+cmd+space",
];
pub(crate) fn system_takes(mac: bool, chord: &str) -> bool {
    if !mac {
        return false;
    }
    let parts: Vec<_> = chord.split('+').collect();
    SYSTEM_KEYS.iter().any(|candidate| {
        candidate.split('+').count() == parts.len()
            && candidate.split('+').all(|part| parts.contains(&part))
    })
}

/// A named key the window's chords use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    Tab,
    Backspace,
    Escape,
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    /// Any other named key: no window chord uses it.
    Other,
}

/// A pressed key as the window chords read it: the text it makes, or a named key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press<'a> {
    Text(&'a str),
    Named(Named),
}

/// The leader: Command without Shift on macOS, Ctrl+Shift elsewhere. Other modifiers are ignored.
pub(crate) fn leader(mac: bool, mods: Mods) -> bool {
    if mac {
        mods.logo && !mods.shift
    } else {
        mods.ctrl && mods.shift
    }
}

/// The window handles Quit before the terminal or a personal binding.
pub(crate) fn quit(mac: bool, mods: Mods, base: Option<super::Key>) -> bool {
    mac && mods.logo && !mods.shift && base == Some(super::Key::Char('q'))
}

/// The leader of the palette and its siblings: Command+Shift on macOS, Ctrl+Shift elsewhere.
pub(crate) fn palette_leader(mac: bool, mods: Mods) -> bool {
    if mac {
        mods.logo && mods.shift
    } else {
        leader(mac, mods)
    }
}

/// What a window-wide leader chord does, ahead of every list and mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowChord {
    Palette,
    Sessions,
    Attention,
    Hints,
    RotateSplit,
    /// Closes the newest pop-up; only when one is up and nothing else is open.
    DismissPopup,
}

const PALETTE_KEY: &str = "p";

pub(crate) fn palette_shortcut(mac: bool) -> String {
    let leader = if mac { "cmd+shift" } else { "ctrl+shift" };
    format!("{leader}+{PALETTE_KEY}")
}

pub(crate) fn window_chord(mac: bool, mods: Mods, press: Press) -> Option<WindowChord> {
    let letter = |l: &str| matches!(press, Press::Text(t) if t.eq_ignore_ascii_case(l));
    if palette_leader(mac, mods) {
        if letter(PALETTE_KEY) {
            return Some(WindowChord::Palette);
        }
        if letter("s") {
            return Some(WindowChord::Sessions);
        }
        if letter("a") {
            return Some(WindowChord::Attention);
        }
        if press == Press::Named(Named::Backspace) {
            return Some(WindowChord::DismissPopup);
        }
        if letter("h") {
            return Some(WindowChord::Hints);
        }
    }
    if leader(mac, mods) && letter("r") {
        return Some(WindowChord::RotateSplit);
    }
    None
}

/// Display the native menu shortcuts that dispatch through the window's other key tables.
#[cfg(target_os = "macos")]
pub(crate) fn native_menu_key(
    action: &crate::app::menu_model::MenuAction,
) -> Option<(Mods, super::Key)> {
    use crate::app::menu_model::MenuAction;
    let mut mods = Mods {
        logo: true,
        ctrl: false,
        alt: false,
        shift: false,
    };
    let key = match action {
        MenuAction::Palette => {
            mods.shift = true;
            ('a'..='z').find(|letter| {
                window_chord(true, mods, Press::Text(&letter.to_string()))
                    == Some(WindowChord::Palette)
            })?
        }
        MenuAction::Copy | MenuAction::Paste => {
            let target = if *action == MenuAction::Copy {
                Clip::Copy
            } else {
                Clip::Paste
            };
            ('a'..='z').find(|letter| {
                clipboard(true, mods, Press::Text(&letter.to_string())) == Some(target)
            })?
        }
        MenuAction::Quit => 'q',
        _ => return None,
    };
    Some((mods, super::Key::Char(key)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineHistory {
    Undo,
    Redo,
}

/// The history chords of an active text field.
pub(crate) fn line_history(mac: bool, mods: Mods, text: &str) -> Option<LineHistory> {
    let primary = if mac {
        mods.logo
    } else {
        mods.ctrl || mods.logo
    };
    if !primary || mods.alt {
        return None;
    }
    if text.eq_ignore_ascii_case("z") {
        return Some(if mods.shift {
            LineHistory::Redo
        } else {
            LineHistory::Undo
        });
    }
    (!mac && text.eq_ignore_ascii_case("y")).then_some(LineHistory::Redo)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Clip {
    Copy,
    Paste,
}

/// Copy and paste: Command (any Shift) on macOS, Ctrl+Shift elsewhere, with the letter C or V.
pub(crate) fn clipboard(mac: bool, mods: Mods, press: Press) -> Option<Clip> {
    let held = if mac {
        mods.logo
    } else {
        mods.ctrl && mods.shift
    };
    match press {
        Press::Text(t) if held && t.eq_ignore_ascii_case("c") => Some(Clip::Copy),
        Press::Text(t) if held && t.eq_ignore_ascii_case("v") => Some(Clip::Paste),
        _ => None,
    }
}

/// Copying a command's output (`Output`, only when no text is selected: with a selection the
/// key copies the selection as it always did) or the command and its output (`Both`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandCopy {
    Output,
    Both,
}

/// Shift+Cmd+C and Option+Shift+Cmd+C on macOS; Ctrl+Shift+C and Ctrl+Alt+Shift+C elsewhere.
pub(crate) fn command_copy(mac: bool, mods: Mods, press: Press) -> Option<CommandCopy> {
    let held = if mac {
        mods.logo && mods.shift && !mods.ctrl
    } else {
        mods.ctrl && mods.shift && !mods.logo
    };
    match press {
        Press::Text(t) if held && t.eq_ignore_ascii_case("c") => Some(if mods.alt {
            CommandCopy::Both
        } else {
            CommandCopy::Output
        }),
        _ => None,
    }
}

/// Escape cancels a review drag, or a started `[keys]` sequence.
pub(crate) fn cancels(press: Press) -> bool {
    press == Press::Named(Named::Escape)
}

/// Y answers the paste prompt with yes, whatever modifiers are held.
pub(crate) fn accepts_paste(press: Press) -> bool {
    matches!(press, Press::Text(t) if t.eq_ignore_ascii_case("y"))
}

/// In Settings a character with Command, or with Ctrl and no Alt, is a shortcut (close, paste)
/// and not text.
pub(crate) fn settings_chord(mods: Mods, press: Press) -> bool {
    (mods.logo || (mods.ctrl && !mods.alt)) && matches!(press, Press::Text(_))
}

/// A panel with the focus takes keys only when neither Command nor Ctrl is held.
pub(crate) fn panel_gets_keys(mods: Mods) -> bool {
    !mods.logo && !mods.ctrl
}

/// In the Sessions list Command, or the leader, turns a letter or digit into a shortcut.
pub(crate) fn session_modifier(mac: bool, mods: Mods) -> bool {
    mods.logo || leader(mac, mods)
}

/// What a leader chord does to the focused pane, tab or workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneAction {
    WindowMode,
    /// `pane.split` with this direction.
    Split(&'static str),
    ClosePane,
    NewTab,
    /// Steps the tab by this much (through the workspace's tab order).
    StepTab(i32),
    /// Steps the workspace by this much.
    StepWorkspace(i32),
    NewWorkspace,
    Balance,
    RotateSplit,
    Reopen,
    Activity,
    PaneSearch,
    Keymap,
    /// Opens the palette on this action.
    Palette(&'static str),
    CloseOthers,
    Terminate,
    Focus(&'static str),
    CopyMode,
    WorkspaceSlot(u8),
    /// `tab.navigate` with this direction.
    NavigateTab(&'static str),
    /// Taken by the window and does nothing.
    Swallow,
}

/// A leader chord's action, and whether the chord is consumed. An unconsumed chord has done its
/// action and dispatch goes on with the original modifiers: to the program's key encoding, or, on
/// macOS, to the rule that keeps Command chords from the program (so `Cmd+/` opens Search and
/// is then dropped there, never sent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaneChord {
    pub action: PaneAction,
    pub consumed: bool,
}

/// Command+Left and Command+Right belong to the program (start or end of line).
/// Command+Option+Left or Right move pane focus.
pub(crate) fn edits_line(mac: bool, mods: Mods, press: Press) -> bool {
    mac && mods.logo && !mods.alt && matches!(press, Press::Named(Named::Left | Named::Right))
}

/// Whether the window owns a Command chord on macOS; only the line-editing keys go on.
pub(crate) fn command_is_the_window_s(mac: bool, mods: Mods, press: Press) -> bool {
    mac && mods.logo
        && !matches!(
            press,
            Press::Named(Named::Left | Named::Right | Named::Backspace)
        )
}

pub(crate) fn pane_chord(mac: bool, mods: Mods, press: Press) -> Option<PaneChord> {
    use PaneAction::*;
    if !leader(mac, mods) {
        return None;
    }
    let done = |action| {
        Some(PaneChord {
            action,
            consumed: true,
        })
    };
    let open = |action| {
        Some(PaneChord {
            action,
            consumed: false,
        })
    };
    match press {
        Press::Named(Named::Tab) => done(WindowMode),
        Press::Named(Named::Left | Named::Right | Named::Up | Named::Down)
            if !edits_line(mac, mods, press) =>
        {
            done(Focus(match press {
                Press::Named(Named::Left) => "left",
                Press::Named(Named::Right) => "right",
                Press::Named(Named::Up) => "up",
                _ => "down",
            }))
        }
        Press::Named(Named::PageUp) => done(NavigateTab("previous")),
        Press::Named(Named::PageDown) => done(NavigateTab("next")),
        Press::Named(Named::Home) => done(StepWorkspace(-1)),
        Press::Named(Named::End) => done(StepWorkspace(1)),
        Press::Text(text) => {
            let lower = text.to_lowercase();
            let action = match lower.as_str() {
                "d" => Split("right"),
                "s" => Split("down"),
                "w" => ClosePane,
                "t" => NewTab,
                "[" | "{" => StepTab(-1),
                "]" | "}" => StepTab(1),
                "," => StepWorkspace(-1),
                "." => StepWorkspace(1),
                "n" => NewWorkspace,
                "b" => Balance,
                "r" => RotateSplit,
                "p" if !mac => Reopen,
                "0" => return open(Activity),
                "/" => return open(PaneSearch),
                "?" => return open(Keymap),
                "m" => Palette("layout.master_stack"),
                "c" => Palette("layout.columns"),
                "x" => Palette("pane.swap"),
                "v" => Palette("pane.multifocus"),
                "=" => Palette("pane.resize"),
                "+" => Palette("pane.resize_percent"),
                "q" => Palette("pane.reorder"),
                "i" => Palette("pane.move"),
                "a" => Palette("tab.reorder"),
                "u" => CloseOthers,
                "e" => Terminate,
                "h" => Focus("left"),
                "j" => Focus("down"),
                "k" => Focus("up"),
                "l" => Focus("right"),
                "y" => CopyMode,
                "f" | "g" | "o" => Swallow,
                slot if slot.len() == 1 && slot.chars().all(|ch| ('1'..='9').contains(&ch)) => {
                    WorkspaceSlot(slot.parse().ok()?)
                }
                _ => return None,
            };
            done(action)
        }
        _ => None,
    }
}

/// What a key does in the Sessions list, besides typing into its filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionChord {
    NewTab,
    /// 1-based position in the list.
    Tab(usize),
}

pub(crate) fn session_chord(mac: bool, mods: Mods, text: &str) -> Option<SessionChord> {
    if !session_modifier(mac, mods) {
        return None;
    }
    if text.eq_ignore_ascii_case("n") || text.eq_ignore_ascii_case("t") {
        return Some(SessionChord::NewTab);
    }
    text.parse::<usize>()
        .ok()
        .filter(|index| (1..=9).contains(index))
        .map(SessionChord::Tab)
}

/// What a key does in window mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowModeKey {
    Exit,
    Focus(&'static str),
    Split(&'static str),
    Zoom,
}

/// Next keys, grouped as they appear in the Arrange Panes hint.
pub(crate) const ARRANGE_GROUPS: &[(&str, &[(&str, WindowModeKey)])] = &[
    (
        "Go to another pane",
        &[
            ("H", WindowModeKey::Focus("left")),
            ("J", WindowModeKey::Focus("down")),
            ("K", WindowModeKey::Focus("up")),
            ("L", WindowModeKey::Focus("right")),
        ],
    ),
    (
        "Split right or below",
        &[
            ("D", WindowModeKey::Split("right")),
            ("S", WindowModeKey::Split("down")),
        ],
    ),
    ("Expand or restore", &[("Z", WindowModeKey::Zoom)]),
    (
        "Done",
        &[("Esc", WindowModeKey::Exit), ("Tab", WindowModeKey::Exit)],
    ),
];

pub(crate) fn window_mode_key(press: Press) -> Option<WindowModeKey> {
    let name = match press {
        Press::Named(Named::Escape) => "Esc",
        Press::Named(Named::Tab) => "Tab",
        Press::Text(text) if text.len() == 1 => text,
        _ => return None,
    };
    ARRANGE_GROUPS
        .iter()
        .flat_map(|(_, group)| *group)
        .find_map(|(key, action)| name.eq_ignore_ascii_case(key).then_some(*action))
}

/// What a key does in copy mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyModeKey {
    Move(&'static str),
    /// Starts a selection of this kind (`rect` with Ctrl, else `line` with Shift, else `char`).
    Select(&'static str),
    Yank,
    Cancel,
}

pub(crate) fn copy_mode_key(mods: Mods, press: Press) -> Option<CopyModeKey> {
    let motion = match press {
        Press::Named(Named::Left) => Some("left"),
        Press::Named(Named::Right) => Some("right"),
        Press::Named(Named::Up) => Some("up"),
        Press::Named(Named::Down) => Some("down"),
        Press::Named(Named::Home) => Some("line_start"),
        Press::Named(Named::End) => Some("line_end"),
        Press::Named(Named::PageUp) => Some("page_up"),
        Press::Named(Named::PageDown) => Some("page_down"),
        Press::Text(text) => match text.to_lowercase().as_str() {
            "h" => Some("left"),
            "j" => Some("down"),
            "k" => Some("up"),
            "l" => Some("right"),
            _ => None,
        },
        Press::Named(_) => None,
    };
    if let Some(motion) = motion {
        return Some(CopyModeKey::Move(motion));
    }
    match press {
        Press::Text(text) => match text.to_lowercase().as_str() {
            "v" => Some(CopyModeKey::Select(if mods.ctrl {
                "rect"
            } else if mods.shift {
                "line"
            } else {
                "char"
            })),
            "y" => Some(CopyModeKey::Yank),
            _ => None,
        },
        Press::Named(Named::Escape) => Some(CopyModeKey::Cancel),
        Press::Named(_) => None,
    }
}

/// What a key does in the hints list, besides moving and Enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintKey {
    /// Opens the lit hint when it is a link.
    Open,
    /// Copies the hint at this 0-based position.
    Copy(usize),
}

pub(crate) fn hint_key(press: Press) -> Option<HintKey> {
    let Press::Text(text) = press else {
        return None;
    };
    if text.eq_ignore_ascii_case("o") {
        return Some(HintKey::Open);
    }
    if text.len() == 1 && text.as_bytes()[0].is_ascii_digit() && text != "0" {
        return Some(HintKey::Copy(
            text.parse::<usize>().unwrap_or(0).saturating_sub(1),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_mods() -> impl Iterator<Item = Mods> {
        (0u8..16).map(|bits| Mods {
            ctrl: bits & 1 != 0,
            alt: bits & 2 != 0,
            shift: bits & 4 != 0,
            logo: bits & 8 != 0,
        })
    }

    const TEXTS: &str = "abcdefghijklmnopqrstuvwxyzABZ0123456789[]{}\\=+-,./?";

    fn presses() -> Vec<Press<'static>> {
        use Named::*;
        let mut out: Vec<Press> = [
            Tab, Backspace, Escape, Left, Right, Up, Down, PageUp, PageDown, Home, End, Other,
        ]
        .into_iter()
        .map(Press::Named)
        .collect();
        for (i, _) in TEXTS.char_indices() {
            let end = TEXTS[i..].chars().next().map_or(i, |c| i + c.len_utf8());
            out.push(Press::Text(&TEXTS[i..end]));
        }
        out.push(Press::Text("10"));
        out.push(Press::Text(""));
        out
    }

    /// The chords as the window spelled them before they moved here, for every modifier set.
    #[test]
    fn the_leaders_are_the_ones_the_window_used() {
        for mods in every_mods() {
            assert_eq!(leader(true, mods), mods.logo && !mods.shift);
            assert_eq!(leader(false, mods), mods.ctrl && mods.shift);
            assert_eq!(palette_leader(true, mods), mods.logo && mods.shift);
            assert_eq!(palette_leader(false, mods), mods.ctrl && mods.shift);
        }
    }

    #[test]
    fn copy_ignores_shift_on_macos_and_needs_ctrl_shift_elsewhere() {
        for mods in every_mods() {
            for letter in ["c", "C", "v", "V", "x"] {
                let want = |held: bool| match letter.to_ascii_lowercase().as_str() {
                    "c" if held => Some(Clip::Copy),
                    "v" if held => Some(Clip::Paste),
                    _ => None,
                };
                assert_eq!(clipboard(true, mods, Press::Text(letter)), want(mods.logo));
                assert_eq!(
                    clipboard(false, mods, Press::Text(letter)),
                    want(mods.ctrl && mods.shift)
                );
            }
            assert_eq!(clipboard(true, mods, Press::Named(Named::Tab)), None);
        }
    }

    #[test]
    fn command_copy_keys_need_shift_and_the_leader_and_option_means_both() {
        let m = |logo, ctrl, alt, shift| Mods {
            logo,
            ctrl,
            alt,
            shift,
        };
        let c = Press::Text("c");
        assert_eq!(
            command_copy(true, m(true, false, false, true), c),
            Some(CommandCopy::Output)
        );
        assert_eq!(
            command_copy(true, m(true, false, true, true), c),
            Some(CommandCopy::Both)
        );
        assert_eq!(command_copy(true, m(true, false, false, false), c), None);
        assert_eq!(command_copy(true, m(false, true, false, true), c), None);
        assert_eq!(
            command_copy(false, m(false, true, false, true), c),
            Some(CommandCopy::Output)
        );
        assert_eq!(
            command_copy(false, m(false, true, true, true), c),
            Some(CommandCopy::Both)
        );
        assert_eq!(command_copy(false, m(false, true, false, false), c), None);
        assert_eq!(
            command_copy(true, m(true, false, false, true), Press::Text("v")),
            None
        );
    }

    #[test]
    fn the_window_chords_need_their_leader_and_nothing_else() {
        use WindowChord::*;
        for mac in [true, false] {
            for mods in every_mods() {
                for press in presses() {
                    let pl = palette_leader(mac, mods);
                    let l = leader(mac, mods);
                    let lower =
                        |c: &str| matches!(press, Press::Text(t) if t.eq_ignore_ascii_case(c));
                    let want = if pl && lower("p") {
                        Some(Palette)
                    } else if pl && lower("s") {
                        Some(Sessions)
                    } else if pl && lower("a") {
                        Some(Attention)
                    } else if pl && press == Press::Named(Named::Backspace) {
                        Some(DismissPopup)
                    } else if pl && lower("h") {
                        Some(Hints)
                    } else if l && lower("r") {
                        Some(RotateSplit)
                    } else {
                        None
                    };
                    assert_eq!(
                        window_chord(mac, mods, press),
                        want,
                        "{mac} {mods:?} {press:?}"
                    );
                }
            }
        }
    }

    /// The letters the leader block consumed; "0", "/" and "?" act but go on to the program.
    const CONSUMED: &str = "dswftn[]{},.brpmcgxvueyhjkl=+qioa";

    #[test]
    fn the_leader_letters_and_which_of_them_are_consumed() {
        use PaneAction::*;
        let acts = [
            ("d", Split("right")),
            ("s", Split("down")),
            ("w", ClosePane),
            ("t", NewTab),
            ("[", StepTab(-1)),
            ("{", StepTab(-1)),
            ("]", StepTab(1)),
            ("}", StepTab(1)),
            (",", StepWorkspace(-1)),
            (".", StepWorkspace(1)),
            ("n", NewWorkspace),
            ("b", Balance),
            ("r", RotateSplit),
            ("p", Reopen),
            ("0", Activity),
            ("/", PaneSearch),
            ("?", Keymap),
            ("m", Palette("layout.master_stack")),
            ("c", Palette("layout.columns")),
            ("x", Palette("pane.swap")),
            ("v", Palette("pane.multifocus")),
            ("=", Palette("pane.resize")),
            ("+", Palette("pane.resize_percent")),
            ("q", Palette("pane.reorder")),
            ("i", Palette("pane.move")),
            ("a", Palette("tab.reorder")),
            ("u", CloseOthers),
            ("e", Terminate),
            ("h", Focus("left")),
            ("j", Focus("down")),
            ("k", Focus("up")),
            ("l", Focus("right")),
            ("y", CopyMode),
            ("f", Swallow),
            ("g", Swallow),
            ("o", Swallow),
        ];
        for mac in [true, false] {
            for mods in every_mods() {
                let l = leader(mac, mods);
                for (text, action) in acts {
                    for shown in [text.to_owned(), text.to_uppercase()] {
                        let got = pane_chord(mac, mods, Press::Text(&shown));
                        let want = (l && !(mac && text == "p")).then_some(PaneChord {
                            action,
                            consumed: CONSUMED.contains(text),
                        });
                        assert_eq!(got, want, "{mac} {mods:?} {shown}");
                    }
                }
                for slot in '1'..='9' {
                    let text = slot.to_string();
                    let got = pane_chord(mac, mods, Press::Text(&text));
                    let want = l.then_some(PaneChord {
                        action: WorkspaceSlot(slot as u8 - b'0'),
                        consumed: true,
                    });
                    assert_eq!(got, want);
                }
                for text in ["10", "", "-", "\\", "w1", "z"] {
                    assert_eq!(pane_chord(mac, mods, Press::Text(text)), None, "{text}");
                }
            }
        }
    }

    #[test]
    fn the_named_leader_keys_and_the_line_editing_arrows() {
        use PaneAction::*;
        for mac in [true, false] {
            for mods in every_mods() {
                let l = leader(mac, mods);
                let consumed = |action| {
                    Some(PaneChord {
                        action,
                        consumed: true,
                    })
                };
                let named = |n| pane_chord(mac, mods, Press::Named(n));
                assert_eq!(named(Named::Tab), l.then_some(()).and(consumed(WindowMode)));
                assert_eq!(
                    named(Named::PageUp),
                    l.then_some(()).and(consumed(NavigateTab("previous")))
                );
                assert_eq!(
                    named(Named::PageDown),
                    l.then_some(()).and(consumed(NavigateTab("next")))
                );
                assert_eq!(
                    named(Named::Home),
                    l.then_some(()).and(consumed(StepWorkspace(-1)))
                );
                assert_eq!(
                    named(Named::End),
                    l.then_some(()).and(consumed(StepWorkspace(1)))
                );
                assert_eq!(named(Named::Escape), None);
                assert_eq!(named(Named::Backspace), None);
                for (n, dir) in [
                    (Named::Left, "left"),
                    (Named::Right, "right"),
                    (Named::Up, "up"),
                    (Named::Down, "down"),
                ] {
                    let line_edit =
                        mac && mods.logo && !mods.alt && matches!(n, Named::Left | Named::Right);
                    assert_eq!(edits_line(mac, mods, Press::Named(n)), line_edit);
                    let want = (l && !line_edit).then_some(()).and(consumed(Focus(dir)));
                    assert_eq!(named(n), want, "{mac} {mods:?} {n:?}");
                }
            }
        }
    }

    #[test]
    fn on_macos_command_is_the_windows_except_for_line_editing() {
        for mods in every_mods() {
            for press in presses() {
                let keeps = matches!(
                    press,
                    Press::Named(Named::Left | Named::Right | Named::Backspace)
                );
                assert_eq!(
                    command_is_the_window_s(true, mods, press),
                    mods.logo && !keeps
                );
                assert!(!command_is_the_window_s(false, mods, press));
            }
        }
    }

    #[test]
    fn sessions_chords_need_command_or_the_leader() {
        for mac in [true, false] {
            for mods in every_mods() {
                let allowed = mods.logo || leader(mac, mods);
                for (text, want) in [
                    ("n", Some(SessionChord::NewTab)),
                    ("T", Some(SessionChord::NewTab)),
                    ("3", Some(SessionChord::Tab(3))),
                    ("+3", Some(SessionChord::Tab(3))),
                    ("0", None),
                    ("10", None),
                    ("x", None),
                ] {
                    assert_eq!(
                        session_chord(mac, mods, text),
                        if allowed { want } else { None },
                        "{mac} {mods:?} {text}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_cancel_paste_settings_and_panel_gates() {
        for mods in every_mods() {
            assert_eq!(
                settings_chord(mods, Press::Text("w")),
                mods.logo || (mods.ctrl && !mods.alt)
            );
            assert!(!settings_chord(mods, Press::Named(Named::Tab)));
            assert_eq!(panel_gets_keys(mods), !mods.logo && !mods.ctrl);
            for mac in [true, false] {
                assert_eq!(session_modifier(mac, mods), mods.logo || leader(mac, mods));
            }
        }
        assert!(cancels(Press::Named(Named::Escape)));
        assert!(!cancels(Press::Named(Named::Tab)) && !cancels(Press::Text("\u{1b}")));
        assert!(accepts_paste(Press::Text("y")) && accepts_paste(Press::Text("Y")));
        assert!(!accepts_paste(Press::Text("n")) && !accepts_paste(Press::Named(Named::Tab)));
    }

    #[test]
    fn window_mode_copy_mode_and_hint_keys() {
        use WindowModeKey::*;
        assert_eq!(window_mode_key(Press::Named(Named::Escape)), Some(Exit));
        assert_eq!(window_mode_key(Press::Named(Named::Tab)), Some(Exit));
        assert_eq!(window_mode_key(Press::Text("H")), Some(Focus("left")));
        assert_eq!(window_mode_key(Press::Text("s")), Some(Split("down")));
        assert_eq!(window_mode_key(Press::Text("z")), Some(Zoom));
        assert_eq!(window_mode_key(Press::Text("x")), None);
        assert_eq!(window_mode_key(Press::Named(Named::Left)), None);

        let none = Mods {
            ctrl: false,
            alt: false,
            shift: false,
            logo: false,
        };
        let key = |m: Mods, p| copy_mode_key(m, p);
        assert_eq!(
            key(none, Press::Named(Named::Home)),
            Some(CopyModeKey::Move("line_start"))
        );
        assert_eq!(
            key(none, Press::Named(Named::PageDown)),
            Some(CopyModeKey::Move("page_down"))
        );
        assert_eq!(key(none, Press::Text("K")), Some(CopyModeKey::Move("up")));
        assert_eq!(key(none, Press::Text("y")), Some(CopyModeKey::Yank));
        assert_eq!(
            key(none, Press::Named(Named::Escape)),
            Some(CopyModeKey::Cancel)
        );
        assert_eq!(key(none, Press::Named(Named::Tab)), None);
        assert_eq!(key(none, Press::Text("q")), None);
        for mods in every_mods() {
            let want = if mods.ctrl {
                "rect"
            } else if mods.shift {
                "line"
            } else {
                "char"
            };
            assert_eq!(key(mods, Press::Text("V")), Some(CopyModeKey::Select(want)));
        }

        assert_eq!(hint_key(Press::Text("O")), Some(HintKey::Open));
        assert_eq!(hint_key(Press::Text("1")), Some(HintKey::Copy(0)));
        assert_eq!(hint_key(Press::Text("9")), Some(HintKey::Copy(8)));
        assert_eq!(hint_key(Press::Text("0")), None);
        assert_eq!(hint_key(Press::Text("12")), None);
        assert_eq!(hint_key(Press::Named(Named::Tab)), None);
    }
}
