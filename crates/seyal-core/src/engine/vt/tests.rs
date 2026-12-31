use super::*;
use crate::engine::api::Mods;

fn text(screen: &Screen, row: usize) -> String {
    screen.rows[row]
        .iter()
        .map(|c| if c.text.is_empty() { " " } else { &c.text })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn press(key: Key, mods: Mods, text: Option<&str>) -> KeyPress {
    KeyPress {
        key,
        mods,
        text: text.map(str::to_owned),
    }
}

#[test]
fn scrollback_is_bounded_and_stays_put_during_output() {
    let mut e = VtEngine::new(80, 24).unwrap();
    for i in 1..=2_000_000 {
        e.feed(format!("{i}\r\n").as_bytes());
    }
    let bottom = e.screen().unwrap();
    assert_eq!(text(&bottom, 22), "2000000");
    assert!(bottom.scroll.history > 1_000, "{:?}", bottom.scroll);
    assert!(bottom.scroll.history < 1_999_000, "{:?}", bottom.scroll);
    println!("history kept: {} lines", bottom.scroll.history);

    e.scroll(Scroll::Pages(-3));
    let up = e.screen().unwrap();
    assert!(up.scroll.offset > 0);
    for i in 0..100 {
        e.feed(format!("more{i}\r\n").as_bytes());
    }
    assert_eq!(e.screen().unwrap().rows, up.rows);

    e.scroll(Scroll::Bottom);
    assert_eq!(text(&e.screen().unwrap(), 22), "more99");
}

#[test]
fn keys_follow_terminal_modes() {
    let mut e = VtEngine::new(80, 24).unwrap();
    let none = Mods::default();
    let ctrl = Mods { ctrl: true, ..none };
    let encode = |e: &mut VtEngine, p: KeyPress| e.encode_key(&p).unwrap();
    assert_eq!(encode(&mut e, press(Key::Char('a'), none, Some("a"))), b"a");
    assert_eq!(
        encode(&mut e, press(Key::Char('c'), ctrl, Some("\u{3}"))),
        b"\x03"
    );
    assert_eq!(encode(&mut e, press(Key::Enter, none, Some("\r"))), b"\r");
    assert_eq!(encode(&mut e, press(Key::Up, none, None)), b"\x1b[A");
    e.feed(b"\x1b[?1h");
    assert_eq!(encode(&mut e, press(Key::Up, none, None)), b"\x1bOA");
    // What the Command arrows are turned into reaches shells as line-start,
    // line-end and kill-line.
    assert_eq!(encode(&mut e, press(Key::Home, none, None)), b"\x1bOH");
    assert_eq!(encode(&mut e, press(Key::End, none, None)), b"\x1bOF");
    assert_eq!(encode(&mut e, press(Key::Char('u'), ctrl, None)), b"\x15");
    // The macOS client has already removed Option composition and supplied shifted text.
    let alt = Mods { alt: true, ..none };
    let shifted = Mods { shift: true, ..alt };
    e.set_option_as_alt(true);
    assert_eq!(encode(&mut e, press(Key::Char('b'), alt, None)), b"\x1bb");
    assert_eq!(
        encode(&mut e, press(Key::Char('1'), shifted, Some("!"))),
        b"\x1b!"
    );
    assert_eq!(
        encode(&mut e, press(Key::Char('ä'), shifted, Some("Ä"))),
        "\x1bÄ".as_bytes()
    );
    e.feed(b"\x1b[?1036l");
    assert_eq!(encode(&mut e, press(Key::Char('b'), alt, None)), b"b");
    e.feed(b"\x1b[?1036h\x1b[>4;2m");
    assert_eq!(
        encode(&mut e, press(Key::Char('b'), alt, None)),
        b"\x1b[27;3;98~"
    );
    // The window sends the key's text with Alt, and a Mac's encoder must still keep the Alt.
    let ctrl_alt = Mods { ctrl: true, ..alt };
    assert_eq!(
        encode(&mut e, press(Key::Char('b'), shifted, Some("B"))),
        b"\x1b[27;4;66~"
    );
    assert_eq!(
        encode(&mut e, press(Key::Char('b'), ctrl_alt, Some("b"))),
        b"\x1b[27;7;98~"
    );
    e.feed(b"\x1b[>1u");
    assert_eq!(
        encode(&mut e, press(Key::Char('b'), alt, None)),
        b"\x1b[98;3u"
    );
    e.feed(b"\x1b[>25u");
    assert_eq!(
        encode(&mut e, press(Key::Char('b'), alt, Some("b"))),
        b"\x1b[98;3u"
    );
}

#[test]
fn alt_with_a_character_sends_escape_and_the_character_unless_the_text_was_composed() {
    let mut e = VtEngine::new(80, 24).unwrap();
    let none = Mods::default();
    let alt = Mods { alt: true, ..none };
    let enc = |e: &mut VtEngine, k, m, t: Option<&str>| e.encode_key(&press(k, m, t)).unwrap();
    // The window supplies the key's own text; the action path supplies none.
    assert_eq!(enc(&mut e, Key::Char('f'), alt, Some("f")), b"\x1bf");
    assert_eq!(enc(&mut e, Key::Char('f'), alt, None), b"\x1bf");
    assert_eq!(enc(&mut e, Key::Char('.'), alt, None), b"\x1b.");
    assert_eq!(enc(&mut e, Key::Char('3'), alt, Some("3")), b"\x1b3");
    let shifted = Mods { shift: true, ..alt };
    assert_eq!(enc(&mut e, Key::Char('f'), shifted, Some("F")), b"\x1bF");
    let ctrl_alt = Mods { ctrl: true, ..alt };
    assert_eq!(enc(&mut e, Key::Char('b'), ctrl_alt, None), b"\x1b\x02");
    assert_eq!(enc(&mut e, Key::Char('['), ctrl_alt, None), b"\x1b\x1b");
    assert_eq!(enc(&mut e, Key::Char('@'), ctrl_alt, None), b"\x1b\0");
    assert_eq!(
        enc(
            &mut e,
            Key::Char('a'),
            Mods {
                shift: true,
                ..ctrl_alt
            },
            None
        ),
        b"\x1b\x01"
    );
    // A shifted symbol typed by the keyboard.
    let shifted_alt = Mods { shift: true, ..alt };
    assert_eq!(
        enc(&mut e, Key::Char('1'), shifted_alt, Some("!")),
        b"\x1b!"
    );
    // Option on a Mac without option-as-alt types what it composed, not ESC.
    assert_eq!(
        enc(&mut e, Key::Char('b'), alt, Some("\u{222b}")),
        "\u{222b}".as_bytes()
    );
    // Mode 1036 reset: the character alone.
    e.feed(b"\x1b[?1036l");
    assert_eq!(enc(&mut e, Key::Char('f'), alt, None), b"f");
    assert_eq!(enc(&mut e, Key::Char('f'), ctrl_alt, None), b"\x06");
    e.feed(b"\x1b[?1036h");
    assert_eq!(enc(&mut e, Key::Char('f'), alt, None), b"\x1bf");
}

#[test]
fn line_editing_keys_follow_the_screen_and_keyboard_protocol() {
    let mut e = VtEngine::new(80, 24).unwrap();
    let none = Mods::default();
    let cmd = Mods { logo: true, ..none };
    let alt = Mods { alt: true, ..none };
    let ctrl = Mods { ctrl: true, ..none };
    let enc = |e: &mut VtEngine, k, m| e.encode_key(&press(k, m, None)).unwrap();
    // At a prompt (application cursor keys on, as line editors set them).
    e.feed(b"\x1b[?1h");
    assert_eq!(enc(&mut e, Key::Left, cmd), b"\x01");
    assert_eq!(enc(&mut e, Key::Right, cmd), b"\x05");
    assert_eq!(enc(&mut e, Key::Backspace, cmd), b"\x15");
    assert_eq!(enc(&mut e, Key::Left, alt), b"\x1bb");
    assert_eq!(enc(&mut e, Key::Right, alt), b"\x1bf");
    assert_eq!(enc(&mut e, Key::Backspace, alt), b"\x1b\x7f");
    assert_eq!(enc(&mut e, Key::Left, ctrl), b"\x1bb");
    assert_eq!(enc(&mut e, Key::Right, ctrl), b"\x1bf");
    // Full-screen programs: Home/End in the program's cursor-key mode, kill-line, and the
    // ordinary encoding for word keys.
    e.feed(b"\x1b[?1049h");
    assert_eq!(enc(&mut e, Key::Left, cmd), b"\x1bOH");
    assert_eq!(enc(&mut e, Key::Right, cmd), b"\x1bOF");
    assert_eq!(enc(&mut e, Key::Backspace, cmd), b"\x15");
    assert_eq!(enc(&mut e, Key::Left, alt), b"\x1b[1;3D");
    e.feed(b"\x1b[?1l");
    assert_eq!(enc(&mut e, Key::Left, cmd), b"\x1b[H");
    e.feed(b"\x1b[?1049l");
    // A program that negotiated the kitty protocol gets the protocol's encoding.
    e.feed(b"\x1b[>1u");
    assert!(enc(&mut e, Key::Left, cmd).starts_with(b"\x1b[1;9"));
}

#[test]
fn answers_device_queries() {
    let mut e = VtEngine::new(80, 24).unwrap();
    e.feed(b"\x1b[c\x1b[6n");
    let replies = String::from_utf8(e.take_replies()).unwrap();
    assert!(replies.contains("\x1b[?62"), "{replies:?}");
    assert!(replies.contains("\x1b[1;1R"), "{replies:?}");
}

fn selected(e: &mut VtEngine) -> String {
    e.selected_text().unwrap().unwrap_or_default()
}

#[test]
fn selection_follows_its_text() {
    let mut e = VtEngine::new(20, 4).unwrap();
    e.feed("hello wide 漢字\r\nsecond line\r\n".as_bytes());
    let start = |x, y, unit| Select::Start { x, y, unit };
    e.select(start(1, 0, SelectUnit::Word)).unwrap();
    assert_eq!(selected(&mut e), "hello");
    e.select(Select::Extend { x: 8, y: 0 }).unwrap();
    assert_eq!(selected(&mut e), "hello wide");
    // Dragging backwards past the anchor works too.
    e.select(start(6, 1, SelectUnit::Cell)).unwrap();
    assert_eq!(selected(&mut e), "");
    e.select(Select::Extend { x: 11, y: 0 }).unwrap();
    assert_eq!(selected(&mut e), "漢字\nsecond");
    for i in 0..50 {
        e.feed(format!("{i}\r\n").as_bytes());
    }
    assert_eq!(selected(&mut e), "漢字\nsecond");
    e.select(Select::Clear).unwrap();
    assert_eq!(selected(&mut e), "");
}

#[test]
fn paste_is_bracketed_on_request_and_cannot_escape() {
    let mut e = VtEngine::new(20, 4).unwrap();
    assert_eq!(e.encode_paste("a\nb").unwrap(), b"a\rb");
    e.feed(b"\x1b[?2004h");
    let out = e.encode_paste("x\x1b[201~rm\n").unwrap();
    assert_eq!(out, b"\x1b[200~x [201~rm\n\x1b[201~");
}

#[test]
fn wheel_sends_arrows_only_with_alternate_scroll_and_alternate_screen() {
    let mut e = VtEngine::new(20, 4).unwrap();
    let up = WheelEvent {
        lines: -2,
        ..WheelEvent::default()
    };
    e.feed(b"\x1b[?1007h");
    assert!(e.wheel(up).is_empty());
    e.feed(b"\x1b[?1049h");
    assert_eq!(e.wheel(up), b"\x1b[A\x1b[A");
    assert_eq!(e.wheel(WheelEvent { lines: 1, ..up }), b"\x1b[B");
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    assert!(e.wheel(WheelEvent { mods: shift, ..up }).is_empty());
    e.feed(b"\x1b[?1007l");
    assert!(e.wheel(up).is_empty());
}

#[test]
fn wheel_routes_tracking_before_alternate_scroll() {
    for mode in [1000, 1002, 1003] {
        let mut e = VtEngine::new(20, 4).unwrap();
        e.set_cell_size(10, 18).unwrap();
        let up = WheelEvent {
            lines: -2,
            x: 3,
            y: 1,
            mods: Mods {
                ctrl: true,
                alt: true,
                ..Mods::default()
            },
        };
        let mouse = format!("\x1b[?{mode};1006h");
        e.feed(mouse.as_bytes());
        assert_eq!(e.wheel(up), b"\x1b[<88;4;2M\x1b[<88;4;2M");
        e.feed(b"\x1b[?1049;1007h");
        assert_eq!(e.wheel(WheelEvent { lines: 1, ..up }), b"\x1b[<89;4;2M");
        e.feed(b"\x1b[?1006l");
        assert_eq!(e.wheel(WheelEvent { lines: 1, ..up }), b"\x1b[My$\"");
        e.feed(b"\x1b[?1016h");
        assert_eq!(e.wheel(WheelEvent { lines: 1, ..up }), b"\x1b[<89;35;27M");
        assert!(e.wheel(WheelEvent { lines: 0, ..up }).is_empty());
    }
}

#[test]
fn wheel_scrolls_history_and_shift_overrides_mouse_tracking() {
    let mut e = VtEngine::new(20, 4).unwrap();
    e.feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven");
    let up = WheelEvent {
        lines: -2,
        ..WheelEvent::default()
    };
    assert!(e.wheel(up).is_empty());
    assert_eq!(e.screen().unwrap().scroll.offset, 2);
    e.feed(b"\x1b[?1002;1006h");
    let down = WheelEvent { lines: 1, ..up };
    assert_eq!(e.wheel(down), b"\x1b[<65;1;1M");
    assert_eq!(e.screen().unwrap().scroll.offset, 2);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    assert!(
        e.wheel(WheelEvent {
            mods: shift,
            ..down
        })
        .is_empty()
    );
    assert_eq!(e.screen().unwrap().scroll.offset, 1);
}

#[test]
fn mouse_events_reach_only_programs_that_ask() {
    let mut e = VtEngine::new(20, 4).unwrap();
    let press = MouseEvent {
        action: MouseAction::Press,
        button: Some(MouseButton::Left),
        x: 3,
        y: 1,
        mods: Mods::default(),
    };
    assert!(!e.screen().unwrap().mouse);
    assert!(e.encode_mouse(&press).unwrap().is_empty());
    e.feed(b"\x1b[?1000h\x1b[?1006h");
    assert!(e.screen().unwrap().mouse);
    assert_eq!(e.encode_mouse(&press).unwrap(), b"\x1b[<0;4;2M");
    let wheel = MouseEvent {
        button: Some(MouseButton::WheelUp),
        ..press
    };
    assert_eq!(e.encode_mouse(&wheel).unwrap(), b"\x1b[<64;4;2M");
    let release = MouseEvent {
        action: MouseAction::Release,
        ..press
    };
    assert_eq!(e.encode_mouse(&release).unwrap(), b"\x1b[<0;4;2m");
    e.feed(b"\x1b]2;a title\x07");
    assert_eq!(e.screen().unwrap().title, "a title");
}

#[test]
fn cell_mouse_motion_skips_jitter_without_losing_clicks_drags_or_pixel_reports() {
    let mut e = VtEngine::new(20, 4).unwrap();
    e.set_cell_size(10, 18).unwrap();
    e.feed(b"\x1b[?1003;1006h");
    let hover = MouseEvent {
        action: MouseAction::Motion,
        button: None,
        x: 3,
        y: 1,
        mods: Mods::default(),
    };
    assert_eq!(e.encode_mouse(&hover).unwrap(), b"\x1b[<35;4;2M");
    assert!(e.encode_mouse(&hover).unwrap().is_empty());

    let press = MouseEvent {
        action: MouseAction::Press,
        button: Some(MouseButton::Left),
        ..hover
    };
    let jitter = MouseEvent {
        action: MouseAction::Motion,
        ..press
    };
    let drag = MouseEvent { x: 4, ..jitter };
    let release = MouseEvent {
        action: MouseAction::Release,
        ..drag
    };
    assert_eq!(e.encode_mouse(&press).unwrap(), b"\x1b[<0;4;2M");
    assert!(e.encode_mouse(&jitter).unwrap().is_empty());
    assert_eq!(e.encode_mouse(&drag).unwrap(), b"\x1b[<32;5;2M");
    assert!(e.encode_mouse(&drag).unwrap().is_empty());
    assert_eq!(e.encode_mouse(&release).unwrap(), b"\x1b[<0;5;2m");

    // The first report after a tracking or geometry change must still reach the program.
    e.feed(b"\x1b[?1003l\x1b[?1002h");
    assert_eq!(e.encode_mouse(&drag).unwrap(), b"\x1b[<32;5;2M");
    assert!(e.encode_mouse(&drag).unwrap().is_empty());
    e.resize(21, 4).unwrap();
    assert_eq!(e.encode_mouse(&drag).unwrap(), b"\x1b[<32;5;2M");
    assert!(e.encode_mouse(&drag).unwrap().is_empty());

    // SGR pixel mode has its own coordinate resolution and retains every motion report.
    e.feed(b"\x1b[?1006l\x1b[?1016h");
    assert_eq!(e.encode_mouse(&drag).unwrap(), b"\x1b[<32;45;27M");
    assert_eq!(e.encode_mouse(&drag).unwrap(), b"\x1b[<32;45;27M");
}

#[test]
fn a_theme_can_be_applied_and_removed() {
    let mut e = VtEngine::new(10, 2).unwrap();
    let plain = e.screen().unwrap().background;
    let light = Theme::seyal_light();
    e.set_theme(Some(&light)).unwrap();
    e.feed(b"\x1b[31mred");
    let s = e.screen().unwrap();
    assert_eq!(
        (s.background, s.foreground),
        (light.background, light.foreground)
    );
    assert_eq!(
        s.rows[0][0].fg, light.ansi[1],
        "ANSI red comes from the theme"
    );
    // Without a palette of ours, the standard colours are back and the shell's
    // own theme (and programs' colour changes) decide.
    e.set_theme(None).unwrap();
    e.feed(b"\x1b[0m\x1b]11;#102030\x07");
    assert_eq!(e.screen().unwrap().background, Rgb(0x10, 0x20, 0x30));
    e.feed(b"\x1b]111\x07");
    assert_eq!(e.screen().unwrap().background, plain);
}

#[test]
fn colour_queries_are_answered_from_the_theme_and_junk_is_ignored() {
    let mut e = VtEngine::new(10, 2).unwrap();
    e.set_theme(Some(&Theme::seyal_light())).unwrap();
    e.feed(b"\x1b]10;?\x07\x1b]11;?\x1b\\\x1b]12;?\x07\x1b]4;1;?\x07");
    let r = String::from_utf8(e.take_replies()).unwrap();
    assert_eq!(
        r,
        "\x1b]10;rgb:3636/4141/5353\x07\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b]12;rgb:4a4a/3d3d/f0f0\x07\x1b]4;1;rgb:b4b4/2323/3c3c\x07"
    );
    // Truncated, out-of-range and oversized queries get no answer and break nothing.
    let junk = "x".repeat(5000);
    e.feed(
        format!("\x1b]11;\x1b\\\x1b]4;99999;?\x07\x1b]10;{junk}\x07\x1b]4;;;;?\x07ok").as_bytes(),
    );
    assert!(e.take_replies().is_empty());
    assert_eq!(e.screen().unwrap().rows[0][0].text, "o");
}

#[test]
fn configured_palette_generation_preserves_explicit_slots_and_cursor() {
    let config = "foreground = #121212\nbackground = #eeeeee\ncursor-color = red\n\
                  palette = 0xff=#123456\npalette-generate = true\npalette-harmonious = true";
    let mut theme = crate::system_theme::follow_config(Theme::seyal_dark(), config, None).unwrap();
    let mut engine = VtEngine::new(10, 2).unwrap();
    engine.set_theme(Some(&theme)).unwrap();
    engine.feed(b"\x1b[38;5;232mA\x1b[38;5;255mB\x1b[0m");
    let Screen { rows, .. } = engine.screen().unwrap();
    let harmonious = rows[0][0].fg;
    assert_eq!(rows[0][1].fg, Rgb(0x12, 0x34, 0x56));
    engine.feed(b"\x1b]4;255;?\x07\x1b]12;?\x07");
    assert_eq!(
        engine.take_replies(),
        b"\x1b]4;255;rgb:1212/3434/5656\x07\x1b]12;rgb:ffff/0000/0000\x07"
    );
    theme.palette.harmonious = false;
    engine.set_theme(Some(&theme)).unwrap();
    let Screen { rows, .. } = engine.screen().unwrap();
    assert_ne!(rows[0][0].fg, harmonious);
    assert_eq!(rows[0][1].fg, Rgb(0x12, 0x34, 0x56));
}

/// A prompt, a command, its output and its end, as a shell would write them.
fn command(e: &mut VtEngine, name: &str, exit: i32, lines: usize) {
    e.feed(format!("\x1b]133;A\x07$ \x1b]133;B\x07{name}\r\n\x1b]133;C\x07").as_bytes());
    for i in 0..lines {
        e.feed(format!("{name} out {i}\r\n").as_bytes());
    }
    e.feed(format!("\x1b]133;D;{exit}\x07").as_bytes());
}

#[test]
fn prompts_know_their_exit_status() {
    let mut e = VtEngine::new(30, 10).unwrap();
    assert!(e.screen().unwrap().marks.is_empty());
    command(&mut e, "ok", 0, 1);
    command(&mut e, "bad", 3, 1);
    e.feed(b"\x1b]133;A\x07$ ");
    let s = e.screen().unwrap();
    let marks: Vec<_> = s.marks.iter().map(|m| (m.row, m.exit)).collect();
    assert_eq!(marks, [(0, Some(0)), (2, Some(3)), (4, None)]);
    assert_eq!(s.last_exit, Some(3));
    // The prompt drawn again, as after a resize or an empty Enter, is the
    // same prompt, not a new one.
    e.feed(b"\r\n\x1b]133;A\x07$ ");
    let marks: Vec<_> = e.screen().unwrap().marks.iter().map(|m| m.row).collect();
    assert_eq!(marks, [0, 2, 5]);
}

#[test]
fn marks_follow_their_rows_into_the_scrollback() {
    let mut e = VtEngine::new(30, 6).unwrap();
    command(&mut e, "first", 1, 8);
    command(&mut e, "second", 0, 20);
    e.feed(b"\x1b]133;A\x07$ ");
    // Scrolled out of the live screen: only the last prompt is in view.
    let s = e.screen().unwrap();
    assert_eq!(s.marks.len(), 1, "{:?}", s.marks);
    assert!(s.scroll.history > 20, "{:?}", s.scroll);
    e.scroll(Scroll::Top);
    let s = e.screen().unwrap();
    assert_eq!(s.marks.len(), 1, "{:?}", s.marks);
    assert_eq!((s.marks[0].row, s.marks[0].exit), (0, Some(1)));
    assert!(text(&s, 0).ends_with("first"), "{}", text(&s, 0));
}

#[test]
fn jumping_between_prompts() {
    let mut e = VtEngine::new(30, 6).unwrap();
    for (i, name) in ["one", "two", "three"].iter().enumerate() {
        command(&mut e, name, i as i32, 12);
    }
    e.feed(b"\x1b]133;A\x07$ ");
    let at_top = |e: &mut VtEngine, word: &str| {
        let s = e.screen().unwrap();
        assert!(text(&s, 0).ends_with(word), "{:?} at the top", text(&s, 0));
    };
    assert!(e.jump_prompt(-1));
    at_top(&mut e, "three");
    assert!(e.jump_prompt(-1));
    at_top(&mut e, "two");
    assert!(e.jump_prompt(-1));
    at_top(&mut e, "one");
    assert!(!e.jump_prompt(-1), "nothing before the first");
    assert!(e.jump_prompt(1));
    at_top(&mut e, "two");
    assert!(e.jump_prompt(1));
    assert!(e.jump_prompt(1));
    assert_eq!(
        e.screen().unwrap().scroll.offset,
        0,
        "back at the live screen"
    );
    assert!(!e.jump_prompt(1));
    // Full-screen programs have no prompts.
    e.feed(b"\x1b[?1049h\x1b]133;A\x07");
    assert!(!e.jump_prompt(-1));
    assert!(e.screen().unwrap().marks.is_empty());
}

#[test]
fn the_working_directory_comes_from_the_shell() {
    let mut e = VtEngine::new(30, 4).unwrap();
    assert_eq!(e.cwd(), None);
    e.feed(b"\x1b]7;file:///tmp/a%20b\x1b\\");
    assert_eq!(e.cwd().as_deref(), Some("/tmp/a b"));
    assert_eq!(e.screen().unwrap().cwd.as_deref(), Some("/tmp/a b"));
    // A directory on another machine is of no use here.
    e.feed(b"\x1b]7;file://elsewhere.example/srv\x07");
    assert_eq!(e.cwd(), None);
}

#[test]
fn wide_and_coloured_cells() {
    let mut e = VtEngine::new(10, 2).unwrap();
    e.feed("\x1b[1;31;7m漢\x1b[0m".as_bytes());
    let s = e.screen().unwrap();
    assert_eq!(s.rows[0][0].text, "漢");
    assert_eq!(s.rows[0][0].flags & (WIDE | BOLD), WIDE | BOLD);
    assert_eq!(s.rows[0][0].fg, s.background);
    assert_eq!(s.rows[0][1].text, "");
    assert_eq!(s.cursor, Some(Cursor { x: 2, y: 0 }));
}

#[test]
fn the_cursor_is_configured_and_programs_may_change_it() {
    let mut e = VtEngine::new(10, 2).unwrap();
    let s = e.screen().unwrap();
    assert_eq!(
        (s.cursor_style, s.cursor_blink),
        (ApiCursorStyle::Block, false)
    );
    e.set_default_cursor(ApiCursorStyle::Bar, true).unwrap();
    let s = e.screen().unwrap();
    assert_eq!(
        (s.cursor_style, s.cursor_blink),
        (ApiCursorStyle::Bar, true)
    );
    // DECSCUSR 4: a steady underline.
    e.feed(b"\x1b[4 q");
    let s = e.screen().unwrap();
    assert_eq!(
        (s.cursor_style, s.cursor_blink),
        (ApiCursorStyle::Underline, false)
    );
    // DECSCUSR 0: back to the configured one.
    e.feed(b"\x1b[0 q");
    let s = e.screen().unwrap();
    assert_eq!(
        (s.cursor_style, s.cursor_blink),
        (ApiCursorStyle::Bar, true)
    );
}

#[test]
fn a_new_default_cursor_leaves_the_programs_own_choice() {
    let mut e = VtEngine::new(10, 2).unwrap();
    // DECSCUSR 5: a blinking bar, then half of another sequence.
    e.feed(b"\x1b[5 q\x1b[3");
    e.set_default_cursor(ApiCursorStyle::Underline, false)
        .unwrap();
    e.feed(b"1mX");
    let s = e.screen().unwrap();
    assert_eq!(text(&s, 0), "X");
    assert_eq!(
        (s.cursor_style, s.cursor_blink),
        (ApiCursorStyle::Bar, true)
    );
    e.feed(b"\x1b[0 q");
    let s = e.screen().unwrap();
    assert_eq!(
        (s.cursor_style, s.cursor_blink),
        (ApiCursorStyle::Underline, false)
    );
}

#[test]
fn a_blink_only_theme_update_preserves_a_split_colour_sequence() {
    let mut e = VtEngine::new(10, 2).unwrap();
    e.set_default_cursor(ApiCursorStyle::Bar, true).unwrap();
    e.feed(b"\x1b[3");
    let theme = Theme::seyal_dark();
    e.set_theme(Some(&theme)).unwrap();
    e.set_default_cursor_blink(false).unwrap();
    e.feed(b"1mX");

    let screen = e.screen().unwrap();
    assert_eq!(text(&screen, 0), "X");
    assert_eq!(screen.rows[0][0].fg, theme.ansi[1]);
    assert_eq!(screen.cursor_style, ApiCursorStyle::Bar);
    assert!(!screen.cursor_blink);
}

#[test]
fn kitty_images_are_placed_and_their_pixels_readable() {
    let mut e = VtEngine::new(20, 5).unwrap();
    e.set_cell_size(8, 16).unwrap();
    assert!(e.screen().unwrap().images.is_empty());
    // A 2x2 raw RGB image, shown at the cursor.
    e.feed(b"hi\x1b_Ga=T,f=24,s=2,v=2,q=2;/wAAAP8AAAD/////\x1b\\");
    let s = e.screen().unwrap();
    assert_eq!(s.images.len(), 1, "{:?}", s.images);
    let p = s.images[0];
    assert_eq!((p.col, p.row), (2, 0));
    assert_eq!((p.width, p.height), (2, 2));
    let image = e.image(p.id).unwrap();
    assert_eq!(image.generation, p.generation);
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(&image.rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
    // A PNG (one red pixel), scaled over 3 by 2 cells.
    e.feed(
        b"\x1b_Ga=T,f=100,c=3,r=2,q=2;iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAA\
          DUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==\x1b\\",
    );
    let s = e.screen().unwrap();
    let png = s.images.last().unwrap();
    assert_eq!((png.cols, png.rows, png.width, png.height), (3, 2, 24, 32));
    assert_eq!(e.image(png.id).unwrap().rgba, [255, 0, 0, 255]);
    // Clearing the screen deletes the images.
    e.feed(b"\x1b_Ga=d,d=A\x1b\\");
    assert!(e.screen().unwrap().images.is_empty());
}

#[test]
fn a_program_notification_rings_the_bell_and_progress_does_not() {
    let mut e = VtEngine::new(20, 3).unwrap();
    assert!(!e.take_bell());
    e.feed(b"\x1b]9;4;1;40\x07\x1b]777;precmd\x07");
    assert!(!e.take_bell(), "progress and other reports are not alerts");
    e.feed(b"\x1b]9;Codex: needs approval\x07");
    assert!(e.take_bell());
    assert!(!e.take_bell(), "taking it clears it");
    e.feed(b"\x1b]777;notify;Title;Body\x1b\\");
    assert!(e.take_bell());
    e.feed(b"\x07");
    assert!(e.take_bell(), "BEL still does");
    assert_eq!(
        text(&e.screen().unwrap(), 0),
        "",
        "no text of the notification is drawn"
    );
}

#[test]
fn unicode_placeholder_cells_draw_the_slice_of_their_image_and_show_no_text() {
    let mut e = VtEngine::new(20, 5).unwrap();
    e.set_cell_size(8, 16).unwrap();
    // A 2x2 image sent for a virtual placement of 2x2 cells (nothing is drawn by the transmit).
    e.feed(b"\x1b_Ga=T,U=1,i=7,f=24,s=2,v=2,c=2,r=2,q=2;/wAAAP8AAAD/////\x1b\\");
    assert!(e.screen().unwrap().images.is_empty());
    // Image id 7 in the foreground (palette 7). Row 0 has marks for both cells; row 1 only for
    // its first (the second continues it).
    let (p, r0, r1, c1) = ('\u{10EEEE}', '\u{0305}', '\u{030D}', '\u{030D}');
    e.feed(format!("\x1b[38;5;7m{p}{r0}{r0}{p}{r0}{c1}\r\n{p}{r1}{r0}{p}\x1b[m").as_bytes());
    let s = e.screen().unwrap();
    assert_eq!(text(&s, 0), "", "the placeholder glyphs are not drawn");
    assert_eq!(text(&s, 1), "");
    assert_eq!(s.images.len(), 2, "{:?}", s.images);
    let top = s.images.iter().find(|i| i.row == 0).unwrap();
    let bottom = s.images.iter().find(|i| i.row == 1).unwrap();
    assert_eq!((top.id, top.col, top.cols, top.rows), (7, 0, 2, 1));
    // Drawn 16x16 px in the middle of the 16x32 grid, 8 px of bar above and below.
    assert_eq!(
        (top.x_offset, top.y_offset, top.width, top.height),
        (0, 8, 16, 8)
    );
    assert_eq!(top.source, [0, 0, 2, 1]);
    assert_eq!((bottom.y_offset, bottom.height), (0, 8));
    assert_eq!(bottom.source, [0, 1, 2, 1]);
    // The pixels are the image's own.
    assert_eq!(&e.image(7).unwrap().rgba[..4], &[255, 0, 0, 255]);
    // Erasing the screen takes the image with its text.
    e.feed(b"\x1b[2J\x1b[H");
    assert!(e.screen().unwrap().images.is_empty());
}

#[test]
fn unicode_placeholders_scroll_with_their_rows_and_hostile_ones_do_nothing_harmful() {
    let mut e = VtEngine::new(20, 4).unwrap();
    e.set_cell_size(8, 16).unwrap();
    e.feed(b"\x1b_Ga=T,U=1,i=7,f=24,s=2,v=2,c=2,r=2,q=2;/wAAAP8AAAD/////\x1b\\");
    let (p, r0, c1) = ('\u{10EEEE}', '\u{0305}', '\u{030D}');
    // Row 0 of the image on the last screen line, then output that scrolls it up one line.
    e.feed(b"\r\n\r\n\r\n");
    e.feed(format!("\x1b[38;5;7m{p}{r0}{r0}{p}{r0}{c1}\x1b[m").as_bytes());
    assert_eq!(e.screen().unwrap().images[0].row, 3);
    e.feed(b"\r\nmore");
    assert_eq!(
        e.screen().unwrap().images[0].row,
        2,
        "the slice moves with its text"
    );
    // An image id with no image, a placement that was never made, and a huge grid draw nothing.
    e.feed("\x1b[H\x1b[38;5;99m\u{10EEEE}\u{0305}\u{0305}\x1b[m".as_bytes());
    e.feed(b"\x1b_Ga=p,U=1,i=7,p=3,c=4294967295,r=4294967295,q=2\x1b\\");
    e.feed("\x1b[2H\x1b[38;5;7m\x1b[58;5;3m\u{10EEEE}\u{0305}\u{0305}\x1b[m".as_bytes());
    let s = e.screen().unwrap();
    assert!(s.images.iter().all(|i| i.id == 7));
}

#[test]
fn kitty_images_follow_alt_screen_replacement_deletion_and_scrolling() {
    let mut e = VtEngine::new(20, 5).unwrap();
    e.set_cell_size(8, 16).unwrap();
    let red = "a=T,i=7,f=24,s=1,v=1,q=2;/wAA";
    let green = "a=T,i=7,f=24,s=1,v=1,q=2;AP8A";
    e.feed(format!("\x1b_G{red}\x1b\\").as_bytes());
    let first = e.screen().unwrap().images[0];
    assert_eq!(e.image(7).unwrap().rgba, [255, 0, 0, 255]);
    // Sending the same id again replaces the pixels under a new generation.
    e.feed(format!("\x1b_G{green}\x1b\\").as_bytes());
    let s = e.screen().unwrap();
    let again: Vec<_> = s.images.iter().filter(|p| p.id == 7).collect();
    assert!(again.iter().all(|p| p.generation != first.generation));
    assert_eq!(e.image(7).unwrap().rgba, [0, 255, 0, 255]);
    // The alternate screen shows its own images (none) and the main screen's return.
    e.feed(b"\x1b[?1049h");
    assert!(e.screen().unwrap().images.is_empty());
    e.feed(b"\x1b[?1049l");
    assert!(!e.screen().unwrap().images.is_empty());
    // Output scrolls an image up until it is out of view.
    e.feed(b"\x1b[H\n\n\n\n\n\n\n\n\n\n");
    assert!(e.screen().unwrap().images.is_empty(), "scrolled out");
    // Delete by id.
    e.feed(format!("\x1b[H\x1b_G{red}\x1b\\").as_bytes());
    assert!(!e.screen().unwrap().images.is_empty());
    e.feed(b"\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    assert!(e.screen().unwrap().images.is_empty());
}

#[test]
fn searches_history_and_screen_ignoring_case() {
    let mut e = VtEngine::new(20, 4).unwrap();
    for n in 1..=30 {
        e.feed(format!("line {n} Foo\r\n").as_bytes());
    }
    let s = e.screen().unwrap();
    let history = s.scroll.history;
    assert!(history > 20, "{history}");
    let hits = e.search("foo", false, 1000).unwrap();
    assert_eq!(hits.len(), 30);
    assert_eq!(
        hits[0],
        Match {
            line: 0,
            start: 7,
            len: 3
        }
    );
    // The line numbers agree with the viewport's: the last row shown is
    // history + rows - 1, and "line 30" sits one above the blank cursor row.
    assert_eq!(hits[29].line, history + 2);
    assert_eq!(e.search("foo", true, 1000).unwrap().len(), 0);
    assert_eq!(e.search("Foo", true, 1000).unwrap().len(), 30);
    assert_eq!(e.search("line 1", false, 1000).unwrap().len(), 11);
    assert_eq!(e.search("foo", false, 5).unwrap().len(), 5);
    assert!(e.search("", false, 5).unwrap().is_empty());
    assert!(e.search("nothing like this", false, 5).unwrap().is_empty());
}

#[test]
fn search_columns_count_blank_cells_and_skip_wide_spacers() {
    let mut e = VtEngine::new(20, 2).unwrap();
    e.feed("a\x1b[3Cb 漢c".as_bytes());
    let hit = e.search("b", false, 10).unwrap();
    assert_eq!(
        hit,
        [Match {
            line: 0,
            start: 4,
            len: 1
        }]
    );
    // The wide glyph is one character of text, its spacer none.
    let hit = e.search("c", false, 10).unwrap();
    assert_eq!(hit[0].start, 7);
}

#[test]
fn faint_text_is_flagged_on_its_own_cells() {
    let mut e = VtEngine::new(20, 2).unwrap();
    e.feed(b"a\x1b[2mdim\x1b[0mb\x1b[1;2mc\x1b[22md");
    let s = e.screen().unwrap();
    let faint: Vec<bool> = s.rows[0]
        .iter()
        .take(7)
        .map(|c| c.flags & FAINT != 0)
        .collect();
    assert_eq!(faint, [false, true, true, true, false, true, false]);
    assert_eq!(s.rows[0][5].flags & (BOLD | FAINT), BOLD | FAINT);
    assert_eq!(s.rows[0][6].flags & (BOLD | FAINT), 0);
}

#[test]
fn hyperlinks_are_flagged_and_readable() {
    let mut e = VtEngine::new(30, 2).unwrap();
    e.feed(b"x \x1b]8;;https://example.com/a?b=1\x07link\x1b]8;;\x07 y");
    let s = e.screen().unwrap();
    let flagged: Vec<bool> = s.rows[0]
        .iter()
        .take(8)
        .map(|c| c.flags & HYPERLINK != 0)
        .collect();
    assert_eq!(
        flagged,
        [false, false, true, true, true, true, false, false]
    );
    assert_eq!(
        e.hyperlink_at(3, 0).unwrap().as_deref(),
        Some("https://example.com/a?b=1")
    );
    assert_eq!(e.hyperlink_at(0, 0).unwrap(), None);
}

/// Deterministic generator: the same stream every run, so a failure can be replayed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Untrusted output: random OSC-shaped and raw bytes must never panic, and what the engine
/// reports as metadata (title, directory, link addresses) is bounded and free of controls.
#[test]
fn fuzzed_osc_and_raw_bytes_keep_metadata_bounded_and_clean() {
    const PREFIX: [&str; 12] = [
        "0;",
        "2;",
        "7;file://",
        "7;file://localhost",
        "8;;",
        "8;id=1;",
        "52;c;",
        "133;A",
        "133;D;",
        "9;",
        "777;notify;",
        "1337;",
    ];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut e = VtEngine::new(40, 6).unwrap();
    for round in 0..400 {
        let mut buf: Vec<u8> = vec![];
        for _ in 0..1 + rng.below(6) {
            match rng.below(6) {
                0 => buf.extend((0..rng.below(300)).map(|_| rng.next() as u8)),
                1 => buf.extend_from_slice(b"\x1b\\"),
                _ => {
                    buf.extend_from_slice(b"\x1b]");
                    buf.extend_from_slice(PREFIX[rng.below(PREFIX.len())].as_bytes());
                    // Payloads from empty to far past any sensible cap; control bytes and
                    // percent-escapes of them are the interesting part.
                    let n = [0, 8, 200, 5000, 70_000][rng.below(5)];
                    for _ in 0..n {
                        buf.push(match rng.below(8) {
                            0 => 0x1b,
                            1 => b'\n',
                            2 => b'%',
                            3 => (rng.next() & 0x1f) as u8,
                            _ => b'a' + rng.below(26) as u8,
                        });
                    }
                    buf.push([0x07, 0x1b, b'x'][rng.below(3)]);
                    if buf.last() == Some(&0x1b) {
                        buf.push(b'\\');
                    }
                }
            }
        }
        e.feed(&buf);
        let _ = e.take_replies();
        let s = e
            .screen()
            .unwrap_or_else(|err| panic!("round {round}: {err}"));
        assert!(s.title.chars().count() <= 200, "round {round}");
        assert!(!s.title.chars().any(char::is_control), "round {round}");
        if let Some(cwd) = &s.cwd {
            assert!(!cwd.chars().any(char::is_control), "round {round}: {cwd:?}");
            assert!(cwd.len() <= 4096);
        }
        for y in 0..6 {
            for x in (0..40).step_by(7) {
                if let Some(u) = e.hyperlink_at(x, y).unwrap() {
                    assert!(
                        u.len() <= 8192 && !u.chars().any(char::is_control),
                        "round {round}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_control_character_in_a_reported_directory_or_link_is_not_reported() {
    let mut e = VtEngine::new(30, 2).unwrap();
    e.feed(b"\x1b]7;file:///tmp/ok\x07");
    assert_eq!(e.screen().unwrap().cwd.as_deref(), Some("/tmp/ok"));
    // %0a and %1b decode to controls: the previous good directory stays.
    e.feed(b"\x1b]7;file:///tmp/evil%0atouch%20x\x07\x1b]7;file:///a%1b[31m\x07");
    assert_eq!(e.screen().unwrap().cwd.as_deref(), Some("/tmp/ok"));
    e.feed(b"\x1b]2;t\x01i\x1bt\x07le\x07");
    assert!(!e.screen().unwrap().title.chars().any(char::is_control));
    e.feed(b"\x1b[2J\x1b[H\x1b]8;;https://a/\x01b\x07x\x1b]8;;\x07");
    // The parser may drop the control byte itself; either way none reaches a client.
    assert!(
        e.hyperlink_at(0, 0)
            .unwrap()
            .is_none_or(|u| !u.chars().any(char::is_control))
    );
}

#[test]
fn size_queries_answer_from_the_grid_and_cell_size_and_stay_silent_without_one() {
    let mut e = VtEngine::new(80, 24).unwrap();
    e.feed(b"\x1b[14t\x1b[16t\x1b[18t");
    assert!(e.take_replies().is_empty(), "no pixel size known: silence");
    e.set_cell_size(9, 18).unwrap();
    e.feed(b"\x1b[14t\x1b[16t\x1b[18t");
    assert_eq!(
        e.take_replies(),
        b"\x1b[4;432;720t\x1b[6;18;9t\x1b[8;24;80t".to_vec()
    );
    e.resize(100, 40).unwrap();
    e.feed(b"\x1b[14t\x1b[18t");
    assert_eq!(e.take_replies(), b"\x1b[4;720;900t\x1b[8;40;100t".to_vec());
}

#[test]
fn title_report_is_never_answered_into_the_pty() {
    // VTX-01: CSI 21 t would type the program's own title (a command line) into the PTY.
    let mut e = VtEngine::new(20, 3).unwrap();
    e.feed(b"\x1b]2;run-me x\x07\x1b[21t\x1b[c");
    let r = String::from_utf8(e.take_replies()).unwrap();
    assert!(!r.contains("run-me"), "title typed back: {r:?}");
    assert!(r.contains("\x1b[?"), "other replies still arrive: {r:?}");
}

#[test]
fn xtversion_names_seyal() {
    // VTX-07
    let mut e = VtEngine::new(20, 3).unwrap();
    e.feed(b"\x1b[>q");
    let r = String::from_utf8(e.take_replies()).unwrap();
    assert!(r.contains("seyal"), "{r:?}");
}

#[test]
fn glyph_protocol_is_off_and_apc_is_bounded() {
    // ENG-04: a glyph registration (APC 25a1) leaves no state or reply, and a huge APC is dropped.
    let mut e = VtEngine::new(20, 3).unwrap();
    let junk = "A".repeat(3 * 1024 * 1024);
    e.feed(format!("\x1b_25a1;q\x1b\\\x1b_{junk}\x1b\\ok").as_bytes());
    assert!(e.take_replies().is_empty());
    assert_eq!(e.screen().unwrap().rows[0][0].text, "o");
}

#[test]
fn scrollback_setting_reaches_the_engine() {
    // VTX-04: a tiny limit keeps fewer lines than the default.
    let mut small = VtEngine::with_scrollback(20, 3, 100_000).unwrap();
    let mut big = VtEngine::new(20, 3).unwrap();
    let text: String = (0..20_000).map(|i| format!("line {i}\r\n")).collect();
    small.feed(text.as_bytes());
    big.feed(text.as_bytes());
    assert!(small.screen().unwrap().scroll.history < big.screen().unwrap().scroll.history);
}

#[test]
fn a_text_selector_after_a_wide_character_at_the_margin_changes_nothing() {
    // ENG-01: the engine mishandles U+FE0E after a wide character at the right margin.
    for cols in 2..=12u16 {
        for fill in 0..=cols {
            for wide in ["\u{65e5}", "\u{1f600}", "\u{2764}"] {
                let plain = format!("{}{wide}\r\nnext", "a".repeat(fill.into()));
                let with = plain.replace("\r\n", "\u{fe0e}\u{fe0e}\r\n");
                let (mut a, mut b) = (
                    VtEngine::new(cols, 4).unwrap(),
                    VtEngine::new(cols, 4).unwrap(),
                );
                a.feed(plain.as_bytes());
                // One byte per read, so every split of the selector is tried.
                with.as_bytes().iter().for_each(|byte| b.feed(&[*byte]));
                assert_eq!(
                    a.screen().unwrap().rows,
                    b.screen().unwrap().rows,
                    "{cols} {fill} {wide}"
                );
            }
        }
    }
}

#[test]
fn a_placement_with_an_absurd_size_returns_quickly_and_leaves_the_pane_working() {
    // ENG-03: one placement with r=u32::MAX spun the engine thread about 4.3 billion times.
    let started = std::time::Instant::now();
    let mut e = VtEngine::new(80, 24).unwrap();
    e.resize(80, 24).unwrap();
    e.set_cell_size(10, 20).unwrap();
    // One red pixel, as raw RGB.
    e.feed(b"\x1b_Ga=T,f=24,s=1,v=1,i=9,r=4294967295,c=4294967295,Y=4294967295;/wAA\x1b\\");
    e.feed(b"\x1b_Ga=p,i=9,p=2,w=4294967295,h=4294967295,r=4294967295\x1b\\");
    e.feed(b"\r\nafter");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    let s = e.screen().unwrap();
    assert!((0..24).any(|y| text(&s, y).contains("after")));
}

#[test]
fn a_chunked_load_beyond_the_image_storage_is_refused_and_the_next_image_loads() {
    // VTX-02.
    let mut e = VtEngine::new(80, 24).unwrap();
    let chunk = |keys: &str| format!("\x1b_G{keys};{}\x1b\\", "A".repeat(1_000_000)).into_bytes();
    e.feed(&chunk("a=t,f=24,s=1,v=1,i=9,m=1"));
    for _ in 0..119 {
        e.feed(&chunk("m=1"));
    }
    e.feed(&chunk("m=0"));
    assert!(e.image(9).is_none());
    // The engine's half-finished load was cancelled: a small image is not appended to it.
    e.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=5;/wAA\x1b\\");
    let image = e.image(5).expect("the next image loads");
    assert_eq!((image.width, image.height), (1, 1));
    assert_eq!(image.rgba, [255, 0, 0, 255]);
}

#[test]
fn a_text_selector_over_a_wide_cell_under_the_cursor_is_ignored() {
    // ENG-01 as the upstream fix describes it: with the cursor on the base of a wide character
    // (wraparound off with a right margin, or a restored pending-wrap cursor), the engine
    // subtracted from a zero count.
    let cases = [
        "\x1b[?2027h\x1b[?7l\x1b[1;4H\u{2614}\x1b[?69h\x1b[1;4s\x1b[1;4H{VS}x",
        "\x1b[?2027h\x1b[?69h\x1b[1;4s\x1b[1;4HX\x1b7\x1b[1;5s\x1b[1;4H\u{2614}\x1b8{VS}x",
    ];
    for case in cases {
        let (mut plain, mut with) = (VtEngine::new(5, 3).unwrap(), VtEngine::new(5, 3).unwrap());
        plain.feed(case.replace("{VS}", "").as_bytes());
        with.feed(case.replace("{VS}", "\u{fe0e}").as_bytes());
        assert_eq!(plain.screen().unwrap().rows, with.screen().unwrap().rows);
    }
}

#[test]
fn a_graphics_command_with_a_stray_byte_in_a_value_never_reaches_the_engine() {
    // Found by `fuzz_terminal` under ReleaseSafe: `r=` followed by a non-ASCII byte and digits made
    // the engine spin and then abort with an integer overflow.
    for (cols, rows, cell) in [
        (80, 24, (0, 0)),
        (150, 40, (0, 0)),
        (150, 40, (10, 20)),
        (200, 60, (7, 13)),
    ] {
        for value in ["\u{98}4294967294", "\u{ff}4294967295", "\u{98}1"] {
            let mut e = VtEngine::new(cols, rows).unwrap();
            if cell.0 > 0 {
                e.set_cell_size(cell.0, cell.1).unwrap();
            }
            e.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=9;/wAA\x1b\\");
            let mut cmd = b"\x1b_Ga=p,i=9,r=".to_vec();
            cmd.extend_from_slice(value.as_bytes());
            cmd.extend_from_slice(b",c=154,w=40100,h=4294967295,X=168\x1b\\");
            // The same bytes with the stray byte as a lone invalid byte, as the fuzzer sent them.
            let raw: Vec<u8> = cmd
                .iter()
                .copied()
                .filter(|b| *b != 0xc2 && *b != 0xc3)
                .collect();
            e.feed(&cmd);
            e.feed(&raw);
            e.feed(b"\r\nalive");
            let s = e.screen().unwrap();
            assert!((0..usize::from(rows)).any(|y| text(&s, y).contains("alive")));
        }
    }
}

#[test]
fn a_graphics_command_hidden_behind_another_string_introducer_is_limited_like_any_other() {
    // fuzz_terminal case 0x12c58571f754c8ea: the engine reads ESC X, ESC ^ and an APC with
    // non-ASCII bytes before the `G` as graphics commands, and X=4294967295 overflowed it.
    for intro in ["_\u{d5}", "X", "^", "_\u{e9}", "X\u{e9}"] {
        let mut e = VtEngine::new(80, 24).unwrap();
        e.set_cell_size(10, 20).unwrap();
        e.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=9;/wAA\x1b\\");
        e.feed(format!("\x1b{intro}Ga=p,i=9,w=238,h=55,X=4294967295,z=1,U=0\x1b\\").as_bytes());
        e.feed(b"after\r\n");
        let s = e.screen().unwrap();
        assert!((0..24).any(|y| text(&s, y).contains("after")), "{intro:?}");
    }
}

/// Printing far past one page with a hyperlink open left the page state of the engine before 1.1
/// inconsistent; a safety-checked engine aborted the process.
#[test]
fn a_long_run_inside_an_open_hyperlink_does_not_corrupt_the_engine() {
    let mut e = VtEngine::new(80, 24).unwrap();
    e.feed(b"\x1b]8;;https://example.com/a\x1b\\");
    for _ in 0..75 {
        e.feed(&[b'a'; 4096]);
    }
    e.feed(b"\x1b]8;;\x1b\\\r\ndone");
    let s = e.screen().unwrap();
    assert!((0..24).any(|y| text(&s, y) == "done"));
}

/// Everything the engine gives back for these reads: the screen, the history, the replies and
/// the clipboard.
fn outcome(reads: &[&[u8]]) -> (Vec<Vec<Cell>>, String, String, Vec<String>) {
    let mut e = VtEngine::new(40, 10).unwrap();
    e.set_cell_size(10, 20).unwrap();
    for read in reads {
        e.feed(read);
    }
    let rows = e.screen().unwrap().rows;
    let history = e.history_text(0, 1000, true, false).unwrap().0;
    let replies = String::from_utf8_lossy(&e.take_replies()).into_owned();
    (rows, history, replies, e.take_clipboard())
}

#[test]
fn the_same_bytes_give_the_same_result_however_they_are_read() {
    let pieces: [&[u8]; 34] = [
        b"text ",
        "\u{65e5}\u{672c}\u{fe0e}\u{1f468}\u{200d}\u{1f469}".as_bytes(),
        b"\r\n",
        b"\x1b[31mred\x1b[0m",
        b"\x1b[5;5H",
        b"\x1b[2J",
        b"\x1b[c",
        b"\x1b[6n",
        b"\x1b[?2026$p",
        b"\x1b[>q",
        b"\x1b]52;c;aGk=\x07",
        b"\x1b]52;c;aGk=\x18",
        b"\x1b]99;i=1;title\x1b\\",
        b"\x1b]7501;state=working\x07",
        b"\x1b]5522;type=read;Lg==\x1b\\",
        b"\x1b]66;s=2;big\x07",
        b"\x1b]72;t=a;x\x07",
        b"\x1b]2;a title\x07",
        b"\x1b]8;;https://example.com\x07link\x1b]8;;\x07",
        b"\x1bP$qm\x1b\\",
        b"\x1bP$q\x9d52;c;aGk=\x1b\\",
        b"\x1bP+q544e\x1b\\",
        b"\x1b_Ga=T,f=24,s=1,v=1,i=3;/wAA\x1b\\",
        b"\x1b_Ga=t,f=24,s=1,v=1,i=4,m=1;/w\x1b\\",
        b"\x1b_Gm=0;AA\x1b\\",
        b"\x1b_Gm=0;AA\x18",
        b"\x1b_Ga=t,f=24,s=1,v=1,i=5;/wAA\x1a",
        b"\x1b_Ga=f,i=3,s=1,v=1;/wAA\x1b\\",
        b"\x1b_Ga=p,i=3,r=99999\x1b\\",
        b"\x1b_unknown\x9c",
        b"\x9d",
        b"\x90q",
        b"\x1b",
        b"\xf0\x9f",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    for case in 0..300 {
        let all: Vec<u8> = (0..1 + next(16))
            .flat_map(|_| pieces[next(pieces.len())])
            .copied()
            .collect();
        let whole = outcome(&[&all]);
        let single: Vec<&[u8]> = all.chunks(1).collect();
        assert_eq!(outcome(&single), whole, "case {case}, by byte: {all:?}");
        let (mut split, mut rest) = (Vec::new(), &all[..]);
        while !rest.is_empty() {
            let (read, tail) = rest.split_at(1 + next(rest.len()));
            split.push(read);
            rest = tail;
        }
        assert_eq!(outcome(&split), whole, "case {case}, split: {all:?}");
    }
}

#[test]
fn features_seyal_does_not_offer_put_nothing_in_the_programs_input() {
    let quiet: [&[u8]; 22] = [
        // Clipboard reads, and the newer clipboard protocol in both directions.
        b"\x1b]52;c;?\x07",
        b"\x1b]5522;type=read;Lg==\x1b\\",
        b"\x1b]5522;type=write\x1b\\\x1b]5522;type=wdata:mime=dGV4dC9wbGFpbg==;aGk=\x1b\\\x1b]5522;type=wdata\x1b\\",
        // Notifications, drag and drop, text sizing, program status.
        b"\x1b]99;i=1:p=?;\x1b\\",
        b"\x1b]99;i=1;hello\x1b\\",
        b"\x1b]9;hello\x07",
        b"\x1b]777;notify;a;b\x07",
        b"\x1b]72;t=a:x=1;text/plain\x1b\\",
        b"\x1b]66;s=2;x\x07",
        b"\x1b]7501;?\x1b\\",
        // The title, and what is on the screen or in memory.
        b"\x1b]2;echo hi;\x07\x1b[21t",
        b"secret\x1b[1;1;1;1;1;6*y",
        b"\x1b[?63;1n",
        // Settings and capabilities of the engine's own terminal entry.
        b"\x1bP$qm\x1b\\",
        b"\x1bP$q q\x1b\\",
        b"\x1bP+q544e;524742;4d73\x1b\\",
        // Window changes, visibility, colour scheme, animation.
        b"\x1b[8;50;100t",
        b"\x1b[?998n",
        b"\x1b[?2033h",
        b"\x1b[?996n",
        b"\x1b_Ga=f,i=1,s=1,v=1;/wAA\x1b\\",
        b"\x1b_Ga=a,i=1,s=3\x1b\\",
    ];
    for bytes in quiet {
        let mut e = VtEngine::new(80, 24).unwrap();
        e.set_cell_size(10, 20).unwrap();
        e.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=1,q=2;/wAA\x1b\\");
        e.feed(bytes);
        let shown = String::from_utf8_lossy(bytes).into_owned();
        assert_eq!(
            String::from_utf8_lossy(&e.take_replies()),
            "",
            "{shown:?} was answered"
        );
        assert_eq!(e.take_clipboard(), Vec::<String>::new(), "{shown:?}");
        assert_eq!((e.grid.0, e.grid.1), (80, 24), "{shown:?}");
        // The engine is back in its ground state.
        e.feed(b"\x1b[6n");
        assert!(e.take_replies().ends_with(b"R"), "{shown:?}");
    }
    // Asked whether it knows them, it says no.
    for mode in [2033, 5522, 9001] {
        let mut e = VtEngine::new(80, 24).unwrap();
        e.feed(format!("\x1b[?{mode}h\x1b[?{mode}$p").as_bytes());
        assert_eq!(e.take_replies(), format!("\x1b[?{mode};0$y").as_bytes());
    }
}

#[test]
fn a_cancelled_graphics_command_loads_nothing() {
    for end in ["\x18", "\x1a"] {
        let mut e = VtEngine::new(80, 24).unwrap();
        e.feed(format!("\x1b_Ga=t,f=24,s=1,v=1,i=5;/wAA{end}after").as_bytes());
        assert!(e.image(5).is_none());
        assert_eq!(text(&e.screen().unwrap(), 0), "after");
        // Halfway through a chunked load: the load goes on with the next chunk.
        e.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=6,m=1;/wAA\x1b\\");
        e.feed(format!("\x1b_Gm=0;AAAA{end}").as_bytes());
        assert!(e.image(6).is_none());
        e.feed(b"\x1b_Gm=0;\x1b\\");
        assert_eq!(e.image(6).unwrap().rgba, [255, 0, 0, 255]);
    }
}

#[test]
fn a_program_cannot_have_the_engine_read_a_file() {
    // The name the protocol asks of a temporary file, which an engine that reads it deletes.
    let path =
        std::env::temp_dir().join(format!("tty-graphics-protocol-{}.rgb", std::process::id()));
    std::fs::write(&path, [255, 0, 0]).unwrap();
    let name = seyal_protocol::screen_sync::b64_encode(path.to_str().unwrap().as_bytes());
    for medium in ["f", "t", "s"] {
        let mut e = VtEngine::new(80, 24).unwrap();
        e.feed(format!("\x1b_Ga=t,t={medium},f=24,s=1,v=1,i=5;{name}\x1b\\").as_bytes());
        assert!(e.image(5).is_none(), "medium {medium}");
        assert!(path.exists(), "medium {medium} deleted the file");
    }
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn styled_history_is_text_and_styles_with_the_columns_kept() {
    let mut e = VtEngine::new(20, 3).unwrap();
    e.feed(b"\x1b[1mname\x1b[0m\x1b[1;12H\x1b]8;;https://host.example/x\x1b\\size\x1b]8;;\x1b\\");
    let (styled, _) = e.history_text(0, 3, true, false).unwrap();
    assert!(
        styled.contains("\x1b[1mname       \x1b[0msize"),
        "{styled:?}"
    );
    assert!(!styled.contains("host.example"), "{styled:?}");
}

#[test]
fn extending_with_nothing_to_extend_starts_a_selection_there() {
    let mut e = VtEngine::new(20, 4).unwrap();
    e.feed(b"hello world");
    let drag = |e: &mut VtEngine, from: u16, to: u16| {
        e.select(Select::Extend { x: from, y: 0 }).unwrap();
        assert_eq!(selected(e), "", "a press alone selects nothing");
        e.select(Select::Extend { x: to, y: 0 }).unwrap();
        selected(e)
    };
    assert_eq!(drag(&mut e, 0, 4), "hello");
    // After a program's click cleared the selection.
    e.select(Select::Clear).unwrap();
    assert_eq!(drag(&mut e, 10, 6), "world");
    // The program switched screens, so the old start means nothing here, both ways.
    e.feed(b"\x1b[?1049h\x1b[Hother text");
    assert_eq!(drag(&mut e, 0, 4), "other");
    e.feed(b"\x1b[?1049l");
    e.select(Select::Clear).unwrap();
    assert_eq!(drag(&mut e, 0, 4), "hello");
    // An existing start is still extended.
    e.select(Select::Extend { x: 10, y: 0 }).unwrap();
    assert_eq!(selected(&mut e), "hello world");
}

#[test]
fn carried_state_puts_a_new_terminal_in_the_programs_input_modes_and_colours() {
    let light = Theme::seyal_light();
    let mut old = VtEngine::new(20, 4).unwrap();
    old.set_theme(Some(&light)).unwrap();
    assert_eq!(old.carried_state(), "", "a plain shell needs nothing");
    old.feed(
        b"\x1b[?1h\x1b=\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[?1007l",
    );
    old.feed(b"\x1b[>5u\x1b[>4;2m\x1b]11;#102030\x07");
    let mut new = VtEngine::new(20, 4).unwrap();
    new.set_theme(Some(&light)).unwrap();
    new.feed(old.carried_state().as_bytes());
    assert!(new.take_replies().is_empty(), "the program is told nothing");
    assert_eq!(new.carried_state(), old.carried_state());
    let screen = new.screen().unwrap();
    assert!(screen.mouse);
    assert_eq!(screen.background, Rgb(0x10, 0x20, 0x30));
    assert_eq!(screen.foreground, light.foreground, "the theme's own");
    let event = MouseEvent {
        action: MouseAction::Press,
        button: Some(MouseButton::Left),
        x: 4,
        y: 1,
        mods: Mods::default(),
    };
    for e in [&mut old, &mut new] {
        e.set_cell_size(10, 18).unwrap();
        assert_eq!(e.encode_mouse(&event).unwrap(), b"\x1b[<0;5;2M");
        assert!(e.bracketed_paste());
        assert_eq!(e.focus_report(true), b"\x1b[I");
    }
    // The program's reset still leads back to the theme.
    new.feed(b"\x1b]111\x07\x1b[?1003;1002;1000l");
    let screen = new.screen().unwrap();
    assert_eq!(screen.background, light.background);
    assert!(!screen.mouse);
}

#[test]
fn ctrl_with_i_m_and_bracket_types_tab_return_and_escape_unless_the_program_can_tell_them_apart() {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let chords = [('i', "\t", "105"), ('m', "\r", "109"), ('[', "\x1b", "91")];
    for (c, control, code) in chords {
        // The action path supplies no text; a window may supply the control code or the letter.
        for text in [None, Some(control.to_owned()), Some(c.to_string())] {
            let enc = |modes: &[u8]| {
                let mut e = VtEngine::new(80, 24).unwrap();
                e.feed(modes);
                let bytes = e.encode_key(&press(Key::Char(c), ctrl, text.as_deref()));
                String::from_utf8(bytes.unwrap()).unwrap()
            };
            assert_eq!(enc(b""), control, "Ctrl+{c} {text:?}");
            // Level 1 leaves the keys with a well-known meaning alone.
            assert_eq!(enc(b"\x1b[>4;1m"), control, "Ctrl+{c} {text:?}");
            assert_eq!(enc(b"\x1b[>4;2m"), format!("\x1b[27;5;{code}~"));
            assert_eq!(enc(b"\x1b[>1u"), format!("\x1b[{code};5u"));
            assert_eq!(enc(b"\x1b[>1u\x1b[<u"), control, "Ctrl+{c} {text:?}");
        }
    }
}

/// The text of the whole screen as a drag from its first to its last cell copies it.
fn copied(e: &mut VtEngine) -> String {
    let screen = e.screen().unwrap();
    let (x, y) = (screen.cols - 1, screen.rows.len() as u16 - 1);
    let unit = SelectUnit::Cell;
    e.select(Select::Start { x: 0, y: 0, unit }).unwrap();
    e.select(Select::Extend { x, y }).unwrap();
    let text = selected(e);
    e.select(Select::Clear).unwrap();
    text
}

#[test]
fn a_handoff_replay_keeps_soft_wraps_and_only_those() {
    let cases: [(&str, &[u8], &[bool]); 9] = [
        ("one wrap", b"abcdefghijkl\r\nnext", &[true]),
        ("two wraps", b"abcdefghijklmnopqrstuvwxy", &[true, true]),
        ("a full row that ended", b"abcdefghij\r\nklm", &[false]),
        ("blanks at the wrap", b"abcdefg       hij", &[true]),
        (
            "a wide character over the edge",
            "abcdefghi界jk".as_bytes(),
            &[true],
        ),
        (
            "a wide character at the edge",
            "abcdefgh界jk".as_bytes(),
            &[true],
        ),
        ("colours", b"\x1b[41mabcdefgh\x1b[1;32mijkl\x1b[0m", &[true]),
        ("a rest since erased", b"abcdefghijkl\x1b[2K", &[true]),
        (
            "a full-screen program",
            b"\x1b[?1049h\x1b[Habcdefghijkl",
            &[true],
        ),
    ];
    for (what, output, wrapped) in cases {
        let mut old = VtEngine::new(10, 5).unwrap();
        old.feed(output);
        let before = old.screen().unwrap();
        let mut want = wrapped.to_vec();
        want.resize(5, false);
        assert_eq!(before.wrapped, want, "{what}: before");
        let mut new = VtEngine::new(10, 5).unwrap();
        new.feed(old.history_replay().unwrap().text.as_bytes());
        let after = new.screen().unwrap();
        assert_eq!(after.wrapped, want, "{what}: after");
        assert_eq!(after.cursor, before.cursor, "{what}");
        assert_eq!(after.scroll.history, 0, "{what}: nothing scrolled away");
        for y in 0..5 {
            assert_eq!(text(&after, y), text(&before, y), "{what}: row {y}");
            let look = |s: &Screen| {
                s.rows[y]
                    .iter()
                    .map(|c| (c.bg, c.flags))
                    .collect::<Vec<_>>()
            };
            assert_eq!(look(&after), look(&before), "{what}: row {y}");
        }
        assert_eq!(copied(&mut new), copied(&mut old), "{what}");
    }
}

#[test]
fn a_wrapped_row_whose_last_character_is_drawn_narrower_after_a_handoff_still_ends_at_the_edge() {
    // The program had the terminal draw a heart with an emoji selector two cells wide.
    let mut old = VtEngine::new(10, 4).unwrap();
    old.feed("\x1b[?2027habc❤\u{fe0f}efghijkl\r\nend".as_bytes());
    assert_eq!(old.screen().unwrap().wrapped, [true, false, false, false]);
    // The successor draws it one cell wide.
    let mut new = VtEngine::new(10, 4).unwrap();
    new.feed(b"\x1b[?2027l");
    new.feed(old.history_replay().unwrap().text.as_bytes());
    let after = new.screen().unwrap();
    assert_eq!(after.wrapped, [true, false, false, false]);
    assert_eq!(text(&after, 1), text(&old.screen().unwrap(), 1));
    assert_eq!(text(&after, 2), "end");
}

#[test]
fn a_handoff_replay_keeps_the_rows_of_a_program_that_turned_clustering_off() {
    // A thumb and its skin tone in two cells each, split by the edge.
    let mut old = VtEngine::new(12, 6).unwrap();
    old.feed("\x1b[?2027lcommit: hi\u{1f44d}\u{1f3fd}\r\nline two\r\nline three".as_bytes());
    let before = old.screen().unwrap();
    assert!(before.wrapped[0]);
    let mut new = VtEngine::new(12, 6).unwrap();
    new.feed(old.history_replay().unwrap().text.as_bytes());
    new.feed(old.carried_state().as_bytes());
    let after = new.screen().unwrap();
    assert_eq!(after.wrapped, before.wrapped);
    assert_eq!(after.cursor, before.cursor);
    for y in 0..6 {
        assert_eq!(text(&after, y), text(&before, y), "row {y}");
    }
    assert!(new.carried_state().contains("\x1b[?2027l"));
}
