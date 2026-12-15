//! Tracks xterm `modifyOtherKeys` (CSI > 4 ; N m), which the VT library does not report. Only
//! the level the program asked for is kept; the kitty keyboard protocol is tracked by the library.

#[derive(Default, Clone, Copy, PartialEq)]
enum St {
    #[default]
    Ground,
    Esc,
    Csi,
    /// Inside OSC/DCS/APC/PM/SOS text: nothing in it is a control sequence.
    Str,
}

#[derive(Default)]
pub(crate) struct ModifyOtherKeys {
    st: St,
    private: bool,
    params: Vec<u8>,
    level: u8,
}

const MAX_PARAMS: usize = 16;

impl ModifyOtherKeys {
    /// The level the program set (0 off, 1, 2).
    pub(crate) fn level(&self) -> u8 {
        self.level
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    fn push(&mut self, b: u8) {
        match (self.st, b) {
            (_, 0x1b) => self.st = St::Esc,
            (St::Str, 0x07) => self.st = St::Ground,
            (St::Str, _) => {}
            (St::Esc, b'[') => {
                self.st = St::Csi;
                self.private = false;
                self.params.clear();
            }
            (St::Esc, b']' | b'P' | b'_' | b'^' | b'X') => self.st = St::Str,
            (St::Esc, b'c') => {
                self.level = 0; // full reset
                self.st = St::Ground;
            }
            (St::Esc, b'\\') | (St::Esc, _) => self.st = St::Ground,
            (St::Csi, b'>') => self.private = true,
            (St::Csi, b'0'..=b'9' | b';') => {
                if self.params.len() < MAX_PARAMS {
                    self.params.push(b);
                }
            }
            (St::Csi, 0x40..=0x7e) => {
                if b == b'm' && self.private {
                    self.apply();
                }
                self.st = St::Ground;
            }
            (St::Csi, 0x20..=0x2f) => {}
            (St::Csi, _) => self.st = St::Ground,
            (St::Ground, _) => {}
        }
    }

    fn apply(&mut self) {
        let text = String::from_utf8_lossy(&self.params).into_owned();
        let mut parts = text.split(';');
        if parts.next() != Some("4") {
            return;
        }
        // `CSI > 4 m` resets to the default (off); `CSI > 4 ; N m` sets level N.
        self.level = parts
            .next()
            .and_then(|n| n.parse().ok())
            .filter(|n| *n <= 2)
            .unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_set_reset_and_split_input_and_ignores_string_payloads() {
        let mut m = ModifyOtherKeys::default();
        m.feed(b"\x1b[>4;2");
        assert_eq!(m.level(), 0);
        m.feed(b"m");
        assert_eq!(m.level(), 2);
        m.feed(b"\x1b[>4;1m");
        assert_eq!(m.level(), 1);
        m.feed(b"\x1b]0;[>4;2m\x07");
        assert_eq!(m.level(), 1, "inside an OSC title it is just text");
        m.feed(b"\x1b[>5;2m");
        assert_eq!(m.level(), 1, "other resources are not ours");
        m.feed(b"\x1b[>4m");
        assert_eq!(m.level(), 0);
        m.feed(b"\x1b[>4;2m\x1bc");
        assert_eq!(m.level(), 0, "a full reset turns it off");
    }
}
