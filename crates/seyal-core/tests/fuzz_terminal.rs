//! F17 fuzz: the terminal input path. Hostile output (random bytes, escape fragments, huge
//! parameters, invalid UTF-8, control strings, graphics payloads) fed to the real VT engine in
//! arbitrary read splits, interleaved with resizes, scrolls, keys, searches and reads. The engine
//! must not panic, the screen must stay consistent with its size, clipboard writes stay bounded
//! and memory stays within a budget.
//!
//! Replay and long runs: `docs/fuzzing.md`.
mod common;
mod fuzz_support;

use fuzz_support::{Rng, corpus, mutate, rss_bytes, run};
use seyal_core::engine::{
    api::{Engine, MAX_CLIPBOARD_BYTES, MAX_CLIPBOARD_QUEUE, Scroll},
    vt::VtEngine,
};
use seyal_protocol::screen_sync::b64_encode;

const SEGMENTS: usize = 24;

/// Resident memory is a property of the whole process, so the tests that measure it run one at
/// a time.
static MEMORY: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    MEMORY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn csi(rng: &mut Rng) -> Vec<u8> {
    const FINALS: &[u8] = b"@ABCDEFGHJKLMPSTXZ`abcdefghilmnpqrstuvwxyz{|}~";
    let mut s = b"\x1b[".to_vec();
    if rng.chance(1, 4) {
        s.push(*rng.pick(b"?<=>!"));
    }
    for i in 0..rng.below(12) {
        if i > 0 {
            s.push(*rng.pick(b";:"));
        }
        match rng.below(6) {
            0 => s.extend_from_slice(b"99999999999999999999999999"),
            1 => s.extend_from_slice(rng.below(70_000).to_string().as_bytes()),
            2 => {}
            _ => s.extend_from_slice(rng.below(260).to_string().as_bytes()),
        }
    }
    if rng.chance(1, 20) {
        // Thousands of parameters.
        s.extend(b"1;".repeat(rng.below(6000)));
    }
    if rng.chance(1, 8) {
        s.push(*rng.pick(b" !\"#$%&'()*+,-./"));
    }
    if !rng.chance(1, 12) {
        s.push(*rng.pick(FINALS));
    }
    s
}

fn osc(rng: &mut Rng) -> Vec<u8> {
    const NUMS: &[&str] = &[
        "0",
        "1",
        "2",
        "4",
        "7",
        "8",
        "9",
        "10",
        "11",
        "12",
        "52",
        "104",
        "133",
        "777",
        "99",
        "1337",
        "7501",
        "99999999999",
    ];
    let mut s = b"\x1b]".to_vec();
    s.extend_from_slice(rng.pick(NUMS).as_bytes());
    s.push(b';');
    if rng.chance(1, 3) {
        s.extend_from_slice(b"c;");
    }
    let n = [0, 4, 100, 5_000, 80_000, 1_500_000][rng.below(6)];
    match rng.below(4) {
        0 => s.extend(rng.bytes(n.min(3000))),
        1 => s.extend_from_slice(b64_encode(&rng.bytes(n.min(200_000))).as_bytes()),
        2 => s.extend(std::iter::repeat_n(b'a', n)),
        _ => s.extend_from_slice(b"?"),
    }
    match rng.below(4) {
        0 => s.push(0x07),
        1 => s.extend_from_slice(b"\x1b\\"),
        2 => s.push(0x9c),
        _ => {} // never terminated
    }
    s
}

/// A placement size, up to the largest the protocol can say (ENG-03).
fn geometry(rng: &mut Rng) -> u64 {
    match rng.below(5) {
        0 => rng.below(100_000) as u64,
        1 => u64::from(u32::MAX),
        2 => u64::from(u32::MAX) - rng.below(3) as u64,
        3 => 1 << rng.below(33),
        _ => rng.below(300) as u64,
    }
}

/// A valid one-pixel image, then placements of it with sizes, source rectangles and offsets
/// from nothing up to `u32::MAX`, as the engine would walk them row by row (ENG-03).
fn placements(rng: &mut Rng) -> Vec<u8> {
    let mut s = b"\x1b_Ga=t,f=24,s=1,v=1,i=9;/wAA\x1b\\".to_vec();
    for _ in 0..rng.range(1, 4) {
        let mut keys = format!("a={},i=9", rng.pick(&["p", "T"]));
        for key in ["r", "c", "w", "h", "X", "Y"] {
            if rng.chance(2, 3) {
                keys += &format!(",{key}={}", geometry(rng));
            }
        }
        if rng.chance(1, 4) {
            keys += &format!(",z={},U={}", rng.below(5) as i64 - 2, rng.below(2));
        }
        s.extend_from_slice(format!("\x1b_G{keys}\x1b\\").as_bytes());
    }
    s
}

fn graphics(rng: &mut Rng) -> Vec<u8> {
    let (w, h) = (
        *rng.pick(&[0u64, 1, 8, 100, 20_000, u32::MAX as u64]),
        *rng.pick(&[0u64, 1, 8, 100, 20_000, u32::MAX as u64]),
    );
    let keys = format!(
        "a={},f={},s={w},v={h},i={},m={},c={},r={},t={}",
        rng.pick(&["T", "t", "p", "d", "q", "x", "f", "a", "c"]),
        rng.pick(&["24", "32", "100", "7"]),
        rng.below(5),
        rng.below(2),
        geometry(rng),
        geometry(rng),
        rng.pick(&["d", "f", "t", "s"]),
    );
    let payload = b64_encode(&rng.bytes_upto(4000));
    let mut s = format!("\x1b_G{keys};{payload}").into_bytes();
    // Mostly ended; sometimes cancelled, or ended by a raw C1 byte.
    s.extend_from_slice(rng.pick(&[
        b"\x1b\\".as_slice(),
        b"\x1b\\",
        b"\x1b\\",
        b"\x18",
        b"\x1a",
        b"\x9c",
    ]));
    s
}

/// An OSC whose capture the engine would keep growing: OSC 52, 66, 72, 99, 5522 or 7501, many
/// MiB, usually never terminated (ENG-06).
fn long_osc(rng: &mut Rng) -> Vec<u8> {
    let mut s = format!(
        "\x1b]{};",
        rng.pick(&["52", "66", "72", "99", "5522", "7501"])
    )
    .into_bytes();
    s.extend(std::iter::repeat_n(
        *rng.pick(b"aA=;:/"),
        rng.range(1 << 16, 6 << 20),
    ));
    if rng.chance(1, 4) {
        s.extend_from_slice(rng.pick(&[b"\x07".as_slice(), b"\x1b\\".as_slice()]));
    }
    s
}

/// A chunked raw or zlib load with more data than the image storage holds (VTX-02), or a
/// smaller one, whole or abandoned halfway.
fn chunked_load(rng: &mut Rng) -> Vec<u8> {
    let chunk = rng.range(100_000, 1_000_000) / 4 * 4;
    let total = rng.range(1 << 20, 72 << 20);
    let first = format!(
        "a={},f={},s={},v={},i={},o={},m=1",
        rng.pick(&["t", "T"]),
        rng.pick(&["24", "32"]),
        rng.pick(&[1, 8, 4096, 100_000]),
        rng.pick(&[1, 8, 4096, 100_000]),
        rng.range(1, 3),
        rng.pick(&["z", "", "z"]),
    );
    let body = "A".repeat(chunk);
    let mut s = Vec::new();
    for n in 0..total / chunk + 1 {
        let keys = if n == 0 { first.as_str() } else { "m=1" };
        s.extend_from_slice(format!("\x1b_G{keys};{body}\x1b\\").as_bytes());
    }
    if !rng.chance(1, 4) {
        s.extend_from_slice(format!("\x1b_Gm=0;{}\x1b\\", &body[..8]).as_bytes());
    }
    s
}

/// Wide and emoji characters ending at the right margin, each followed by the text-presentation
/// selector, with grapheme clustering (mode 2027) on; the selector is also split off by the
/// stream's own read splits (ENG-01).
fn selector_at_the_margin(rng: &mut Rng) -> Vec<u8> {
    let mut s = b"\x1b[?2027h\x1b[1;1H".to_vec();
    for _ in 0..rng.range(1, 40) {
        s.extend(std::iter::repeat_n(b'a', rng.below(200)));
        s.extend_from_slice(
            rng.pick(&[
                "\u{65e5}",
                "\u{1f600}",
                "\u{2764}",
                "\u{231a}",
                "x",
                "\u{1f468}\u{200d}\u{1f469}",
            ])
            .as_bytes(),
        );
        for _ in 0..rng.range(1, 3) {
            s.extend_from_slice("\u{fe0e}".as_bytes());
        }
        // The cursor on the wide cell itself: wraparound off, margins, a restored cursor.
        match rng.below(8) {
            0 => s.extend_from_slice(b"\x1b[?7l"),
            1 => s.extend_from_slice(format!("\x1b[?69h\x1b[1;{}s", rng.range(2, 12)).as_bytes()),
            2 => s.extend_from_slice(b"\x1b7"),
            3 => s.extend_from_slice(b"\x1b8"),
            4 => s.extend_from_slice(format!("\x1b[{}G", rng.range(1, 12)).as_bytes()),
            5 => s.extend_from_slice(b"\x1b[?2027h"),
            6 => s.extend_from_slice(b"\r\n"),
            _ => {}
        }
    }
    s
}

fn segment(rng: &mut Rng) -> Vec<u8> {
    match rng.below(18) {
        17 => selector_at_the_margin(rng),
        16 if rng.chance(1, 300) => chunked_load(rng),
        16 => b"\x1b_Ga=t,f=24,s=1,v=1,i=1,m=1;AAAA\x1b\\\x1b_Gm=1;AAAA\x1b\\".to_vec(),
        15 => placements(rng),
        14 if rng.chance(1, 40) => long_osc(rng),
        14 => b"\x1b]66;n=2;x\x07\x1b]5522;type=read\x07\x1b]72;a\x1b\\".to_vec(),
        0 => rng.bytes_upto(300),
        1 => csi(rng),
        2 => csi(rng),
        3 | 4 => osc(rng),
        5 => graphics(rng),
        6 => b"\xc0\xaf\xe0\x80\x80\xf8\x88\x80\x80\x80\xff\xfe\xed\xa0\x80\xf4\x90\x80\x80".to_vec(),
        7 => "plain \u{65e5}\u{672c}\u{8a9e} e\u{301}\u{301}\u{301} \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{202e}\u{200b}\r\n".into(),
        8 => b"\x1bP1$r".iter().copied().chain(rng.bytes_upto(40)).chain(*b"\x1b\\").collect(),
        9 => b"\x1bP0;1;0q".iter().copied().chain(b"#0;2;0;0;0~".repeat(rng.below(500))).chain(*b"\x1b\\").collect(),
        10 => (0..rng.below(2000)).map(|_| *rng.pick(b"\r\n\t\x08\x0b\x0c\x0e\x0f\x1b")).collect(),
        11 => vec![0x1b, *rng.pick(b"cEHMNOZ78=>D")],
        12 => b"\x1b[?1049h\x1b[2J\x1b[?1049l\x1b[?2004h\x1b[?1000;1006h\x1b[?25l\x1bc".to_vec(),
        _ => b"hello world\r\n".repeat(rng.below(200)),
    }
}

/// `scripts/fuzz.sh` names the optimize mode it built the engine in; the linked engine must say the
/// same, or a campaign would run without the safety checks it is meant to have.
#[test]
fn the_linked_engine_has_the_mode_the_campaign_asked_for() {
    let mode = seyal_core::engine::vt::engine_optimize_mode().expect("engine mode");
    eprintln!("terminal engine: {mode}");
    if let Ok(expected) = std::env::var("SEYAL_ENGINE_EXPECT") {
        assert_eq!(mode, expected);
    }
}

fn stream(rng: &mut Rng) -> Vec<u8> {
    (0..rng.range(1, SEGMENTS))
        .flat_map(|_| segment(rng))
        .collect()
}

fn invariants(e: &mut VtEngine, cols: u16, rows: u16, fed: usize) {
    let s = e.screen().expect("screen() must not fail");
    assert_eq!(s.rows.len(), usize::from(rows), "row count");
    assert_eq!(s.wrapped.len(), s.rows.len(), "wrapped flags");
    assert_eq!(s.cols, cols);
    for (y, r) in s.rows.iter().enumerate() {
        assert!(
            r.len() <= usize::from(cols),
            "row {y} has {} cells for {cols} columns",
            r.len()
        );
    }
    if let Some(c) = s.cursor {
        assert!(
            c.x < cols.max(1) && c.y < rows.max(1),
            "cursor {c:?} outside {cols}x{rows}"
        );
    }
    assert!(s.scroll.offset <= s.scroll.history, "scroll {:?}", s.scroll);
    assert!(s.title.chars().count() <= 200 && !s.title.chars().any(char::is_control));
    let clip = e.take_clipboard();
    assert!(
        clip.len() <= MAX_CLIPBOARD_QUEUE,
        "{} clipboard writes queued",
        clip.len()
    );
    assert!(
        clip.iter()
            .all(|c| !c.is_empty() && c.len() <= MAX_CLIPBOARD_BYTES)
    );
    let replies = e.take_replies();
    assert!(
        replies.len() <= 64 * fed + 4096,
        "{} reply bytes to {fed} input bytes",
        replies.len()
    );
    let _ = (e.take_bell(), e.take_status());
}

/// One engine, one byte stream, split into reads by `split`, with operations in between.
fn check_stream(bytes: &[u8], split: u64) {
    let mut rng = Rng::new(split);
    let (mut cols, mut rows) = (rng.range(1, 200) as u16, rng.range(1, 60) as u16);
    let mut e = VtEngine::with_scrollback(cols, rows, 1 << 20).expect("engine");
    if rng.chance(1, 2) {
        e.set_cell_size(rng.range(1, 30) as u32, rng.range(1, 60) as u32)
            .expect("cell size");
    }
    let mut at = 0;
    while at < bytes.len() {
        let top = [1, 7, 64, 4096, 1 << 16][rng.below(5)];
        let n = rng.range(1, top).min(bytes.len() - at);
        e.feed(&bytes[at..at + n]);
        at += n;
        match rng.below(12) {
            0 => {
                (cols, rows) = (rng.range(1, 250) as u16, rng.range(1, 80) as u16);
                e.resize(cols, rows).expect("resize");
            }
            1 => e.scroll(*rng.pick(&[
                Scroll::Lines(-5),
                Scroll::Lines(i32::MIN),
                Scroll::Lines(i32::MAX),
                Scroll::Pages(-2),
                Scroll::Top,
                Scroll::Bottom,
            ])),
            2 => {
                let _ = e.search("a", false, 50);
                let _ = e.history_text(
                    rng.below(100) as u64,
                    rng.below(200),
                    rng.chance(1, 2),
                    rng.chance(1, 2),
                );
            }
            3 => {
                let _ = e.hyperlink_at(rng.below(300) as u16, rng.below(100) as u16);
                let _ = e.selected_text();
            }
            4 => {
                let _ = e.encode_paste(&String::from_utf8_lossy(&rng.bytes_upto(300)));
            }
            _ => {}
        }
        invariants(&mut e, cols, rows, at);
    }
}

/// Resident memory may not grow past this over the whole run: scrollback and image storage are
/// capped per engine, and engines are dropped between cases.
const RSS_GROWTH_BUDGET: u64 = 768 << 20;

#[test]
fn hostile_output_never_panics_and_keeps_the_screen_consistent() {
    let _serial = one_at_a_time();
    for (name, bytes) in corpus("terminal_stream") {
        check_stream(&bytes, bytes.len() as u64);
        eprintln!("corpus {name}: ok");
    }
    let before = rss_bytes();
    run("terminal_stream", 250, |c| {
        let mut bytes = stream(&mut c.rng);
        if c.rng.chance(1, 4) {
            mutate(&mut c.rng, &mut bytes);
        }
        c.record(&bytes);
        let split = c.rng.next();
        check_stream(&bytes, split);
    });
    let grew = rss_bytes().saturating_sub(before);
    assert!(
        grew <= RSS_GROWTH_BUDGET,
        "resident memory grew {} MiB (budget {} MiB)",
        grew >> 20,
        RSS_GROWTH_BUDGET >> 20
    );
}

/// ENG-06: an OSC that never ends may not make the engine hold what it is sent.
#[test]
fn an_open_osc_capture_stays_bounded() {
    let _serial = one_at_a_time();
    let chunk = vec![b'a'; 1 << 20];
    for number in ["52", "66", "72", "99", "5522", "7501"] {
        let mut e = VtEngine::with_scrollback(80, 24, 1 << 20).expect("engine");
        let before = rss_bytes();
        e.feed(format!("\x1b]{number};").as_bytes());
        for _ in 0..96 {
            e.feed(&chunk);
        }
        let grew = rss_bytes().saturating_sub(before);
        assert!(grew < 48 << 20, "OSC {number}: grew {} MiB", grew >> 20);
        // The real terminator ends it, and the pane works.
        e.feed(b"\x07\r\nstill alive\r\n");
        let screen = e.screen().unwrap();
        assert!(
            screen.rows.iter().any(|r| r
                .iter()
                .map(|c| c.text.as_str())
                .collect::<String>()
                .starts_with("still alive")),
            "OSC {number}: the text after the terminator is missing"
        );
        let _ = e.take_clipboard();
    }
}

/// VTX-02: a chunked image load may not make the engine hold more than the image storage.
#[test]
fn a_chunked_image_load_stays_inside_the_image_storage() {
    let _serial = one_at_a_time();
    let chunk = format!("\x1b_Gm=1;{}\x1b\\", "A".repeat(1_000_000)).into_bytes();
    for compression in ["", ",o=z"] {
        let mut e = VtEngine::with_scrollback(80, 24, 1 << 20).expect("engine");
        let before = rss_bytes();
        e.feed(format!("\x1b_Ga=t,f=24,s=1,v=1,i=9,m=1{compression};AAAA\x1b\\").as_bytes());
        for _ in 0..300 {
            e.feed(&chunk);
        }
        let grew = rss_bytes().saturating_sub(before);
        assert!(
            // Held: the 64 MiB of data and the copy a growing buffer makes (about 210 MiB
            // measured with the filter, 686 MiB without it).
            grew < 300 << 20,
            "load{compression}: grew {} MiB",
            grew >> 20
        );
        e.feed(b"\x1b_Gm=0;AAAA\x1b\\\r\nok\r\n");
        assert!(e.screen().is_ok());
    }
}

#[test]
fn clipboard_writes_decode_exactly_or_are_dropped() {
    run("terminal_osc52", 600, |c| {
        let mut e = VtEngine::new(80, 24).expect("engine");
        let rounds = c.rng.range(1, 12);
        let mut all = Vec::new();
        for _ in 0..rounds {
            let rng = &mut c.rng;
            let kind = rng.below(5);
            let text: String = match kind {
                0 => String::new(),
                1 => rng.string_upto(
                    &['a', 'Z', ' ', '\n', '\u{e9}', '\u{65e5}', '\u{1f600}'],
                    200,
                ),
                // Past the per-write ceiling.
                2 if rng.chance(1, 8) => "x".repeat(MAX_CLIPBOARD_BYTES + rng.below(10)),
                _ => rng.string_upto(&['q', 'r'], 5000),
            };
            let (payload, valid) = match rng.below(4) {
                0 => (b64_encode(&rng.bytes_upto(50)), false), // arbitrary bytes: may not be UTF-8
                1 => ("?".to_owned(), false),
                2 => {
                    let mut p = b64_encode(text.as_bytes()).into_bytes();
                    mutate(rng, &mut p);
                    (String::from_utf8_lossy(&p).into_owned(), false)
                }
                _ => (b64_encode(text.as_bytes()), true),
            };
            let target = *rng.pick(&["c", "p", "s", "", "cp"]);
            let end: &[u8] = rng.pick(&[b"\x07".as_slice(), b"\x1b\\".as_slice()]);
            let mut seq = format!("\x1b]52;{target};{payload}").into_bytes();
            seq.extend_from_slice(end);
            all.extend_from_slice(&seq);
            let split = rng.below(seq.len() + 1);
            e.feed(&seq[..split]);
            e.feed(&seq[split..]);
            let got = e.take_clipboard();
            assert!(got.len() <= MAX_CLIPBOARD_QUEUE);
            assert!(
                got.iter()
                    .all(|g| !g.is_empty() && g.len() <= MAX_CLIPBOARD_BYTES)
            );
            if valid
                && !text.is_empty()
                && text.len() <= MAX_CLIPBOARD_BYTES
                && matches!(target, "c" | "")
            {
                assert_eq!(
                    got,
                    std::slice::from_ref(&text),
                    "a valid clipboard write must arrive exactly"
                );
            }
            if payload == "?" || (valid && text.len() > MAX_CLIPBOARD_BYTES) {
                assert!(
                    got.is_empty(),
                    "a read request or an oversized write must not queue text"
                );
            }
            c.record(&all);
        }
    });
}

#[test]
fn fed_forever_memory_stays_bounded() {
    let _serial = one_at_a_time();
    // A long stream of line output and images with small history limits: resident memory
    // reaches a plateau (the budget is far above the per-engine caps, far below a leak).
    let before = rss_bytes();
    let mut rng = Rng::new(fuzz_support::DEFAULT_SEED);
    let mut e = VtEngine::with_scrollback(100, 30, 1 << 20).expect("engine");
    for i in 0..6_000 {
        e.feed(&b"line of output with some width to it 0123456789\r\n".repeat(50));
        if i % 50 == 0 {
            e.feed(&graphics(&mut rng));
            e.feed(&osc(&mut rng));
        }
    }
    let s = e.screen().unwrap();
    assert!(
        s.scroll.history < 3_000_000,
        "history is capped: {:?}",
        s.scroll
    );
    let grew = rss_bytes().saturating_sub(before);
    assert!(
        grew <= RSS_GROWTH_BUDGET,
        "resident memory grew {} MiB",
        grew >> 20
    );
}
