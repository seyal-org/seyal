//! Recognize zsh's partial-line housekeeping without editing PROMPT_EOL_MARK.
//! All bytes still go to the terminal and capture in their original order.

use serde::{Deserialize, Serialize};

use super::Event;

const MAX_MARKER: usize = 128;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct PromptEnd {
    marker: Vec<u8>,
    width: u16,
    start_cols: u16,
    named_hook: bool,
    suffix: Suffix,
    matches: u8,
    first_width: Option<u16>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Suffix {
    Start,
    Marker(usize),
    Padding(u16),
    Erase { padding: u16, erased: u16 },
    Complete(u16),
}

impl PromptEnd {
    pub(super) fn new(report: &str) -> Option<Self> {
        let (width, rest) = report.split_once(';')?;
        let (start_cols, rest) = rest.split_once(';')?;
        let (hook, encoded) = rest.split_once(';')?;
        if encoded.len() > MAX_MARKER * 3 {
            return None;
        }
        let width = width.parse().ok()?;
        let mut marker = Vec::new();
        let mut bytes = encoded.bytes();
        while let Some(byte) = bytes.next() {
            let byte = if byte == b'%' {
                let high = char::from(bytes.next()?).to_digit(16)?;
                let low = char::from(bytes.next()?).to_digit(16)?;
                (high * 16 + low) as u8
            } else {
                byte
            };
            marker.push(byte);
        }
        let end = Self {
            marker,
            width,
            start_cols: start_cols.parse().ok()?,
            named_hook: match hook {
                "0" => false,
                "1" => true,
                _ => return None,
            },
            suffix: Suffix::Start,
            matches: 0,
            first_width: None,
        };
        end.valid().then_some(end)
    }

    pub(super) fn valid(&self) -> bool {
        !self.marker.is_empty()
            && self.marker.len() <= MAX_MARKER
            && self.width != 0
            && usize::from(self.width) <= self.marker.len()
            && match self.suffix {
                Suffix::Marker(matched) => (1..self.marker.len()).contains(&matched),
                Suffix::Erase { erased, .. } => erased <= self.width,
                _ => true,
            }
    }

    pub(super) fn emit_visible(&mut self, bytes: &[u8], emit: &mut impl FnMut(Event<'_>)) {
        let mut from = 0;
        let mut start = None;
        let mut index = 0;
        while index < bytes.len() {
            if matches!(self.suffix, Suffix::Start) {
                let Some(skip) = bytes[index..].iter().position(|&b| b == self.marker[0]) else {
                    break;
                };
                index += skip;
                start = Some(index);
                self.suffix = if self.marker.len() == 1 {
                    Suffix::Padding(0)
                } else {
                    Suffix::Marker(1)
                };
                index += 1;
            } else if let Some(next) = self.advance(bytes[index]) {
                self.suffix = next;
                if let Suffix::Complete(padding) = next {
                    if self.matches == 0 {
                        self.first_width = padding.checked_add(self.width);
                        if self.named_hook && let Some(mark) = start {
                            emit_marker_start(bytes, mark, emit);
                            from = mark;
                        }
                        if self.named_hook {
                            emit(Event::Visible(&bytes[from..=index]));
                            emit(Event::Report("zsh_marker_snapshot"));
                            from = index + 1;
                        }
                    }
                    self.matches = self.matches.saturating_add(1);
                }
                index += 1;
            } else {
                self.suffix = Suffix::Start;
                start = None;
            }
        }
        // Before a named hook, keep the first complete candidate pinned and
        // count later matches as ambiguous. Otherwise only an adjacent suffix
        // can reach the early confirmation.
        if let Some(start) = start
            && (!self.named_hook || self.matches == 0)
        {
            emit_marker_start(bytes, start, emit);
            from = start;
        }
        if from < bytes.len() {
            emit(Event::Visible(&bytes[from..]));
        }
    }

    fn advance(&self, byte: u8) -> Option<Suffix> {
        match self.suffix {
            Suffix::Marker(index) if self.marker[index] == byte => {
                if index + 1 == self.marker.len() {
                    Some(Suffix::Padding(0))
                } else {
                    Some(Suffix::Marker(index + 1))
                }
            }
            Suffix::Padding(count) if byte == b' ' => count.checked_add(1).map(Suffix::Padding),
            Suffix::Padding(padding) if byte == b'\r' => Some(Suffix::Erase { padding, erased: 0 }),
            Suffix::Erase { padding, erased } if byte == b' ' && erased < self.width => {
                Some(Suffix::Erase { padding, erased: erased + 1 })
            }
            Suffix::Erase { padding, erased } if byte == b'\r' && erased == self.width => {
                Some(Suffix::Complete(padding))
            }
            _ => None,
        }
    }

    pub(super) fn complete(&self, cols: &str) -> bool {
        let Ok(cols) = cols.parse::<u16>() else {
            return false;
        };
        // zsh can draw the partial-line marker with the pre-command width
        // even when COLUMNS already reflects a resize at precmd.
        if self.matches != 1 {
            return false;
        }
        let width = if self.named_hook {
            self.first_width
        } else if let Suffix::Complete(padding) = self.suffix {
            padding.checked_add(self.width)
        } else {
            None
        };
        width.is_some_and(|width| width == cols || width == self.start_cols)
    }
}

fn emit_marker_start(bytes: &[u8], start: usize, emit: &mut impl FnMut(Event<'_>)) {
    if start != 0 {
        emit(Event::Visible(&bytes[..start]));
    }
    emit(Event::Report("zsh_marker_start"));
}
