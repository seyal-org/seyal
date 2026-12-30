use std::fmt::Write;

use serde::Deserialize;

type Cell = (String, u8, u8, u8, u8, u8, u8, u8);

/// Only viewport cells and dimensions from the public session.screen response.
#[derive(Deserialize)]
pub struct RecordedCells {
    pub cols: u16,
    rows: Vec<Vec<Cell>>,
}

impl RecordedCells {
    pub fn text(&self) -> String {
        self.rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.0.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn ansi(&self) -> String {
        let mut out = String::from("\x1b[?25l");
        for (row, cells) in self.rows.iter().enumerate() {
            write!(out, "\x1b[{};1H", row + 1).unwrap();
            let mut wide = false;
            for (text, fr, fg, fb, br, bg, bb, flags) in cells {
                if wide {
                    wide = false;
                    continue;
                }
                wide = flags & 16 != 0;
                let bold = if flags & 1 != 0 { ";1" } else { "" };
                write!(out, "\x1b[0{bold};38;2;{fr};{fg};{fb};48;2;{br};{bg};{bb}m").unwrap();
                out.push_str(if text.is_empty() { " " } else { text });
            }
        }
        out.push_str("\x1b[0m");
        out
    }
}
