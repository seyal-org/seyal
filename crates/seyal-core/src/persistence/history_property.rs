//! Random programs of what a pane can see, against the terminal itself as the model: the harness
//! gives each source a colour of its own, so every line on a screen says whose it is. A save must
//! hold exactly the session's own lines, in order; a Reconnect all of them and nothing of a
//! cleared session.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde_json::json;

use super::*;
use crate::engine::api::Engine;
use crate::engine::vt::VtEngine;

const SCROLLBACK: usize = 10_000_000;
const SEEDS: u64 = 6000;

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Whose a line on a screen is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    /// The session whose lines it holds, `None` for the screen's own.
    source: Option<usize>,
    /// Carried down by a Reconnect.
    carried: bool,
}

struct Pane {
    number: usize,
    engine: VtEngine,
    alt: bool,
}

/// Wide enough that no line wraps: a wipe that cuts a wrapped line in two leaves a part that
/// matches nothing, which is left to `history_blocks`' own tests and said in the docs.
const COLUMNS: u16 = 120;

fn engine() -> VtEngine {
    VtEngine::with_scrollback(COLUMNS, 24, SCROLLBACK).expect("engine")
}

impl Pane {
    fn id(&self) -> String {
        format!("s{}", self.number)
    }

    fn lines(&mut self) -> Vec<(String, Owner)> {
        let (plain, _) = self
            .engine
            .history_text(0, usize::MAX, false, true)
            .expect("text");
        let (styled, _) = self
            .engine
            .history_text(0, usize::MAX, true, true)
            .expect("styled");
        let styled: Vec<&str> = styled.split("\r\n").collect();
        plain
            .lines()
            .enumerate()
            .map(|(at, line)| {
                let style = styled.get(at).copied().unwrap_or_default();
                // Red is the source; green and blue say line (1) or mark (2).
                let source = style.split("38;2;").skip(1).find_map(|rest| {
                    let mut parts = rest.split([';', 'm']);
                    let red: usize = parts.next()?.parse().ok()?;
                    let (green, blue) = (parts.next()?, parts.next()?);
                    (green == blue && (green == "1" || green == "2")).then_some(red)
                });
                let carried = style.contains("48;2;1;1;1");
                (shown(line), Owner { source, carried })
            })
            .collect()
    }

    fn screen(&mut self) -> ScreenText {
        let (text, rows) = self
            .engine
            .history_text(0, usize::MAX, false, true)
            .expect("text");
        screen_text_of(
            &text,
            rows,
            (COLUMNS, 24),
            SCROLLBACK,
            self.engine.alt_screen(),
        )
    }
}

/// What the harness feeds for `bytes` of a restore or Reconnect: each dim or marked line in the
/// colour of its owner.
fn coloured(bytes: &[u8], owners: &[(usize, bool)]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut owners = owners.iter();
    let mut out = String::new();
    for (at, part) in text.split_inclusive("\r\n").enumerate() {
        let mark = part.contains("\x1b[7m");
        if part.contains("\x1b[2m") || mark {
            let (source, carried) = *owners.next().unwrap_or_else(|| panic!("line {at}"));
            let kind = if mark { 2 } else { 1 };
            let back = if carried { ";48;2;1;1;1" } else { "" };
            let colour = format!("\x1b[38;2;{source};{kind};{kind}{back}m");
            out.push_str(&part.replace("\x1b[2m", &colour).replace("\x1b[7m", &colour));
        } else {
            out.push_str(part);
        }
    }
    out.into_bytes()
}

fn put(history: &mut HistoryWrites, id: &str, mut block: Block) {
    history.put += 1;
    block.seq = history.put;
    history.others.entry(id.to_owned()).or_default().push(block);
}

fn texts<'a>(lines: impl IntoIterator<Item = &'a (String, Owner)>) -> Vec<String> {
    let lines = lines.into_iter().map(|(l, _)| history_blocks::unmarked(l));
    lines.filter(|l| !l.is_empty()).collect()
}

/// One program. Returns how many saves and Reconnects it checked.
fn program(seed: u64) -> usize {
    let mut random = Random(seed * 2_654_435_761 + 1);
    let mut history = HistoryWrites::default();
    let mut panes: Vec<Pane> = (1..=3)
        .map(|number| Pane {
            number,
            engine: engine(),
            alt: false,
        })
        .collect();
    let mut next = 3;
    let mut saved: HashMap<usize, Vec<String>> = HashMap::new();
    let mut cleared: HashSet<usize> = HashSet::new();
    let mut log = Vec::new();
    let mut checked = 0;
    let mut printed = 0;
    // Few different texts: lines of different owners read the same often.
    let words = ["$ ls", "alpha", "beta", "gamma"];
    for _ in 0..40 {
        let at = random.below(panes.len());
        let op = random.below(16);
        log.push((panes[at].number, op));
        match op {
            0..=3 => {
                let pane = &mut panes[at];
                for _ in 0..=random.below(if op == 0 { 30 } else { 4 }) {
                    printed += 1;
                    let line = match op {
                        1 => words[random.below(words.len())].to_owned(),
                        _ => format!("own-{printed}"),
                    };
                    pane.engine.feed(format!("{line}\r\n").as_bytes());
                }
            }
            4 => panes[at].engine.feed(b"\x1b[H\x1b[2J"),
            5 => panes[at].engine.feed(b"\x1b[3J"),
            6 => {
                let pane = &mut panes[at];
                pane.alt = !pane.alt;
                let switch: &[u8] = match pane.alt {
                    true => b"\x1b[?1049h\x1b[H",
                    false => b"\x1b[?1049l",
                };
                pane.engine.feed(switch);
            }
            7..=9 => {
                let mut sources: Vec<usize> = saved.keys().copied().collect();
                sources.sort_unstable();
                sources.retain(|source| *source != panes[at].number);
                if sources.is_empty() || panes[at].alt {
                    continue;
                }
                let source = sources[random.below(sources.len())];
                let tag = format!("t{seed}x{}", log.len());
                let lines = saved[&source].clone();
                let block = restored_block(&format!("s{source}"), &lines, &tag);
                let owners = vec![(source, false); lines.len() + 2];
                let out = coloured(&restored_text(&lines, &json!(1), &tag), &owners);
                put(&mut history, &panes[at].id(), block);
                panes[at].engine.feed(&out);
            }
            10 => {
                if panes[at].alt {
                    continue;
                }
                let old = panes[at].number;
                let before = panes[at].lines();
                let screen = panes[at].screen();
                let (kept, from) = history.carried(&panes[at].id(), screen, 0);
                let lines: Vec<String> = masked_all(kept, &[])
                    .iter()
                    .map(|l| history_blocks::unmarked(l))
                    .collect();
                checked += 1;
                // Every carried line must be one, in order, of the old screen's that may
                // still be shown: lines that read the same are not told apart.
                let mut rest = before
                    .iter()
                    .filter(|(_, owner)| !cleared.contains(&owner.source.unwrap_or(old)));
                let owners: Vec<(usize, bool)> = lines
                    .iter()
                    .map(|line| {
                        if line.is_empty() {
                            return (old, true);
                        }
                        let found = rest.find(|(l, _)| history_blocks::unmarked(l) == *line);
                        let (_, owner) = found.unwrap_or_else(|| {
                            panic!("{seed}: a cleared session's line, or out of order {line:?}\n{before:?}\n{lines:?}\n{log:?}")
                        });
                        (owner.source.unwrap_or(old), true)
                    })
                    .collect();
                if !cleared.contains(&old) {
                    let own = texts(before.iter().filter(|(_, o)| o.source.is_none()));
                    let mut carried = lines.iter();
                    for line in &own {
                        assert!(
                            carried.any(|l| l == line),
                            "{seed}: lost own {line:?}\n{before:?}\n{lines:?}\n{log:?}"
                        );
                    }
                }
                next += 1;
                let pane = Pane {
                    number: next,
                    engine: engine(),
                    alt: false,
                };
                panes[at] = pane;
                if !lines.is_empty() {
                    let line = history_blocks::reconnected("12:00", &format!("r{seed}x{next}"));
                    let block = reconnect_block(from, &lines, &line);
                    let mut all = owners.clone();
                    all.push((old, false));
                    let out = coloured(&reconnect_text(&lines, &line), &all);
                    put(&mut history, &panes[at].id(), block);
                    panes[at].engine.feed(&out);
                }
            }
            11 => {
                let number = match random.below(3) {
                    0 => 1 + random.below(next),
                    _ => panes[at].number,
                };
                cleared.insert(number);
                history.remember_cleared(number as u64);
                saved.remove(&number);
            }
            12 => {
                // A live handoff: the successor has the screens only.
                for pane in &mut panes {
                    let screen = pane.engine.screen().expect("screen");
                    let rows: Vec<String> = crate::runtime::screen_text(&screen)
                        .lines()
                        .map(shown)
                        .collect();
                    if let Some(blocks) = history.others.remove(&pane.id()) {
                        let blocks = handed_blocks(blocks, &rows);
                        history.others.insert(pane.id(), blocks);
                    }
                    let mut successor = engine();
                    successor.feed(crate::persistence::live::replay(&screen).as_bytes());
                    pane.engine = successor;
                    pane.alt = screen.alt_screen;
                }
            }
            _ => {
                let pane = &mut panes[at];
                let want = texts(pane.lines().iter().filter(|(_, o)| o.source.is_none()));
                let screen = pane.screen();
                let read = history.put;
                let own = history.own(&pane.id(), screen, read);
                let mut got = saved_lines(own, &[], 20_000);
                got.retain(|l| !l.is_empty());
                let all = pane.lines();
                assert_eq!(got, want, "{seed}: {log:?}\n{all:?}");
                checked += 1;
                saved.insert(pane.number, got);
            }
        }
    }
    checked
}

#[test]
fn saved_and_carried_lines_are_the_sessions_own_over_random_programs() {
    let from = Instant::now();
    // The same programs every time: about twenty seconds of them.
    let checked: usize = (1..=SEEDS).map(program).sum();
    println!(
        "{SEEDS} programs, {checked} saves and Reconnects, {:?}",
        from.elapsed()
    );
}
