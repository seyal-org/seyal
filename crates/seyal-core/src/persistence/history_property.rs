//! Random programs of what a pane can see, against the terminal itself as the model: the harness
//! gives each source a colour of its own, so every line on a screen says whose it is. A save must
//! hold exactly the session's own lines, in order; a Reconnect all of them and nothing of a
//! cleared session.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde_json::json;

use super::history_blocks::{Block, Mark};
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

struct LegacyScreen {
    lines: Vec<String>,
    screen: history_blocks::Screen,
}

#[derive(Default)]
struct LegacyHistory {
    clearance: HistoryWrites,
    others: HashMap<String, Vec<Block>>,
    put: u64,
}

impl LegacyHistory {
    fn own_legacy(&mut self, session: &str, text: LegacyScreen, read: u64) -> Vec<String> {
        let LegacyScreen { mut lines, screen } = text;
        if let Some(blocks) = self.others.get_mut(session) {
            blocks.retain(|block| {
                block.cut(&mut lines, &screen) || !screen.whole || block.seq > read
            });
        }
        lines
    }

    /// What of `screen` a Reconnect of `session` shows again, and whose lines those are: of a
    /// session whose history was cleared since, none, and every other line stays.
    fn carried(
        &self,
        session: &str,
        screen: LegacyScreen,
        deleted_through: u64,
    ) -> (Vec<String>, Vec<String>) {
        if self.clearance.is_gone(session, deleted_through) {
            return Default::default();
        }
        let LegacyScreen { mut lines, screen } = screen;
        let mut from = vec![session.to_owned()];
        for block in self.others.get(session).into_iter().flatten() {
            if block
                .from
                .iter()
                .any(|f| self.clearance.is_gone(f, deleted_through))
            {
                block.cut(&mut lines, &screen);
            } else {
                from.extend(block.from.iter().cloned());
            }
        }
        (lines, from)
    }
}

/// What is passed on of `blocks` with the screen's `rows`.
fn handed_blocks(mut blocks: Vec<Block>, rows: &[String]) -> Vec<Block> {
    let on_screen: std::collections::HashSet<u64> = rows
        .iter()
        .map(|row| history_blocks::line_of(row))
        .collect();
    for block in &mut blocks {
        block.lines.retain(|line| on_screen.contains(line));
        // A wrapped line arrives as several.
        block.count += rows.len();
        block.trimmed = true;
        if let Mark::Above(line) = &mut block.mark {
            // Scrolled off with the lines it stood under: there is nothing left to cut at.
            line.take_if(|line| !rows.contains(line));
        }
    }
    blocks
}

/// Bytes of history limit for one cell at which the history counts as at its limit: the engine
/// keeps about one cell for every nine bytes, and half that many already counts.
const BYTES_PER_CELL_AT_LIMIT: u64 = 20;

fn screen_text_of(
    text: &str,
    rows: u64,
    size: (u16, u16),
    limit: usize,
    alt: bool,
) -> LegacyScreen {
    let (cols, high) = size;
    LegacyScreen {
        lines: text.lines().map(shown).collect(),
        screen: history_blocks::Screen {
            full: rows.saturating_mul(u64::from(cols)) >= limit as u64 / BYTES_PER_CELL_AT_LIMIT,
            whole: !alt,
            scrolled: rows > u64::from(high),
        },
    }
}

fn reconnect_block(from: Vec<String>, lines: &[String], line: &str) -> Block {
    Block {
        from,
        mark: Mark::Above(Some(line.to_owned())),
        count: lines.len(),
        lines: lines
            .iter()
            .map(|l| history_blocks::line_of(&shown(l)))
            .collect(),
        seq: 0,
        trimmed: false,
    }
}

fn restored_block(from: &str, lines: &[String], tag: &str) -> Block {
    Block {
        from: vec![from.to_owned()],
        mark: Mark::Restored(tag.to_owned()),
        count: lines.len(),
        lines: lines
            .iter()
            .map(|l| history_blocks::line_of(&shown(l)))
            .collect(),
        seq: 0,
        trimmed: false,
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

    fn screen(&mut self) -> LegacyScreen {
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

fn put(history: &mut LegacyHistory, id: &str, mut block: Block) {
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
    let mut history = LegacyHistory::default();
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
                let out = coloured(&restored_text(&lines, &json!(1), &tag, None), &owners);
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
                history.clearance.remember_cleared(number as u64);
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
                let own = history.own_legacy(&pane.id(), screen, read);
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
fn saving_after_a_program_repaints_one_restored_row_keeps_the_repaint() {
    let mut pane = Pane {
        number: 2,
        engine: engine(),
        alt: false,
    };
    let mut history = HistoryWrites::default();
    let lines = vec!["restored first".to_owned(), "restored second".to_owned()];
    let tag = "repaint";
    pane.engine
        .feed_history(&restored_text(&lines, &json!(1), tag, Some(1)));
    pane.engine.feed(b"\x1b[3;1H\x1b[2Knew output\r\n");

    let owned = pane.engine.owned_history().expect("owned text");
    let saved = own_lines(
        &pane.id(),
        ScreenText {
            lines: Vec::new(),
            owned,
        },
    );
    assert!(saved.iter().any(|line| line == "new output"), "{saved:?}");
    assert!(
        !saved.iter().any(|line| line.contains("restored")),
        "{saved:?}"
    );
    history.remember_cleared(1);
    let owned = pane
        .engine
        .owned_history()
        .expect("owned text")
        .expect("marked text");
    let carried = owned_to_carry(&history, 2, 0, owned);
    let carried: Vec<String> = carried
        .iter()
        .map(|line| history_owned::text(line))
        .collect();
    assert!(
        carried.iter().any(|line| line == "new output"),
        "{carried:?}"
    );
    assert!(
        !carried.iter().any(|line| line.contains("restored")),
        "{carried:?}"
    );
}

#[test]
fn wrapped_sources_keep_their_identity_after_resize_reconnect_and_clear() {
    let mut vt = VtEngine::with_scrollback(13, 32, SCROLLBACK).expect("engine");
    vt.feed_history(&restored_text(
        &["first-source has several wrapped rows".into()],
        &json!(1),
        "first",
        Some(1),
    ));
    vt.feed_history(&restored_text(
        &["second-source also wraps".into()],
        &json!(2),
        "second",
        Some(2),
    ));
    vt.feed(b"\x1b[H\x1b[2Knew program output\x1b[31;1H\x1b[2Kkeep another row");
    vt.resize(23, 30).expect("resize");
    let lines = owned(&mut vt);
    assert!(lines.iter().flatten().any(|span| span.source == Some(1)));
    assert!(lines.iter().flatten().any(|span| span.source == Some(2)));
    let saved = joined(&history_owned::keep(lines.clone(), |_| true));
    assert!(saved.contains("new program output"), "{saved:?}");
    assert!(saved.contains("keep another row"), "{saved:?}");
    assert!(!saved.contains("source"), "{saved:?}");

    let carried = history_owned::prepare(lines, 3, &[], 200);
    let mut next = VtEngine::with_scrollback(16, 45, SCROLLBACK).expect("engine");
    next.feed_history(&reconnect_owned(&carried, &reconnect_line("09:30"), 3));
    let mut history = HistoryWrites::default();
    history.remember_cleared(1);
    let kept = joined(&owned_to_carry(&history, 4, 0, owned(&mut next)));
    assert!(!kept.contains("first-source"), "{kept:?}");
    assert!(kept.contains("second-source"), "{kept:?}");
    assert!(kept.contains("new program output"), "{kept:?}");
}

fn owned(engine: &mut VtEngine) -> Lines {
    engine
        .owned_history()
        .expect("owned text")
        .expect("marked text")
}

fn joined(lines: &Lines) -> String {
    lines
        .iter()
        .map(|line| history_owned::text(line))
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn an_own_duplicate_stays_at_the_scrollback_limit_and_after_handoff() {
    let mut vt = VtEngine::with_scrollback(24, 25, 100_000).expect("engine");
    let imported = (0..12_000)
        .map(|n| format!("same line {n:04}"))
        .collect::<Vec<_>>();
    vt.feed_history(&restored_text(&imported, &json!(1), "scroll", Some(1)));
    vt.feed(b"same line 11999\r\nnew session line\r\n");
    let all = owned(&mut vt);
    assert!(!joined(&all).contains("restored history: #scroll"));
    assert!(
        all.iter()
            .flatten()
            .any(|span| span.source == Some(1) && span.text.contains("11999"))
    );
    assert_eq!(vt.hyperlink_at(0, 0).expect("link"), None);

    let replay = vt.history_replay().expect("handoff");
    assert!(replay.marked);
    let mut next = VtEngine::with_scrollback(24, 25, 100_000).expect("engine");
    next.feed_history(cell_history::adopt(&replay.text).expect("adopt").as_bytes());
    let mut history = HistoryWrites::default();
    history.remember_cleared(1);
    for screen in [all, owned(&mut next)] {
        assert_eq!(
            joined(&owned_to_carry(&history, 2, 0, screen)),
            "same line 11999\nnew session line"
        );
    }
}

#[test]
fn reconnect_history_respects_distinct_cell_owners() {
    let dir = crate::test_support::unique_dir("mixed-history-ownership");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let pane = rt
        .call("pane.new", json!({"argv": ["/bin/cat"]}))
        .expect("pane");
    let id = pane["session"].as_str().unwrap();
    let session = rt.get(id).expect("session");
    rt.history.gate.locked().remember_cleared(9);
    for (source, content) in [
        (8, "older-output"),
        (9, "cleared-output"),
        (10, "available-output"),
    ] {
        session.inject_history(restored_text(
            &[content.into()],
            &json!(1),
            &format!("owner-{source}"),
            Some(source),
        ));
    }
    session.inject_output(b"own-output\r\n".to_vec());
    rt.call(
        "session.wait",
        json!({
            "session": id, "contains": "own-output", "timeout_ms": 20_000
        }),
    )
    .expect("own output");

    let old = old_lines(&rt, id, &session).expect("reconnect history snapshot");
    let got = joined(&old.prepare(&rt, &rt.history.gate.locked()));
    assert!(
        !got.contains("cleared-output"),
        "cleared fixture output was kept"
    );
    for text in ["older-output", "available-output", "own-output"] {
        assert!(got.contains(text), "unaffected fixture output was removed");
    }
    rt.shutdown(std::time::Duration::from_secs(5));
}

#[test]
fn erased_history_still_produces_a_fresh_handoff_frame() {
    let mut vt = engine();
    let block = ["old-import".to_owned()];
    vt.feed_history(&restored_text(&block, &json!(1), "erased", Some(1)));
    let previous = vt.screen().expect("before erase");
    assert!(crate::runtime::screen_text(&previous).contains("old-import"));
    vt.feed(b"\x1b[H\x1b[2J\x1b[3Jfresh-own-output");
    let replay = vt
        .history_replay()
        .expect("fresh frame after imports are erased");
    assert!(!replay.marked);
    assert!(replay.text.contains("fresh-own-output"), "{}", replay.text);
    assert!(!replay.text.contains("old-import"), "{}", replay.text);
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
