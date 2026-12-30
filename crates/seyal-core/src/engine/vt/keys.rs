//! Line-editing keys and the physical-key table.

use super::*;

impl VtEngine {
    /// The program negotiated the kitty keyboard protocol.
    pub(super) fn kitty_keys(&self) -> bool {
        self.terminal
            .kitty_keyboard_flags()
            .is_ok_and(|f| !f.is_empty())
    }

    /// Line-editing keys: Command+Left/Right/Backspace and Option (Linux Ctrl) +Left/Right,
    /// Option+Backspace. At a shell prompt they become what line editors bind: ^A, ^E, ^U,
    /// Escape-b, Escape-f and Escape-DEL. A full-screen program (alternate screen) gets
    /// Home/End/^U for the Command keys and the ordinary encoding for the rest, and a program
    /// that negotiated the kitty keyboard protocol gets the protocol's own encoding.
    pub(super) fn line_edit_bytes(&mut self, press: &KeyPress) -> Option<Vec<u8>> {
        let m = press.mods;
        if m.shift || !matches!(press.key, Key::Left | Key::Right | Key::Backspace) {
            return None;
        }
        if self.kitty_keys() {
            return None;
        }
        let full_screen = matches!(self.terminal.active_screen(), Ok(ActiveScreen::Alternate));
        let word = (m.alt || m.ctrl) && !(m.alt && m.ctrl) && !m.logo;
        match (press.key, m.logo && !m.alt && !m.ctrl, word) {
            (Key::Left, true, _) | (Key::Right, true, _) if full_screen => {
                let home = if press.key == Key::Left {
                    Key::Home
                } else {
                    Key::End
                };
                let mut event = key::Event::new().ok()?;
                event.set_action(key::Action::Press).set_key(physical(home));
                let mut out = Vec::new();
                self.encoder
                    .set_options_from_terminal(&self.terminal)
                    .encode_to_vec(&event, &mut out)
                    .ok()?;
                Some(out)
            }
            (Key::Left, true, _) => Some(vec![0x01]),
            (Key::Right, true, _) => Some(vec![0x05]),
            (Key::Backspace, true, _) => Some(vec![0x15]),
            (Key::Left, _, true) if !full_screen => Some(b"\x1bb".to_vec()),
            (Key::Right, _, true) if !full_screen => Some(b"\x1bf".to_vec()),
            (Key::Backspace, _, true) if m.alt && !full_screen => Some(vec![0x1b, 0x7f]),
            _ => None,
        }
    }
}

pub(super) fn physical(k: Key) -> key::Key {
    use key::Key as G;
    const LETTERS: [G; 26] = [
        G::A,
        G::B,
        G::C,
        G::D,
        G::E,
        G::F,
        G::G,
        G::H,
        G::I,
        G::J,
        G::K,
        G::L,
        G::M,
        G::N,
        G::O,
        G::P,
        G::Q,
        G::R,
        G::S,
        G::T,
        G::U,
        G::V,
        G::W,
        G::X,
        G::Y,
        G::Z,
    ];
    const DIGITS: [G; 10] = [
        G::Digit0,
        G::Digit1,
        G::Digit2,
        G::Digit3,
        G::Digit4,
        G::Digit5,
        G::Digit6,
        G::Digit7,
        G::Digit8,
        G::Digit9,
    ];
    const FUNCTIONS: [G; 12] = [
        G::F1,
        G::F2,
        G::F3,
        G::F4,
        G::F5,
        G::F6,
        G::F7,
        G::F8,
        G::F9,
        G::F10,
        G::F11,
        G::F12,
    ];
    match k {
        Key::Char(c @ 'a'..='z') => LETTERS[(c as u8 - b'a') as usize],
        Key::Char(c @ '0'..='9') => DIGITS[(c as u8 - b'0') as usize],
        Key::Char(' ') => G::Space,
        Key::Char('-') => G::Minus,
        Key::Char('=') => G::Equal,
        Key::Char('[') => G::BracketLeft,
        Key::Char(']') => G::BracketRight,
        Key::Char('\\') => G::Backslash,
        Key::Char(';') => G::Semicolon,
        Key::Char('\'') => G::Quote,
        Key::Char(',') => G::Comma,
        Key::Char('.') => G::Period,
        Key::Char('/') => G::Slash,
        Key::Char('`') => G::Backquote,
        Key::Char(_) => G::Unidentified,
        Key::Enter => G::Enter,
        Key::Tab => G::Tab,
        Key::Backspace => G::Backspace,
        Key::Escape => G::Escape,
        Key::Up => G::ArrowUp,
        Key::Down => G::ArrowDown,
        Key::Left => G::ArrowLeft,
        Key::Right => G::ArrowRight,
        Key::Home => G::Home,
        Key::End => G::End,
        Key::PageUp => G::PageUp,
        Key::PageDown => G::PageDown,
        Key::Insert => G::Insert,
        Key::Delete => G::Delete,
        Key::Function(n) => FUNCTIONS
            .get(usize::from(n).wrapping_sub(1))
            .copied()
            .unwrap_or(G::Unidentified),
    }
}
