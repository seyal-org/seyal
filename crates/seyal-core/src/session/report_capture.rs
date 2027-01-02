//! One decoder splits enrolled PTY output into visible bytes and authenticated shell reports.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::pty::CommandAuth;

#[path = "zsh_prompt_end.rs"]
mod zsh_prompt_end;
use zsh_prompt_end::PromptEnd;

const PREFIX: &[u8] = b"\x1b]7503;";
const KEY_LEN: usize = 48;
const MAX_REPORT: usize = 64 * 1024;
const BEL: u8 = 7;
const ESC: u8 = 27;
const BASH_START: &[u8] = b"\x1b]133;C;1\x07";

pub(super) enum Event<'a> {
    Visible(&'a [u8]),
    Report(&'a str),
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct BashStart {
    prefix: usize,
    count: u8,
}

impl BashStart {
    fn emit_visible(&mut self, bytes: &[u8], emit: &mut impl FnMut(Event<'_>)) {
        let mut from = 0;
        for (index, &byte) in bytes.iter().enumerate() {
            if BASH_START[self.prefix] == byte {
                self.prefix += 1;
                if self.prefix == BASH_START.len() {
                    self.prefix = 0;
                    if self.count == 0 {
                        emit(Event::Visible(&bytes[from..=index]));
                        emit(Event::Report("C;!history"));
                        from = index + 1;
                    }
                    self.count = self.count.saturating_add(1);
                }
            } else {
                self.prefix = usize::from(byte == ESC);
            }
        }
        if from < bytes.len() {
            emit(Event::Visible(&bytes[from..]));
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct State {
    key: String,
    path: Option<PathBuf>,
    prefix: usize,
    report: bool,
    escape: bool,
    body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt_end: Option<PromptEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bash_start: Option<BashStart>,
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
            && state.prompt_end.as_ref().is_none_or(PromptEnd::valid)
            && state
                .bash_start
                .as_ref()
                .is_none_or(|start| start.prefix < BASH_START.len())
            && state.key.len() == KEY_LEN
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
            s.emit_visible(bytes, &mut emit);
            return;
        }
        let visible = &mut self.visible;
        for &byte in bytes {
            if s.report {
                if let Some(header) = s.body.as_mut().filter(|body| body.len() <= KEY_LEN) {
                    if header.len() < KEY_LEN && byte.is_ascii_hexdigit() && !s.escape {
                        header.push(char::from(byte));
                        continue;
                    }
                    if byte == b';'
                        && !s.escape
                        && crate::private::ct_eq(s.key.as_bytes(), header.as_bytes())
                    {
                        header.push(';');
                        continue;
                    }
                    visible.extend_from_slice(PREFIX);
                    visible.extend_from_slice(header.as_bytes());
                    s.prefix = usize::from(std::mem::take(&mut s.escape));
                    s.report = false;
                    s.body = None;
                    s.visible_byte(byte, visible);
                    continue;
                }
                let escaped = std::mem::take(&mut s.escape);
                if (escaped && byte == b'\\') || (!escaped && byte == BEL) {
                    if let Some((key, payload)) = s.body.as_deref().and_then(|s| s.split_once(';'))
                        && crate::private::ct_eq(s.key.as_bytes(), key.as_bytes())
                    {
                        s.path = None;
                        self.bootstrap = None;
                        // The authenticated body still borrows s.body.
                        emit_visible(
                            s.prompt_end.as_mut(),
                            s.bash_start.as_mut(),
                            visible,
                            &mut emit,
                        );
                        visible.clear();
                        match payload.split_once(';') {
                            Some(("P", marker)) => {
                                s.bash_start = None;
                                s.prompt_end = PromptEnd::new(marker);
                            }
                            Some(("Z", cols)) => {
                                if s.prompt_end.take().is_some_and(|end| end.complete(cols)) {
                                    emit(Event::Report("zsh_marker_end"));
                                }
                            }
                            Some(("A", "bash")) => {
                                s.prompt_end = None;
                                s.bash_start = Some(BashStart::default());
                                emit(Event::Report("A"));
                            }
                            Some(("T", text)) => {
                                // Bash names the command it just ran, once, at the next prompt
                                // and before its completion. Without a start mark the report
                                // means nothing.
                                if s.bash_start.as_ref().is_some_and(|b| b.count == 1) {
                                    emit(Event::Report(&format!("T;{text}")));
                                }
                            }
                            Some(("B", status)) => {
                                // Bash's authenticated completion confirms PS0
                                // ran. If output added a second C;1, discard the
                                // ambiguous range instead of trusting either mark.
                                if s.bash_start.take().is_some_and(|start| start.count == 1) {
                                    emit(Event::Report(&format!("D;{status}")));
                                } else {
                                    emit(Event::Report("A"));
                                }
                            }
                            _ => {
                                s.prompt_end = None;
                                s.bash_start = None;
                                emit(Event::Report(payload));
                            }
                        }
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
        s.emit_visible(visible, &mut emit);
        visible.clear();
    }

    pub(super) fn finish(&mut self) -> &[u8] {
        self.bootstrap = None;
        self.state.path = None;
        let s = &mut self.state;
        self.visible.clear();
        if let Some(header) = s.body.take().filter(|body| body.len() <= KEY_LEN) {
            self.visible.extend_from_slice(PREFIX);
            self.visible.extend_from_slice(header.as_bytes());
            if s.escape {
                self.visible.push(ESC);
            }
        }
        s.report = false;
        s.escape = false;
        self.visible
            .extend_from_slice(&PREFIX[..std::mem::take(&mut s.prefix)]);
        &self.visible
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
            prompt_end: None,
            bash_start: None,
        }
    }

    fn emit_visible(&mut self, bytes: &[u8], emit: &mut impl FnMut(Event<'_>)) {
        emit_visible(
            self.prompt_end.as_mut(),
            self.bash_start.as_mut(),
            bytes,
            emit,
        );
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

fn emit_visible(
    end: Option<&mut PromptEnd>,
    start: Option<&mut BashStart>,
    bytes: &[u8],
    emit: &mut impl FnMut(Event<'_>),
) {
    if let Some(end) = end {
        end.emit_visible(bytes, emit);
    } else if let Some(start) = start {
        start.emit_visible(bytes, emit);
    } else if !bytes.is_empty() {
        emit(Event::Visible(bytes));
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
            assert_eq!(
                visible, b"\x1b[31mbefore\x1b]7503;fake;A\x07\x1b[0mafter\x1b]",
                "split {split}"
            );
            assert_eq!(reports, ["C;6869"], "split {split}");
        }
    }

    #[test]
    fn command_results_rejected_and_incomplete_headers_keep_every_byte() {
        let key = "a".repeat(48);
        let wrong = format!("{}b", "a".repeat(47));
        for data in [
            format!("\x1b]7503;{wrong};\x00\x18\x1a\x7f\x1b\\").into_bytes(),
            format!("\x1b]7503;{wrong};{}\x07", "x".repeat(MAX_REPORT + 1)).into_bytes(),
            format!("\x1b]7503;{key}\x07").into_bytes(),
            format!("\x1b]7503;{key}").into_bytes(),
            b"\x1b]7503;\xff\x00\x1b".to_vec(),
            PREFIX.to_vec(),
        ] {
            let mut decoder = Decoder::adopt(State::new(key.clone(), None)).unwrap();
            let mut visible = Vec::new();
            for chunk in data.chunks(11) {
                decoder.feed(chunk, |event| match event {
                    Event::Visible(bytes) => visible.extend_from_slice(bytes),
                    Event::Report(report) => panic!("unexpected report {report}"),
                });
            }
            visible.extend_from_slice(decoder.finish());
            assert_eq!(visible, data);
        }
    }

    #[test]
    fn command_results_zsh_marker_seals_only_at_the_verified_suffix() {
        let key = "a".repeat(KEY_LEN);
        for (suffix, start_cols, cols, named, accepted) in [
            ("MARK  \r    \r", 7, 6, 0, true),
            ("MARK  \r    \r", 6, 7, 0, true),
            ("MARK  \r    \r", 5, 7, 0, false),
            ("MARK  \r    \rlate hook", 6, 6, 0, false),
            ("MARK  \r    \rstartup hook MARK", 6, 6, 1, false),
            ("MARK  \r    \r", 6, 6, 1, false),
            ("MARK  \r    \rMARK  \r    \r", 6, 6, 1, false),
        ] {
            let input = format!(
                "\x1b]7503;{key};P;4;{start_cols};{named};MARK\x07output{suffix}\x1b]7503;{key};Z;{cols}\x07"
            );
            for split in 0..=input.len() {
                let mut visible = Vec::new();
                let mut start = None;
                let mut end = None;
                let mut emit = |event: Event<'_>| match event {
                    Event::Visible(bytes) => visible.extend_from_slice(bytes),
                    Event::Report("zsh_marker_start") => start = Some(visible.len()),
                    Event::Report("zsh_marker_end") => end = start,
                    Event::Report(other) => panic!("unexpected report {other}"),
                };
                let mut decoder = Decoder::adopt(State::new(key.clone(), None)).unwrap();
                decoder.feed(&input.as_bytes()[..split], &mut emit);
                let wire = serde_json::to_vec(&decoder.snapshot()).unwrap();
                let mut decoder = Decoder::adopt(serde_json::from_slice(&wire).unwrap()).unwrap();
                decoder.feed(&input.as_bytes()[split..], &mut emit);
                assert_eq!(
                    visible,
                    format!("output{suffix}").as_bytes(),
                    "split {split}"
                );
                assert_eq!(end, accepted.then_some("output".len()), "split {split}");
            }
        }
    }

    #[test]
    fn command_results_bash_requires_one_legacy_start_and_private_completion() {
        let key = "a".repeat(KEY_LEN);
        let start = std::str::from_utf8(BASH_START).unwrap();
        for (output, completion, accepted) in [
            (
                format!("{start}output"),
                format!("\x1b]7503;{key};B;7\x07"),
                true,
            ),
            (
                format!("{start}{start}output"),
                format!("\x1b]7503;{key};B;7\x07"),
                false,
            ),
            ("output".into(), format!("\x1b]7503;{key};B;7\x07"), false),
            (format!("{start}output"), "\x1b]133;D;7\x07".into(), false),
        ] {
            let input = format!("\x1b]7503;{key};A;bash\x07{output}{completion}");
            for split in 0..=input.len() {
                let mut result = false;
                let mut visible = Vec::new();
                let mut emit = |event: Event<'_>| match event {
                    Event::Visible(bytes) => visible.extend_from_slice(bytes),
                    Event::Report("D;7") => result = true,
                    Event::Report("A" | "C;!history") => (),
                    Event::Report(other) => panic!("unexpected report {other}"),
                };
                let mut decoder = Decoder::adopt(State::new(key.clone(), None)).unwrap();
                decoder.feed(&input.as_bytes()[..split], &mut emit);
                let wire = serde_json::to_vec(&decoder.snapshot()).unwrap();
                let mut decoder = Decoder::adopt(serde_json::from_slice(&wire).unwrap()).unwrap();
                decoder.feed(&input.as_bytes()[split..], &mut emit);
                assert_eq!(result, accepted, "split {split}");
                let expected = if completion.starts_with("\x1b]133") {
                    format!("{output}{completion}")
                } else {
                    output.clone()
                };
                assert_eq!(visible, expected.as_bytes(), "split {split}");
            }
        }
    }

    #[test]
    fn a_bash_command_text_is_reported_once_after_the_start_mark_and_nowhere_else() {
        let key = "a".repeat(KEY_LEN);
        let start = std::str::from_utf8(BASH_START).unwrap();
        let report = format!("\x1b]7503;{key};T;echo%20hi\x07");
        let begin = format!("\x1b]7503;{key};A;bash\x07");
        for (input, expected) in [
            (
                format!("{begin}{start}{report}hi"),
                vec!["A", "C;!history", "T;echo%20hi"],
            ),
            (format!("{begin}{report}{start}hi"), vec!["A", "C;!history"]),
            (format!("{report}hi"), vec![]),
            (
                format!("{begin}{start}{start}{report}"),
                vec!["A", "C;!history"],
            ),
        ] {
            for split in 0..=input.len() {
                let mut seen = Vec::new();
                let mut emit = |event: Event<'_>| {
                    if let Event::Report(r) = event {
                        seen.push(r.to_owned());
                    }
                };
                let mut decoder = Decoder::adopt(State::new(key.clone(), None)).unwrap();
                decoder.feed(&input.as_bytes()[..split], &mut emit);
                decoder.feed(&input.as_bytes()[split..], &mut emit);
                assert_eq!(seen, expected, "split {split}");
            }
        }
    }
}
