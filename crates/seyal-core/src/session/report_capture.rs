//! One decoder splits enrolled PTY output into visible bytes and authenticated shell reports.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::pty::CommandAuth;

const PREFIX: &[u8] = b"\x1b]7503;";
const MAX_REPORT: usize = 64 * 1024;
const BEL: u8 = 7;
const ESC: u8 = 27;

pub(super) enum Event<'a> {
    Visible(&'a [u8]),
    Report(&'a str),
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct State {
    key: String,
    path: Option<PathBuf>,
    prefix: usize,
    report: bool,
    escape: bool,
    body: Option<String>,
}

pub(in crate::session) struct Decoder {
    state: State,
    bootstrap: Option<CommandAuth>,
    visible: Vec<u8>,
}

impl Decoder {
    pub(super) fn enrolled(bootstrap: CommandAuth) -> Self {
        Self {
            state: State::new(bootstrap.key.clone(), Some(bootstrap.path.clone())),
            bootstrap: Some(bootstrap),
            visible: Vec::new(),
        }
    }

    pub(super) fn adopt(state: State) -> Option<Self> {
        (state.prefix < PREFIX.len()
            && state.body.as_ref().is_none_or(|s| s.len() <= MAX_REPORT)
            && state.key.len() == 48
            && state.key.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(Self {
            state,
            bootstrap: None,
            visible: Vec::new(),
        })
    }

    pub(super) fn activate(&mut self) {
        if self.bootstrap.is_none() {
            self.bootstrap = self.state.path.clone().map(|path| CommandAuth {
                key: self.state.key.clone(),
                path,
            });
        }
    }

    pub(super) fn snapshot(&self) -> State {
        self.state.clone()
    }

    pub(in crate::session) fn key(&self) -> &str {
        &self.state.key
    }

    pub(super) fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(Event<'_>)) {
        let s = &mut self.state;
        if s.prefix == 0 && !s.report && !bytes.contains(&ESC) {
            emit(Event::Visible(bytes));
            return;
        }
        let visible = &mut self.visible;
        for &byte in bytes {
            if s.report {
                let escaped = std::mem::take(&mut s.escape);
                if (escaped && byte == b'\\') || (!escaped && byte == BEL) {
                    if let Some((key, payload)) = s.body.as_deref().and_then(|s| s.split_once(';'))
                        && crate::private::ct_eq(s.key.as_bytes(), key.as_bytes())
                    {
                        s.path = None;
                        self.bootstrap = None;
                        flush(visible, &mut emit);
                        emit(Event::Report(payload));
                    }
                    s.report = false;
                    s.body = None;
                } else if escaped {
                    s.report = false;
                    s.body = None;
                    s.prefix = 1;
                    s.visible_byte(byte, visible);
                } else {
                    match byte {
                        ESC => s.escape = true,
                        0x18 | 0x1a => {
                            s.report = false;
                            s.body = None;
                        }
                        b if b.is_ascii_graphic() => {
                            if let Some(body) =
                                s.body.as_mut().filter(|text| text.len() < MAX_REPORT)
                            {
                                body.push(char::from(b));
                            } else {
                                s.body = None;
                            }
                        }
                        _ => s.body = None,
                    }
                }
            } else {
                s.visible_byte(byte, visible);
            }
        }
        flush(visible, &mut emit);
    }

    pub(super) fn finish(&mut self) -> &'static [u8] {
        self.bootstrap = None;
        self.state.path = None;
        &PREFIX[..std::mem::take(&mut self.state.prefix)]
    }
}

impl State {
    fn new(key: String, path: Option<PathBuf>) -> Self {
        Self {
            key,
            path,
            prefix: 0,
            report: false,
            escape: false,
            body: None,
        }
    }

    fn visible_byte(&mut self, byte: u8, visible: &mut Vec<u8>) {
        if PREFIX[self.prefix] == byte {
            self.prefix += 1;
            if self.prefix == PREFIX.len() {
                self.prefix = 0;
                self.report = true;
                self.body = Some(String::new());
            }
        } else {
            visible.extend_from_slice(&PREFIX[..self.prefix]);
            self.prefix = usize::from(byte == ESC);
            if self.prefix == 0 {
                visible.push(byte);
            }
        }
    }
}

fn flush(buf: &mut Vec<u8>, emit: &mut impl FnMut(Event<'_>)) {
    if !buf.is_empty() {
        emit(Event::Visible(buf));
        buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_results_handoff_mid_report_never_replays_private_bytes() {
        let key = "a".repeat(48);
        let input = format!(
            "\x1b[31mbefore\x1b]7503;fake;A\x07\x1b]7503;{key};C;6869\x1b\\\x1b[0mafter\x1b]"
        );
        for split in 0..=input.len() {
            let mut decoder = Decoder::adopt(State::new(key.clone(), None)).unwrap();
            let mut visible = Vec::new();
            let mut reports = Vec::new();
            let mut emit = |event: Event<'_>| match event {
                Event::Visible(bytes) => visible.extend_from_slice(bytes),
                Event::Report(payload) => reports.push(payload.to_owned()),
            };
            decoder.feed(&input.as_bytes()[..split], &mut emit);
            let wire = serde_json::to_vec(&decoder.snapshot()).unwrap();
            let state = serde_json::from_slice(&wire).unwrap();
            let mut decoder = Decoder::adopt(state).unwrap();
            decoder.feed(&input.as_bytes()[split..], &mut emit);
            visible.extend_from_slice(decoder.finish());
            assert_eq!(visible, b"\x1b[31mbefore\x1b[0mafter\x1b]", "split {split}");
            assert_eq!(reports, ["C;6869"], "split {split}");
        }
    }
}
