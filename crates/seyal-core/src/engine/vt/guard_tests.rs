use super::*;

const GRID: Geometry = Geometry {
    cols: 80,
    rows: 24,
    cell: (10, 20),
};

/// Everything the engine would receive for these reads, with nothing left held.
fn through(reads: &[&[u8]]) -> Vec<u8> {
    let mut guard = Guard::default();
    let mut out = Vec::new();
    for read in reads {
        out.extend_from_slice(guard.filter(read, GRID));
    }
    out
}

#[test]
fn the_text_presentation_selector_is_removed() {
    assert_eq!(
        through(&["a\u{2764}\u{fe0e}b".as_bytes()]),
        "a\u{2764}b".as_bytes()
    );
    assert_eq!(through(&["\u{fe0e}\u{fe0e}".as_bytes()]), b"");
}

#[test]
fn a_selector_split_at_any_point_is_still_removed() {
    let all = "x\u{65e5}\u{fe0e}y".as_bytes();
    for cut in 0..=all.len() {
        for cut2 in cut..=all.len() {
            let got = through(&[&all[..cut], &all[cut..cut2], &all[cut2..]]);
            assert_eq!(got, "x\u{65e5}y".as_bytes(), "cuts {cut}, {cut2}");
        }
    }
}

#[test]
fn near_misses_pass_through_unchanged() {
    // U+FE0F (emoji selector) and other characters starting with the same byte.
    for text in [
        "\u{fe0f}",
        "\u{ff21}\u{ff22}",
        "\u{fe0d}\u{fe00}",
        "\u{feff}",
    ] {
        assert_eq!(through(&[text.as_bytes()]), text.as_bytes(), "{text:?}");
    }
    let broken: &[&[u8]] = &[b"\xef\xef\xb8\x8e", b"\xef\xb8\xef\xb8\x8ez", b"\xef\xb8"];
    assert_eq!(through(&broken[..1]), b"\xef");
    assert_eq!(through(&broken[1..2]), b"\xef\xb8z");
    // An unfinished tail is held until the stream goes on.
    assert_eq!(through(&broken[2..]), b"");
    assert_eq!(through(&[b"\xef\xb8", b"a"]), b"\xef\xb8a");
}

#[test]
fn unaffected_input_is_not_copied() {
    let mut guard = Guard::default();
    let input = b"plain text, no escapes";
    assert!(std::ptr::eq(
        guard.filter(input, GRID).as_ptr(),
        input.as_ptr()
    ));
    // Escape sequences that are not strings are not copied either.
    let input = b"\x1b[31mred\x1b[0m \x1b(B\x1b\x1b7 \x1bP1$r\x1b\\ text";
    assert!(std::ptr::eq(
        guard.filter(input, GRID).as_ptr(),
        input.as_ptr()
    ));
}

fn osc_bytes(number: &str, body: usize) -> Vec<u8> {
    let mut v = format!("\x1b]{number};").into_bytes();
    v.extend(std::iter::repeat_n(b'a', body));
    v
}

#[test]
fn an_unterminated_osc_is_ended_after_its_cap_and_the_rest_dropped() {
    // ENG-06.
    for number in ["66", "72", "99", "7501"] {
        for read in [1000, 65_536, 1 << 20] {
            let mut guard = Guard::default();
            let all = osc_bytes(number, 4 << 20);
            let mut out = Vec::new();
            for chunk in all.chunks(read) {
                out.extend_from_slice(guard.filter(chunk, GRID));
            }
            let st = out.windows(2).filter(|w| w == b"\x1b\\").count();
            assert_eq!(st, 1, "{number}/{read}: one injected ST");
            assert!(
                out.len() < OSC_CAP + 64,
                "{number}/{read}: {} bytes",
                out.len()
            );
            // The real terminator ends the drop, BEL is swallowed, and text goes on.
            let after = guard.filter(b"\x07tail \x1b[0mmore", GRID).to_vec();
            assert_eq!(after, b"tail \x1b[0mmore", "{number}/{read}");
        }
    }
}

#[test]
fn osc_52_keeps_room_for_the_largest_clipboard_write() {
    let mut guard = Guard::default();
    let write = format!("\x1b]52;c;{}\x07x", "A".repeat(MAX_CLIPBOARD_BYTES / 3 * 4));
    assert_eq!(guard.filter(write.as_bytes(), GRID), write.as_bytes());
    let mut open = osc_bytes("52", 2 * OSC52_CAP);
    open.extend_from_slice(b"\x1b\\z");
    let mut out = Vec::new();
    for chunk in open.chunks(4096) {
        out.extend_from_slice(guard.filter(chunk, GRID));
    }
    assert!(out.len() < OSC52_CAP + 64);
    assert!(out.ends_with(b"\x1b\\z"));
}

#[test]
fn other_and_closed_sequences_pass_unchanged() {
    let mut guard = Guard::default();
    // A title is not capped here (the engine bounds it); a closed OSC 66 at the cap is fine.
    let mut input = osc_bytes("0", 3 * OSC_CAP);
    input.extend_from_slice(b"\x07");
    // The cap counts everything after the command number, the first `;` included.
    input.extend_from_slice(&osc_bytes("66", OSC_CAP - 1));
    input.extend_from_slice(b"\x1b\\\x1b[31mred\x1b]7;file:///x\x07\x1b(B\x1b");
    let mut out = Vec::new();
    for chunk in input.chunks(777) {
        out.extend_from_slice(guard.filter(chunk, GRID));
    }
    // An ESC goes on at once: the engine is in its escape state from then on.
    assert_eq!(out, input);
    assert_eq!(guard.filter(b"c", GRID), b"c");
}

#[test]
fn a_sequence_cut_at_any_point_gives_the_same_bytes() {
    let mut input = b"a\x1b]66;".to_vec();
    input.extend(std::iter::repeat_n(b'x', OSC_CAP + 10));
    input.extend_from_slice(b"\x1b\\b\x1b]0;t\x07\x1b[1mc\x1b]52;c;QQ==\x07");
    let whole = through(&[&input]);
    for read in [1, 2, 3, 5, 13, 1000] {
        let reads: Vec<&[u8]> = input.chunks(read).collect();
        assert_eq!(through(&reads), whole, "reads of {read}");
    }
}

/// What the engine receives for one graphics command given in one read.
fn command(control: &str, grid: Geometry) -> String {
    let mut guard = Guard::default();
    let input = format!("\x1b_G{control};AAAA\x1b\\");
    String::from_utf8(guard.filter(input.as_bytes(), grid).to_vec()).unwrap()
}

#[test]
fn placement_geometry_is_cut_down_to_the_grid() {
    // ENG-03: r=4294967295 kept the engine busy for billions of steps.
    let got = command(
        "a=T,i=1,r=4294967295,c=99999999999999,X=4294967295,Y=4294967295",
        GRID,
    );
    assert_eq!(got, "\x1b_Ga=T,i=1,r=24,c=80,X=10,Y=20;AAAA\x1b\\");
    let got = command("a=p,w=4294967295,h=4294967295,z=-5,C=1", GRID);
    assert_eq!(got, "\x1b_Ga=p,w=800,h=480,z=-5,C=1;AAAA\x1b\\");
    // A value inside the grid is kept as written, and so are other keys and a single character.
    let kept = "a=T,f=100,i=7,p=3,c=80,r=24,x=5,y=6,w=100,h=100,X=3,Y=4,C=0,m=1,q=2,t=d,o=z,U=1";
    assert_eq!(command(kept, GRID), format!("\x1b_G{kept};AAAA\x1b\\"));
    // Without a known cell size the pixel keys have loose limits, and the cell keys the grid's.
    let unknown = Geometry {
        cell: (0, 0),
        ..GRID
    };
    let got = command("r=4294967295,h=4294967295,Y=4294967295", unknown);
    assert_eq!(got, "\x1b_Gr=24,h=16777216,Y=65536;AAAA\x1b\\");
}

#[test]
fn a_graphics_command_cut_anywhere_gives_the_same_bytes() {
    let input =
        b"x\x1b_Ga=T,r=999999999,c=5,i=2;QUJD\x1b\\y\x1b_Gq=1\x1b\\z\x1b_Hother\x1b\\".as_slice();
    let want = through(&[input]);
    assert_eq!(
        String::from_utf8_lossy(&want),
        "x\x1b_Ga=T,r=24,c=5,i=2;QUJD\x1b\\y\x1b_Gq=1\x1b\\z\x1b_\x1b\\"
    );
    for read in [1, 2, 3, 7, 16] {
        let reads: Vec<&[u8]> = input.chunks(read).collect();
        assert_eq!(through(&reads), want, "reads of {read}");
    }
}

#[test]
fn an_oversized_graphics_header_is_dropped_whole() {
    let mut guard = Guard::default();
    let mut input = b"a\x1b_Gi=1".to_vec();
    input.extend(std::iter::repeat_n(b'q', 100_000));
    input.extend_from_slice(b";payload\x1b\\b");
    let mut out = Vec::new();
    for chunk in input.chunks(999) {
        out.extend_from_slice(guard.filter(chunk, GRID));
    }
    assert_eq!(out, b"a\x1b_\x1b\\b");
}

/// One chunk of a direct raw load: `first` carries the keys that describe it.
fn load_chunk(keys: &str, base64_bytes: usize) -> Vec<u8> {
    let mut v = format!("\x1b_G{keys};").into_bytes();
    v.extend(std::iter::repeat_n(b'A', base64_bytes));
    v.extend_from_slice(b"\x1b\\");
    v
}

/// Drops what a refused command leaves behind: an empty string, `ESC _` and `ESC \`, which the
/// engine ignores.
fn without_st(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let empty_apc = bytes[at..].starts_with(b"\x1b_") && bytes.get(at + 2) != Some(&b'G');
        if empty_apc || bytes[at..].starts_with(b"\x1b\\") {
            at += 2;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

#[test]
fn a_chunked_load_is_refused_beyond_the_image_storage() {
    // VTX-02: the engine would hold up to 400 MB of a load outside the 64 MiB limit.
    let chunk = 1_000_000;
    let mut guard = Guard::default();
    let mut forwarded = 0u64;
    let mut out = Vec::new();
    for n in 0..120 {
        let keys = if n == 0 {
            "a=t,f=24,s=1,v=1,i=9,m=1"
        } else {
            "m=1"
        };
        out.clear();
        out.extend_from_slice(guard.filter(&load_chunk(keys, chunk), GRID));
        forwarded += out.len() as u64;
    }
    out.clear();
    out.extend_from_slice(guard.filter(&load_chunk("m=0", chunk), GRID));
    forwarded += out.len() as u64;
    // 64 MiB decoded is about 89.5 MB of base64; one chunk may overshoot it.
    assert!(
        forwarded < IMAGE_STORAGE / 3 * 4 + 2 * chunk as u64,
        "{forwarded}"
    );
    assert!(
        forwarded > IMAGE_STORAGE / 3 * 4 - 2 * chunk as u64,
        "{forwarded}"
    );
}

#[test]
fn a_refused_load_is_cancelled_in_the_engine_once_and_the_next_load_is_untouched() {
    let chunk = 1_000_000;
    let mut guard = Guard::default();
    let mut all = Vec::new();
    for n in 0..100 {
        let keys = if n == 0 {
            "a=t,f=24,s=1,v=1,i=9,m=1"
        } else {
            "m=1"
        };
        all.extend_from_slice(guard.filter(&load_chunk(keys, chunk), GRID));
    }
    all.extend_from_slice(guard.filter(&load_chunk("m=0", chunk), GRID));
    assert_eq!(count(&all, CANCEL), 1, "cancelled once");
    let at = all.windows(CANCEL.len()).position(|w| w == CANCEL).unwrap();
    let after = without_st(&all[at + CANCEL.len()..]);
    assert_eq!(
        after, b"",
        "nothing of the refused chunks follows the cancel"
    );
    // A fresh load goes through as written.
    let next = load_chunk("a=T,f=24,s=1,v=1,i=5", 4);
    assert_eq!(guard.filter(&next, GRID), next.as_slice());
}

#[test]
fn a_load_that_claims_more_pixels_than_the_storage_holds_is_dropped_whole() {
    for keys in [
        "a=t,f=24,s=100000,v=100000,i=1,m=1",
        "a=T,f=32,s=4294967295,v=4294967295,i=1,m=1",
        "a=t,f=32,s=8192,v=2049,i=1,o=z,m=1",
    ] {
        let mut guard = Guard::default();
        let chunks = [
            load_chunk(keys, 1000),
            load_chunk("m=1", 1000),
            load_chunk("m=0", 4),
        ];
        let out: Vec<u8> = chunks
            .iter()
            .flat_map(|c| guard.filter(c, GRID).to_vec())
            .collect();
        assert_eq!(without_st(&out), b"", "{keys}");
        // The load is over: the next command is untouched.
        let next = load_chunk("a=t,f=24,s=1,v=1,i=2", 4);
        assert_eq!(guard.filter(&next, GRID), next.as_slice(), "{keys}");
    }
}

#[test]
fn loads_inside_the_storage_and_other_formats_pass_unchanged() {
    let mut guard = Guard::default();
    for keys in [
        "a=t,f=32,s=4096,v=4096,i=1",
        "a=T,f=100,i=1,m=1",
        "a=t,f=24,s=4294967295,v=4294967295,t=f,i=1",
        "a=p,i=1",
        "a=q,i=31,s=100000,v=100000,f=24",
    ] {
        let cmd = load_chunk(keys, 8);
        assert_eq!(guard.filter(&cmd, GRID), cmd.as_slice(), "{keys}");
        let end = load_chunk("m=0", 4);
        guard.filter(&end, GRID);
    }
}

#[test]
fn a_transfer_split_into_any_reads_gives_the_same_bytes() {
    let mut input = Vec::new();
    input.extend(load_chunk("a=t,f=24,s=1,v=1,i=9,m=1", 40_000));
    for _ in 0..30 {
        input.extend(load_chunk("m=1", 40_000));
    }
    input.extend(load_chunk("m=0", 8));
    let mut small = Guard::default();
    // Same stream with a limit this input crosses is covered above; here nothing is refused.
    let whole = small.filter(&input, GRID).to_vec();
    assert_eq!(whole, input);
    for read in [1, 3, 4097] {
        let reads: Vec<&[u8]> = input.chunks(read).collect();
        assert_eq!(through(&reads), whole, "reads of {read}");
    }
}

#[test]
fn a_malformed_graphics_command_is_not_passed_on() {
    // Found by the fuzzer under ReleaseSafe: `r=` with a stray non-ASCII byte before the digits
    // made the engine spin and then overflow.
    for control in [
        "a=p,i=9,r=\u{98}4294967294",
        "a=p,i=9,r=\u{ff}1",
        "a=p,i=9,r=12x",
        "a=p,i=9,,r=1",
        "a=p,i=9,r=",
        "a=p,i=9,rr=1",
        "a=p,i=9,r=-1",
        "a=p,i=9,=1",
        "a=p,i=9,1=1",
        "a=p,i=9;x=1",
    ] {
        let mut guard = Guard::default();
        let cmd = format!("a\x1b_G{control};AAAA\x1b\\b");
        let out = guard.filter(cmd.as_bytes(), GRID).to_vec();
        let kept = without_st(&out);
        assert!(
            kept == b"ab" || control == "a=p,i=9;x=1",
            "{control:?} gave {:?}",
            String::from_utf8_lossy(&out)
        );
    }
    // A header with no keys and the signed keys are fine.
    let ok = "\x1b_G;AAAA\x1b\\\x1b_Gz=-2,H=-1,i=3,C=1,a=T\x1b\\";
    let mut guard = Guard::default();
    assert_eq!(guard.filter(ok.as_bytes(), GRID), ok.as_bytes());
}

#[test]
fn a_malformed_chunk_ends_the_load_it_may_belong_to() {
    let mut guard = Guard::default();
    let mut all = Vec::new();
    all.extend(guard.filter(&load_chunk("a=t,f=24,s=1,v=1,i=9,m=1", 8), GRID));
    all.extend(guard.filter(&load_chunk("m=1,r=\u{ff}1", 8), GRID));
    all.extend(guard.filter(&load_chunk("m=1", 8), GRID));
    all.extend(guard.filter(&load_chunk("m=0", 8), GRID));
    // The engine held the first chunk: it is cancelled once, and the later chunks are refused.
    assert_eq!(count(&all, CANCEL), 1);
    assert_eq!(count(&all, b"m=1;"), 1);
}

#[test]
fn only_a_graphics_command_goes_through_an_apc_sos_or_pm_string() {
    // The engine starts its graphics reader for ESC X and ESC ^ as for ESC _, and skips
    // non-ASCII bytes before the `G`: with a placement of X=4294967295 any of these overflowed it
    // (found by `fuzz_terminal` under ReleaseSafe, case 0x12c58571f754c8ea).
    for intro in ["_", "X", "^"] {
        for junk in [
            "", "\u{e9}", "\u{d5}", "\u{ff}", " ", "H", "25a1;", "\u{9f}",
        ] {
            let mut guard = Guard::default();
            let input = format!("a\x1b{intro}{junk}Ga=p,i=9,X=4294967295;AAAA\x1b\\b");
            let out = guard.filter(input.as_bytes(), GRID).to_vec();
            let out = String::from_utf8_lossy(&out);
            assert!(!out.contains("4294967295"), "{intro:?} {junk:?}: {out:?}");
        }
        let mut guard = Guard::default();
        let input = format!("a\x1b{intro}Gi=1,X=4294967295;AAAA\x1b\\b");
        let out = guard.filter(input.as_bytes(), GRID).to_vec();
        assert_eq!(out, format!("a\x1b{intro}Gi=1,X=10;AAAA\x1b\\b").as_bytes());
    }
}

#[test]
fn a_dropped_string_still_ends_an_open_osc_in_the_engine() {
    // fuzz_terminal case 0x246abe5c6b9686f5: an ESC inside an OSC 52 ends it for the engine, and
    // the `X` after it starts a string the guard drops. If the engine never saw that ESC, the
    // BEL later would end the OSC and deliver a payload that was already cut.
    let mut guard = Guard::default();
    let out = guard.filter(b"\x1b]52;;QUJD\x1bXjunk\x07z", GRID).to_vec();
    let out = String::from_utf8_lossy(&out);
    assert!(out.contains("QUJD\x1bX"), "{out:?}");
}

/// What the engine would receive when `all` arrives in reads of `read` bytes.
fn through_chunks(all: &[u8], read: usize) -> Vec<u8> {
    let mut guard = Guard::default();
    let mut out = Vec::new();
    for chunk in all.chunks(read) {
        out.extend_from_slice(guard.filter(chunk, GRID));
    }
    out
}

/// The raw C1 bytes that open an OSC (0x9D) or an APC, SOS or PM string (0x9F, 0x98, 0x9E) from
/// any engine state but the ground.
const C1_OPENERS: [u8; 4] = [0x98, 0x9d, 0x9e, 0x9f];

#[test]
fn a_control_character_between_esc_and_an_osc_does_not_hide_it() {
    // The engine executes a C0 control in its escape state and stays there, so `ESC NUL ]` opens
    // an OSC; the cap must still apply.
    for c0 in [0x00u8, 0x07, 0x0a, 0x0d, 0x17, 0x19, 0x1c, 0x1f] {
        for (number, cap) in [("66", OSC_CAP), ("52", OSC52_CAP), ("7501", OSC_CAP)] {
            let mut all = vec![ESC, c0];
            all.extend_from_slice(&osc_bytes(number, 4 << 20)[1..]);
            for read in [1000, 1 << 20] {
                let out = through_chunks(&all, read);
                assert!(
                    out.len() < cap + 64,
                    "c0 {c0:#x} osc {number} read {read}: {} bytes",
                    out.len()
                );
                // The control reaches the engine in order, inside the escape state.
                assert!(out.starts_with(&[ESC, c0, b']']), "c0 {c0:#x} {number}");
            }
        }
    }
    // Cut after every byte of the start.
    let all = [&[ESC, 0x00][..], b"]66;", &[b'a'; 100]].concat();
    for cut in 0..8 {
        let out = through(&[&all[..cut], &all[cut..]]);
        assert!(out.starts_with(&[ESC, 0x00, b']']), "cut {cut}: {out:?}");
    }
}

#[test]
fn a_c1_opener_after_an_escape_or_csi_never_reaches_the_engine() {
    // ENG-06 / ENG-03 / VTX-02 by another road: outside its ground state the engine reads these
    // bytes as the start of an OSC or an APC, SOS or PM string.
    let starts: [&[u8]; 6] = [
        b"\x1b[",
        b"\x1b[1;2",
        b"\x1bP1$",
        b"\x1b(",
        b"\x1b ",
        b"\x1b",
    ];
    for start in starts {
        for opener in C1_OPENERS {
            let mut all = start.to_vec();
            all.push(opener);
            all.extend_from_slice(b"52;");
            all.extend(std::iter::repeat_n(b'a', 4 << 20));
            for read in [1000, 1 << 20] {
                let out = through_chunks(&all, read);
                assert!(
                    !out.contains(&opener),
                    "start {start:?} opener {opener:#x} read {read}: reached the engine"
                );
            }
        }
    }
}

#[test]
fn a_c1_opener_in_a_split_sequence_is_dropped_wherever_the_read_ends() {
    for opener in C1_OPENERS {
        let all = [b"\x1b[31".as_slice(), &[opener], b"G;x\x1b\\ok"].concat();
        for cut in 0..=all.len() {
            for cut2 in cut..=all.len() {
                let out = through(&[&all[..cut], &all[cut..cut2], &all[cut2..]]);
                assert!(
                    !out.contains(&opener),
                    "opener {opener:#x} cuts {cut}, {cut2}"
                );
            }
        }
    }
}

#[test]
fn a_graphics_command_built_from_a_c1_opener_is_not_passed_on() {
    // `ESC [ 0x9F Ga=p,i=1,r=4294967295 ESC \`: the engine would read a placement the guard
    // never looked at.
    let out = through(&[b"\x1b[\x9fGa=p,i=1,r=4294967295\x1b\\after"]);
    assert!(!out.contains(&0x9f), "{out:?}");
}

#[test]
fn a_c1_opener_inside_a_forwarded_graphics_payload_is_dropped() {
    for opener in C1_OPENERS {
        let mut all = b"\x1b_Ga=t,f=100;AAAA".to_vec();
        all.push(opener);
        all.extend_from_slice(b"66;");
        all.extend(std::iter::repeat_n(b'a', 4 << 20));
        let out = through_chunks(&all, 1 << 16);
        assert!(!out.contains(&opener), "opener {opener:#x}");
    }
}

#[test]
fn valid_text_with_c1_range_bytes_and_controls_passes_unchanged() {
    // U+015D and friends hold 0x9D as a UTF-8 continuation byte; in the ground state a lone
    // byte in that range is invalid UTF-8 the engine replaces, so neither is touched.
    let text = "s\u{15d} \u{1f600} \x1b[31m\u{15d}\x1b[0m \u{15d}".as_bytes();
    assert_eq!(through(&[text]), text);
    assert_eq!(through(&[b"a\x9db"]), b"a\x9db");
    // A control inside an escape sequence stays where it was sent.
    assert_eq!(through(&[b"\x1b\nc"]), b"\x1b\nc");
    assert_eq!(through(&[b"\x1b[3\n1m"]), b"\x1b[3\n1m");
}

#[test]
fn bytes_the_engine_ignores_in_its_escape_state_do_not_hide_an_osc() {
    // DEL and bytes from 0xA0 are ignored by the engine after an ESC, which stays in the escape
    // state, so the `]` that follows still opens an OSC.
    for skipped in [0x7fu8, 0xa0, 0xc5, 0xff] {
        let mut all = vec![ESC, skipped];
        all.extend_from_slice(&osc_bytes("66", 4 << 20)[1..]);
        let out = through_chunks(&all, 1000);
        assert!(
            out.len() < OSC_CAP + 64,
            "skipped {skipped:#x}: {}",
            out.len()
        );
    }
}

#[test]
fn a_c1_csi_or_dcs_opener_does_not_end_the_guards_view_of_the_sequence() {
    // `ESC 0x9B` and `ESC [ 0x90 q` leave the engine inside a CSI or a DCS, where a C1 opener
    // still starts a string.
    let cases: [&[u8]; 3] = [b"\x1b\x9b", b"\x1b[\x90q", b"\x1b[1;2\x9b3"];
    for start in cases {
        for opener in C1_OPENERS {
            let mut all = start.to_vec();
            all.push(opener);
            all.extend_from_slice(b"66;");
            all.extend(std::iter::repeat_n(b'a', 1 << 20));
            let out = through_chunks(&all, 4096);
            assert!(!out.contains(&opener), "{start:?} {opener:#x}");
        }
    }
}

#[test]
fn a_title_with_utf8_in_the_c1_range_passes_unchanged() {
    // In an OSC string the engine takes every byte from 0x20 as data (its table overrides the
    // "anywhere" rules there), so these continuation bytes are part of the title.
    let titles = [
        "\x1b]0;s\u{15d} \u{416} \u{15e}\x07ok",
        "\x1b]2;\u{1f600}\u{15f}\x1b\\ok",
    ];
    for title in titles {
        assert_eq!(through(&[title.as_bytes()]), title.as_bytes());
        for read in [1, 2, 3] {
            assert_eq!(through_chunks(title.as_bytes(), read), title.as_bytes());
        }
    }
}

#[test]
fn the_ground_state_returns_after_a_c1_control_ends_a_sequence() {
    // 0x9C ends a DCS in the engine, which then reads UTF-8 again: text after it is untouched.
    let text = "\u{15d}\u{1f600} caf\u{e9} \u{416}".as_bytes();
    for end in [
        &b"\x1bPq\x9c"[..],
        b"\x1b[1\x85",
        b"\x1b\x84",
        b"\x1b[31m",
        b"\x1bP1\x18",
    ] {
        let all = [end, text].concat();
        assert_eq!(through(&[&all]), all, "{end:?}");
    }
}

/// Where a reference model of the engine's input state table is. Written from the table of the
/// pinned engine (`parse_table.zig`, 1.1.0), not from the guard.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Model {
    Ground,
    Esc,
    Inter,
    Csi,
    /// A DCS before its final byte.
    DcsHead,
    /// The data of a DCS: everything up to ESC, CAN or SUB, C1 bytes included.
    DcsData,
    Apc,
    /// An OSC: the number so far, whether it is still being read, the bytes after it.
    Osc(u32, bool, usize),
}

impl Model {
    /// The engine's next state for `b`, or the name of a rule `b` breaks.
    fn step(self, b: u8) -> Result<Self, &'static str> {
        use Model::*;
        // The table's "anywhere" rules; its OSC and DCS data
        // states override them for the bytes from 0x80.
        let data = matches!(self, Osc(..) | DcsData);
        if self != Ground {
            match b {
                0x18 | 0x1a => return Ok(Ground),
                ESC => return Ok(Esc),
                _ if data => {}
                0x80..=0x8f | 0x91..=0x97 | 0x99 | 0x9a | 0x9c => return Ok(Ground),
                0x90 => return Ok(DcsHead),
                0x9b => return Ok(Csi),
                0x98 | 0x9e | 0x9f => return Err("a C1 string opener outside the ground"),
                0x9d => return Err("a C1 OSC opener outside the ground"),
                _ => {}
            }
        }
        Ok(match (self, b) {
            (Ground, ESC) => Esc,
            (Ground, _) => Ground,
            (Esc, 0x00..=0x17 | 0x19 | 0x1c..=0x1f | 0x7f | 0xa0..=0xff) => Esc,
            (Esc, 0x20..=0x2f) => Inter,
            (Esc, b'[') => Csi,
            (Esc, b'P') => DcsHead,
            (DcsHead, 0x40..=0x7e) => DcsData,
            (Esc, b']') => Osc(0, true, 0),
            (Esc, b'_' | b'X' | b'^') => Apc,
            (Esc, _) => Ground,
            (Inter, 0x30..=0x7e) => Ground,
            (Csi, 0x40..=0x7e) => Ground,
            (Osc(..), BEL) => Ground,
            (Osc(n, true, l), 0x00..=0x06 | 0x08..=0x17 | 0x19 | 0x1c..=0x1f) => Osc(n, true, l),
            (Osc(n, true, l), b'0'..=b'9') => {
                Osc((n * 10 + u32::from(b - b'0')).min(99_999), true, l)
            }
            (Osc(n, true, l), _) => Osc(n, false, l + usize::from(b != b';')),
            (Osc(n, false, l), _) => Osc(n, false, l + 1),
            (state, _) => state,
        })
    }
}

#[test]
fn what_the_guard_passes_never_breaks_the_engines_rules_whatever_the_bytes() {
    // The guard and the table are written apart; random reads of the bytes that matter must keep
    // the table from ever seeing a C1 opener outside its ground, an OSC 52, 66, 72, 99 or 7501
    // grow past its cap, or anything of an OSC 5522.
    let pieces: [&[u8]; 36] = [
        b"\x1b",
        b"\x1b",
        b"]",
        b"[",
        b"P",
        b"_",
        b"X",
        b"^",
        b"G",
        b"a=t,m=1;",
        b"a=p,r=999999;",
        b"52;",
        b"66;",
        b"5522;",
        b"99;",
        b"7501;",
        b"a=f,m=1;",
        b"m=0;",
        &[0x18],
        &[0x1a],
        b"0;",
        b"q",
        b"m",
        b"\\",
        &[0x07],
        &[0x00],
        &[0x7f],
        &[0x90],
        &[0x9b],
        &[0x9c],
        &[0x9d],
        &[0x9f],
        &[0xa0],
        &[0xc5, 0x9d],
        &[0x01],
        &[0x19],
    ];
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    let cap_of = |n: u32| match n {
        52 => OSC52_CAP,
        66 | 72 | 99 | 7501 => OSC_CAP,
        5522 => 0,
        _ => usize::MAX,
    };
    for case in 0..4000 {
        let mut all = Vec::new();
        for _ in 0..1 + next(14) {
            all.extend_from_slice(pieces[next(pieces.len())]);
            if next(12) == 0 {
                all.extend(std::iter::repeat_n(b'a', OSC52_CAP + 200));
            }
        }
        let mut guard = Guard::default();
        let (mut model, mut rest) = (Model::Ground, &all[..]);
        while !rest.is_empty() {
            let take = (1 + next(rest.len().min(70_000))).min(rest.len());
            let (read, tail) = rest.split_at(take);
            rest = tail;
            for &b in guard.filter(read, GRID) {
                model = model
                    .step(b)
                    .unwrap_or_else(|rule| panic!("case {case}: {rule} (byte {b:#x}) in {all:?}"));
                if let Model::Osc(n, false, len) = model {
                    assert!(
                        len <= cap_of(n).saturating_add(if n == 5522 { 0 } else { 8 }),
                        "case {case}: OSC {n} reached {len} bytes"
                    );
                }
            }
        }
    }
}

#[test]
fn control_bytes_the_engine_ignores_inside_an_osc_number_do_not_uncap_it() {
    // The engine skips 0x00-0x06, 0x08-0x17, 0x19 and 0x1C-0x1F inside an OSC string, so
    // `ESC ] 5 SOH 2 ;` is an OSC 52 to it.
    let starts: [&[u8]; 5] = [
        b"\x1b]5\x012;",
        b"\x1b]\x0166;",
        b"\x1b]52\x00;",
        b"\x1b]\x19\x1f7501\x02;",
        b"\x1b]6\x176;",
    ];
    for start in starts {
        let mut all = start.to_vec();
        all.extend(std::iter::repeat_n(b'a', 4 << 20));
        let out = through_chunks(&all, 4096);
        assert!(out.len() < OSC52_CAP + 64, "{start:?}: {} bytes", out.len());
        // Cut after every byte of the start.
        for cut in 0..start.len() {
            let mut guard = Guard::default();
            let mut out = guard.filter(&all[..cut], GRID).to_vec();
            out.extend_from_slice(guard.filter(&all[cut..], GRID));
            assert!(out.len() < OSC52_CAP + 64, "{start:?} cut {cut}");
        }
    }
}

#[test]
fn bytes_after_the_esc_that_ends_a_string_are_read_as_the_engine_reads_them() {
    // An ESC inside an OSC or an APC string has not left that string in the engine until it is
    // passed on; the engine takes 0x7F and the bytes from 0xA0 as string data until then, so the
    // guard may not run them ahead of the ESC. `ESC ] 52 ; c ; ESC 0xA0 0xA0 ...` stays an OSC 52.
    for skipped in [0x7fu8, 0xa0, 0xff] {
        for head in [&b"\x1b]52;c;\x1b"[..], b"\x1b]66;\x1b", b"\x1b]7501;x\x1b"] {
            let mut all = head.to_vec();
            all.extend(std::iter::repeat_n(skipped, 4 << 20));
            let out = through_chunks(&all, 4096);
            // The engine sees the ESC ahead of those bytes, in order, so it is in its escape
            // state, which ignores them.
            let esc = out.iter().rposition(|&b| b == ESC).unwrap();
            assert!(
                out[esc..].starts_with(&[ESC, skipped]),
                "{head:?} {skipped:#x}: {:?}",
                &out[esc..esc + 4]
            );
        }
    }
    // The same through the model: the engine is never left inside an uncapped OSC.
    let mut model = Model::Ground;
    let mut guard = Guard::default();
    let mut all = b"\x1b]52;c;\x1b".to_vec();
    all.extend(std::iter::repeat_n(0xa0u8, 1 << 20));
    for chunk in all.chunks(4096) {
        for &b in guard.filter(chunk, GRID) {
            model = model.step(b).unwrap();
            if let Model::Osc(n, false, len) = model {
                assert!(
                    n != 52 || len <= OSC52_CAP + 8,
                    "OSC 52 reached {len} bytes"
                );
            }
        }
    }
}

#[test]
fn the_other_clipboard_protocol_never_reaches_the_engine() {
    // OSC 5522, however its number is spelled or the reads are cut: the engine is left with the
    // bare number, which it ignores, and the text after the sequence is kept.
    for start in ["\x1b]5522;", "\x1b]05522;", "\x1b]55\x0122;"] {
        for end in ["\x07", "\x1b\\"] {
            let all = format!("a{start}type=write;loc=primary{end}b");
            for cut in 0..=all.len() {
                let (one, two) = all.as_bytes().split_at(cut);
                let out = through(&[one, two]);
                assert_eq!(count(&out, b"type"), 0, "{all:?} cut {cut}: {out:?}");
                assert!(out.ends_with(b"b"), "{all:?} cut {cut}: {out:?}");
                let model = out
                    .iter()
                    .try_fold(Model::Ground, |m, &b| m.step(b))
                    .unwrap();
                assert_eq!(model, Model::Ground, "{all:?} cut {cut}");
            }
        }
    }
}

#[test]
fn a_c1_opener_in_the_data_of_a_dcs_is_removed() {
    // Engine 1.1 reads it as data there; it is removed all the same, so nothing depends on where
    // exactly the engine thinks the header ends.
    for opener in C1_OPENERS {
        let all = [&b"\x1bP1$rq"[..], &[opener], b"52;c;AAAA\x1b\\"].concat();
        for cut in 0..=all.len() {
            let out = through(&[&all[..cut], &all[cut..]]);
            assert_eq!(out, b"\x1bP1$rq52;c;AAAA\x1b\\", "{opener:#x} cut {cut}");
        }
    }
}

#[test]
fn a_cancelled_chunk_neither_opens_grows_nor_ends_a_load() {
    // The engine throws a command away when CAN or SUB ends it, so the guard must not count it.
    let transfer = |bytes: &[&[u8]]| {
        let mut guard = Guard::default();
        for b in bytes {
            guard.filter(b, GRID);
        }
        guard.seq.transfer.map(|t| (t.bytes, t.dropping))
    };
    let first = load_chunk("a=t,f=24,s=8,v=8,m=1", 4000);
    let open = transfer(&[&first]);
    assert_eq!(open, Some((3000, false)));
    for end in [CAN, SUB] {
        let cancelled =
            |keys: &str| [without_st(&load_chunk(keys, 8000)).as_slice(), &[end]].concat();
        assert_eq!(transfer(&[&cancelled("a=t,m=1")]), None);
        assert_eq!(transfer(&[&first, &cancelled("m=1")]), open);
        assert_eq!(transfer(&[&first, &cancelled("m=0")]), open);
        // Cancelled inside the keys.
        assert_eq!(
            transfer(&[&first, &[b"\x1b_Gm=0".as_slice(), &[end]].concat()]),
            open
        );
        assert_eq!(
            transfer(&[&[b"\x1b_Ga=t,m=1".as_slice(), &[end]].concat()]),
            None
        );
        // One byte at a time as well.
        let all = [first.clone(), cancelled("m=0")].concat();
        let bytes: Vec<&[u8]> = all.chunks(1).collect();
        assert_eq!(transfer(&bytes), open);
    }
}

#[test]
fn a_size_no_load_may_have_is_refused_on_any_chunk() {
    // Whatever the guard thinks is open: the engine may have given a load up on its own.
    let mut guard = Guard::default();
    guard.filter(&load_chunk("a=t,f=24,s=1,v=1,m=1", 4), GRID);
    let out = guard
        .filter(&load_chunk("a=t,f=32,s=9000,v=9000,m=1", 400), GRID)
        .to_vec();
    assert_eq!(count(&out, b"9000"), 0, "{out:?}");
    // A delete gives the open load up; what comes next is a load of its own.
    let mut guard = Guard::default();
    guard.filter(&load_chunk("a=t,f=24,s=1,v=1,m=1", 4000), GRID);
    guard.filter(b"\x1b_Ga=d\x1b\\", GRID);
    assert!(guard.seq.transfer.is_none());
}

#[test]
fn animation_commands_are_dropped_and_leave_an_open_load_alone() {
    for keys in [
        "a=f,i=1,s=1,v=1,m=1",
        "a=f,m=0",
        "a=a,i=1,s=3",
        "a=c,i=1,r=1,c=2",
    ] {
        let mut guard = Guard::default();
        guard.filter(&load_chunk("a=t,f=24,s=8,v=8,m=1", 4), GRID);
        let out = guard.filter(&load_chunk(keys, 400), GRID).to_vec();
        assert_eq!(out, b"\x1b_\x1b\\", "{keys}");
        assert_eq!(guard.seq.transfer.map(|t| t.bytes), Some(3), "{keys}");
    }
}
