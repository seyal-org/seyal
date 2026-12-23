//! Input filters in front of the engine. Terminal output is untrusted, and the pinned engine
//! mishandles a few inputs; each filter is a small bounded state machine that works across
//! `feed` calls and fails closed. They are stopgaps for the engine findings named on each one.

/// U+FE0E (VARIATION SELECTOR-15, the text-presentation selector) in UTF-8.
const VS15: [u8; 3] = [0xEF, 0xB8, 0x8E];

use crate::engine::api::MAX_CLIPBOARD_BYTES;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// CAN and SUB end any control string.
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Most bytes of an open OSC 66, 72 or 5522 the engine may hold (ENG-06).
const OSC_CAP: usize = 64 * 1024;
/// Most bytes of an open OSC 52: base64 of the largest clipboard write Seyal accepts, plus room
/// for the target field.
const OSC52_CAP: usize = MAX_CLIPBOARD_BYTES / 3 * 4 + 4 + 4096;

#[derive(Default)]
pub(super) struct Guard {
    vs15: Vs15,
    seq: Seq,
    mid: Vec<u8>,
    out: Vec<u8>,
}

impl Guard {
    /// What the engine may be given for `input`. Returns `input` itself when nothing changes.
    pub(super) fn filter<'a>(&'a mut self, input: &'a [u8]) -> &'a [u8] {
        let Self {
            vs15,
            seq,
            mid,
            out,
        } = self;
        let input = vs15.run(input, mid);
        seq.run(input, out)
    }
}

/// How far an open escape sequence has got.
#[derive(Default)]
enum State {
    #[default]
    Ground,
    /// An ESC was read and is held back until the next byte says what it starts.
    Esc,
    /// Inside an OSC.
    Osc(Osc),
    /// Past the cap of an OSC: bytes are dropped up to the real terminator.
    OscDiscard,
}

struct Osc {
    number: u32,
    /// Still reading the command number.
    in_number: bool,
    /// Most bytes the engine may be given of this OSC; 0 for no cap.
    cap: usize,
    /// Bytes given so far.
    len: usize,
}

/// ENG-06: the engine buffers the whole of an OSC 52, 66, 72 or 5522 until a terminator arrives,
/// so output that never sends one grows the daemon without bound. Past the cap the sequence is
/// ended with ST (the engine dispatches what it has, which it refuses or truncates) and bytes are
/// dropped until the real terminator. ESC, BEL, CAN and SUB end an OSC; a terminator the engine
/// does not honour only costs the dropped bytes.
#[derive(Default)]
struct Seq {
    state: State,
}

fn is_end(b: u8) -> bool {
    matches!(b, BEL | ESC | CAN | SUB)
}

fn cap_for(number: u32) -> usize {
    match number {
        52 => OSC52_CAP,
        66 | 72 | 5522 => OSC_CAP,
        _ => 0,
    }
}

impl Seq {
    fn run<'a>(&mut self, input: &'a [u8], out: &'a mut Vec<u8>) -> &'a [u8] {
        if matches!(self.state, State::Ground) && !input.contains(&ESC) {
            return input;
        }
        out.clear();
        let mut i = 0;
        while i < input.len() {
            match &mut self.state {
                State::Ground => match input[i..].iter().position(|&b| b == ESC) {
                    None => {
                        out.extend_from_slice(&input[i..]);
                        break;
                    }
                    Some(at) => {
                        out.extend_from_slice(&input[i..i + at]);
                        i += at + 1;
                        self.state = State::Esc;
                    }
                },
                State::Esc => match input[i] {
                    b']' => {
                        i += 1;
                        out.extend_from_slice(&[ESC, b']']);
                        self.state = State::Osc(Osc {
                            number: 0,
                            in_number: true,
                            cap: 0,
                            len: 0,
                        });
                    }
                    _ => {
                        // Not a sequence that is watched: pass the ESC on and read this byte as
                        // the ground state would.
                        out.push(ESC);
                        self.state = State::Ground;
                    }
                },
                State::Osc(osc) if osc.in_number => {
                    let b = input[i];
                    if b.is_ascii_digit() {
                        osc.number = (osc.number * 10 + u32::from(b - b'0')).min(99_999);
                        out.push(b);
                        i += 1;
                    } else {
                        osc.in_number = false;
                        osc.cap = if b == b';' { cap_for(osc.number) } else { 0 };
                    }
                }
                State::Osc(osc) => {
                    let rest = &input[i..];
                    let n = rest.iter().position(|&b| is_end(b)).unwrap_or(rest.len());
                    let room = if osc.cap == 0 {
                        usize::MAX
                    } else {
                        osc.cap.saturating_sub(osc.len)
                    };
                    if n > room {
                        out.extend_from_slice(&rest[..room]);
                        out.extend_from_slice(&[ESC, b'\\']);
                        i += room;
                        self.state = State::OscDiscard;
                        continue;
                    }
                    out.extend_from_slice(&rest[..n]);
                    osc.len += n;
                    i += n;
                    if let Some(&end) = input.get(i) {
                        i += 1;
                        self.state = Self::after_end(end, out, true);
                    }
                }
                State::OscDiscard => {
                    let rest = &input[i..];
                    let n = rest.iter().position(|&b| is_end(b)).unwrap_or(rest.len());
                    i += n;
                    if let Some(&end) = input.get(i) {
                        i += 1;
                        // The engine already left the string: BEL has nothing to end.
                        self.state = Self::after_end(end, out, false);
                    }
                }
            }
        }
        out
    }

    /// The state after a byte that ends a control string. `forward`: the engine is still in the
    /// string, so the byte must reach it.
    fn after_end(end: u8, out: &mut Vec<u8>, forward: bool) -> State {
        match end {
            ESC => State::Esc,
            BEL if !forward => State::Ground,
            _ => {
                out.push(end);
                State::Ground
            }
        }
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
