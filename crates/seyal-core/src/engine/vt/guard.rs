//! Input filters in front of the engine. Terminal output is untrusted, and the pinned engine
//! mishandles a few inputs; each filter is a small bounded state machine that works across
//! `feed` calls and fails closed. They are stopgaps for the engine findings named on each one.

/// U+FE0E (VARIATION SELECTOR-15, the text-presentation selector) in UTF-8.
const VS15: [u8; 3] = [0xEF, 0xB8, 0x8E];

#[derive(Default)]
pub(super) struct Guard {
    vs15: Vs15,
    mid: Vec<u8>,
}

impl Guard {
    /// What the engine may be given for `input`. Returns `input` itself when nothing changes.
    pub(super) fn filter<'a>(&'a mut self, input: &'a [u8]) -> &'a [u8] {
        self.vs15.run(input, &mut self.mid)
    }
}

/// ENG-01: U+FE0E after a wide character at the right margin underflows a column count in the
/// engine (out-of-bounds write when built without safety checks, abort otherwise). Seyal turns
/// grapheme clustering (mode 2027) on for every pane, so the selector is removed from the
/// stream. Visible effect: a symbol that has both forms is always drawn as the engine draws it
/// by default. Up to two bytes of a split selector are held back until the next call.
#[derive(Default)]
struct Vs15 {
    held: usize,
}

impl Vs15 {
    fn run<'a>(&mut self, input: &'a [u8], mid: &'a mut Vec<u8>) -> &'a [u8] {
        if self.held == 0 && !input.contains(&VS15[0]) {
            return input;
        }
        mid.clear();
        let mut rest = input;
        while let Some((&b, tail)) = rest.split_first() {
            if self.held == 0 {
                match rest.iter().position(|&x| x == VS15[0]) {
                    None => {
                        mid.extend_from_slice(rest);
                        break;
                    }
                    Some(at) => {
                        mid.extend_from_slice(&rest[..at]);
                        self.held = 1;
                        rest = &rest[at + 1..];
                        continue;
                    }
                }
            }
            rest = tail;
            if b == VS15[self.held] {
                self.held += 1;
                if self.held == VS15.len() {
                    self.held = 0;
                }
                continue;
            }
            // Not the selector after all: give back what was held, then look at `b` afresh.
            mid.extend_from_slice(&VS15[..self.held]);
            self.held = 0;
            if b == VS15[0] {
                self.held = 1;
            } else {
                mid.push(b);
            }
        }
        mid
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
