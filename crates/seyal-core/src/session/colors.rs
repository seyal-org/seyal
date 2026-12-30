//! The colours of one terminal and the last few times they changed, for `diagnostics.bundle`: a
//! pane drawn in the wrong colours can be compared with a healthy one while it is still wrong.
//! Colours, times and flags only; never what is on the screen.

use std::collections::VecDeque;

use serde_json::{Value, json};

use super::Session;
use crate::engine::{
    api::{Rgb, SELECTED},
    vt::carry::Colors,
};
use crate::sync::LockExt;

/// Changes kept per terminal; older ones are dropped.
const MAX_CHANGES: usize = 8;

/// Who changed the colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cause {
    /// The theme the service gave the terminal before its first output.
    Start,
    /// A client's `session.theme`.
    Client,
    /// The program's own output (OSC 10, 11, 110, 111).
    Program,
}

struct Change {
    at_ms: u64,
    cause: Cause,
    colors: Colors,
}

#[derive(Default)]
pub(super) struct ColorLog {
    now: Colors,
    changes: VecDeque<Change>,
}

impl ColorLog {
    /// Records `colors` as in force. The same colours again are news only when a theme arrives,
    /// and then once for each run of the same cause.
    pub(super) fn note(&mut self, cause: Cause, colors: Colors) {
        let same = self.now == colors;
        self.now = colors;
        if same
            && (cause == Cause::Program || self.changes.back().is_some_and(|c| c.cause == cause))
        {
            return;
        }
        if self.changes.len() == MAX_CHANGES {
            self.changes.pop_front();
        }
        self.changes.push_back(Change {
            at_ms: crate::platform::now_ms(),
            cause,
            colors,
        });
    }
}

fn hex(colour: Option<Rgb>) -> Option<String> {
    colour.map(|Rgb(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"))
}

impl Session {
    /// The terminal's colours, their recent changes and the states that decide who owns a mouse
    /// selection. `drawn_background` is what clients paint; the rest says why.
    pub(crate) fn diagnostic_state(&self) -> Value {
        let s = self.shared.0.locked();
        let now = &s.colors.now;
        let changes: Vec<Value> = s
            .colors
            .changes
            .iter()
            .map(|c| {
                json!({
                    "at_ms": c.at_ms,
                    "cause": match c.cause {
                        Cause::Start => "start",
                        Cause::Client => "client",
                        Cause::Program => "program",
                    },
                    "background": hex(c.colors.background),
                    "foreground": hex(c.colors.foreground),
                })
            })
            .collect();
        let selected = s
            .screen
            .rows
            .iter()
            .flatten()
            .any(|cell| cell.flags & SELECTED != 0);
        json!({
            "drawn_background": hex(Some(s.screen.background)),
            "drawn_foreground": hex(Some(s.screen.foreground)),
            "theme_background": hex(now.theme_background),
            "theme_foreground": hex(now.theme_foreground),
            "program_set_background": now.program_background(),
            "program_set_foreground": now.program_foreground(),
            "color_changes": changes,
            "alt_screen": s.screen.alt_screen,
            "mouse_reporting": s.screen.mouse,
            "selection_shown": selected,
            "scrolled_back": s.screen.scroll.offset,
            "cols": s.screen.cols,
            "rows": s.screen.rows.len(),
            "generation": s.generation,
            "exited": s.exited,
        })
    }
}

impl crate::runtime::Runtime {
    /// Each terminal's colours, their recent changes and its selection state: never its text.
    pub(crate) fn terminal_diagnostics(&self) -> Vec<Value> {
        let sessions: Vec<_> = self
            .sessions
            .locked()
            .iter()
            .map(|(id, session)| (id.clone(), session.clone()))
            .collect();
        let origins: std::collections::HashMap<String, &'static str> = self
            .st
            .meta
            .locked()
            .iter()
            .filter_map(|(id, meta)| Some((id.clone(), meta.origin?)))
            .collect();
        let mut rows: Vec<Value> = sessions
            .iter()
            .map(|(id, session)| {
                let mut row = session.diagnostic_state();
                row["session"] = json!(id);
                row["origin"] = json!(origins.get(id).copied().unwrap_or("started"));
                row
            })
            .collect();
        rows.sort_by(|a, b| a["session"].as_str().cmp(&b["session"].as_str()));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_bounded_and_skips_what_did_not_change() {
        let colors = |n: u8| Colors {
            background: Some(Rgb(n, n, n)),
            ..Colors::default()
        };
        let mut log = ColorLog::default();
        log.note(Cause::Program, Colors::default());
        assert!(log.changes.is_empty(), "nothing set yet");
        log.note(Cause::Start, colors(1));
        log.note(Cause::Program, colors(1));
        log.note(Cause::Client, colors(1));
        log.note(Cause::Client, colors(1));
        assert_eq!(log.changes.len(), 2, "the start and the client, once each");
        for n in 2..40 {
            log.note(Cause::Program, colors(n));
        }
        assert_eq!(log.changes.len(), MAX_CHANGES);
        assert_eq!(log.changes.back().map(|c| c.colors), Some(colors(39)));
        assert_eq!(log.now, colors(39));
    }
}
