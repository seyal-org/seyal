//! Recorder and runtime tests for the pane timeline.
use super::*;
use crate::runtime::Runtime;
use seyal_protocol::screen_sync::Mirror;

fn cfg() -> Config {
    Config {
        states: true,
        snapshots: true,
        interval_ms: 10_000,
        pane_bytes: 4 << 20,
        total_bytes: 32 << 20,
        max_age_ms: 60 * 60_000,
    }
}

fn screen(lines: &[&str], cols: u16) -> Arc<Screen> {
    let rows = lines
        .iter()
        .map(|l| {
            let mut r: Vec<Cell> = l
                .chars()
                .map(|c| Cell {
                    text: c.to_string(),
                    ..Default::default()
                })
                .collect();
            r.resize(usize::from(cols), Cell::default());
            r
        })
        .collect::<Vec<_>>();
    Arc::new(Screen {
        cols,
        wrapped: vec![false; rows.len()],
        rows,
        ..Default::default()
    })
}

fn view(s: &Arc<Screen>, generation: u64, exited: bool) -> Option<View<'_>> {
    Some(View {
        screen: s,
        generation,
        exited,
    })
}

fn text_of(frame: &Value) -> String {
    let mut m = Mirror::default();
    m.apply(&frame["frame"]).unwrap();
    m.screen
        .rows
        .iter()
        .map(|r| row_text(r))
        .collect::<Vec<_>>()
        .join("\n")
}

const WORK: Option<(State, &str)> = Some((State::Working, "agent_report"));
const IDLE: Option<(State, &str)> = Some((State::Idle, "agent_report"));
fn id(s: &str) -> String {
    s.to_owned()
}

#[test]
fn states_become_segments_and_only_a_change_adds_one() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    for (t, st) in [
        (0, WORK),
        (500, WORK),
        (1000, IDLE),
        (1500, IDLE),
        (2000, WORK),
    ] {
        r.observe(&cfg(), "s", t, st, None, &none);
    }
    let (segs, snaps, truncated) = r.listing("s", 0, 100, 2500);
    assert_eq!(segs.len(), 3);
    assert_eq!(segs[0]["state"], "working");
    assert_eq!(segs[0]["end_ms"], 1000);
    assert_eq!(segs[2]["end_ms"], Value::Null);
    assert!(snaps.is_empty() && !truncated);
    // since_ms drops segments that ended before it.
    assert_eq!(r.listing("s", 1200, 100, 2500).0.len(), 2);
    assert_eq!(r.listing("s", 0, 2, 2500).0.len(), 2);
    assert!(r.listing("s", 0, 2, 2500).2);
}

#[test]
fn segments_are_capped_and_expire_by_age() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    for i in 0..(MAX_SEGMENTS as u64 * 2) {
        let st = if i % 2 == 0 { WORK } else { IDLE };
        r.observe(&cfg(), "s", i * 10, st, None, &none);
    }
    assert_eq!(r.rings["s"].segments.len(), MAX_SEGMENTS);
    let mut c = cfg();
    c.max_age_ms = 1000;
    r.observe(&c, "s", 1_000_000, IDLE, None, &none);
    assert_eq!(
        r.rings["s"].segments.len(),
        1,
        "the segment covering the cutoff stays"
    );
}

#[test]
fn a_replaced_session_starts_a_new_ring() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    r.observe(&cfg(), "old", 0, WORK, None, &none);
    r.observe(&cfg(), "new", 5, IDLE, None, &none);
    assert_eq!(r.listing("new", 0, 10, 10).0.len(), 1);
    r.retain(&HashSet::from([id("new")]));
    assert!(r.listing("old", 0, 10, 10).0.is_empty());
}

#[test]
fn snapshots_off_keep_no_screen_and_turning_them_off_drops_them() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let s = screen(&["hello"], 10);
    let mut c = cfg();
    c.snapshots = false;
    r.observe(&c, "s", 0, WORK, view(&s, 1, false), &none);
    assert!(r.rings["s"].snaps.is_empty() && r.rings["s"].last.is_none());
    r.observe(&cfg(), "s", 100, WORK, view(&s, 1, false), &none);
    assert_eq!(r.rings["s"].snaps.len(), 1);
    r.observe(&c, "s", 200, WORK, view(&s, 1, false), &none);
    assert!(r.rings["s"].snaps.is_empty());
    assert_eq!(
        r.rings["s"].bytes(),
        r.rings["s"].segments.len() * SEGMENT_COST
    );
}

#[test]
fn state_change_saves_the_screen_before_and_after_and_a_frame_round_trips() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let a = screen(&["building"], 12);
    let b = screen(&["done ok"], 12);
    r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
    r.observe(&cfg(), "s", 2000, IDLE, view(&b, 2, false), &none);
    let (_, snaps, _) = r.listing("s", 0, 10, 3000);
    let causes: Vec<_> = snaps.iter().map(|s| s["cause"].as_str().unwrap()).collect();
    assert_eq!(causes, ["interval", "state"], "{snaps:?}");
    let f = r.frame("s", None, Some(1999)).unwrap();
    assert!(text_of(&f).contains("building"));
    let f = r.frame("s", None, Some(2500)).unwrap();
    assert!(text_of(&f).contains("done ok"));
    assert!(r.frame("s", None, None).is_none());
    let first = snap_number(snaps[0]["id"].as_str().unwrap()).unwrap();
    assert!(text_of(&r.frame("s", Some(first), None).unwrap()).contains("building"));
}

#[test]
fn interval_snapshots_wait_for_the_interval_and_for_a_change() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let a = screen(&["a"], 4);
    let b = screen(&["b"], 4);
    r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
    r.observe(&cfg(), "s", 5_000, WORK, view(&b, 2, false), &none);
    assert_eq!(r.rings["s"].snaps.len(), 1, "inside the interval");
    r.observe(&cfg(), "s", 11_000, WORK, view(&b, 2, false), &none);
    assert_eq!(
        r.rings["s"].snaps.len(),
        2,
        "the change inside the interval is taken now"
    );
    r.observe(&cfg(), "s", 12_000, WORK, view(&b, 2, false), &none);
    assert_eq!(r.rings["s"].snaps.len(), 2, "no change");
    let c = screen(&["c"], 4);
    r.observe(&cfg(), "s", 13_000, WORK, view(&c, 3, false), &none);
    assert_eq!(r.rings["s"].snaps.len(), 2, "inside the interval");
    r.observe(&cfg(), "s", 21_000, WORK, view(&c, 3, false), &none);
    assert_eq!(r.rings["s"].snaps.len(), 3);
}

#[test]
fn exit_takes_one_last_snapshot_once() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let a = screen(&["bye"], 4);
    let end = Some((State::Done, "session_exit"));
    r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
    r.observe(&cfg(), "s", 100, end, view(&a, 1, true), &none);
    r.observe(&cfg(), "s", 200, end, view(&a, 1, true), &none);
    let causes: Vec<_> = r.rings["s"].snaps.iter().map(|s| s.cause.name()).collect();
    assert_eq!(causes, ["interval", "exit"]);
    assert!(r.frame("s", None, Some(150)).unwrap()["frame"]["exited"] == true);
}

#[test]
fn nothing_is_saved_while_the_view_is_scrolled_back() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let live = screen(&["live"], 6);
    let mut old = (*screen(&["old output"], 12)).clone();
    old.scroll.offset = 3;
    let old = Arc::new(old);
    r.observe(&cfg(), "s", 0, WORK, view(&old, 1, false), &none);
    r.observe(&cfg(), "s", 50_000, IDLE, view(&old, 2, false), &none);
    assert!(r.rings["s"].snaps.is_empty());
    // A change of state saves the live screen held before scrolling, never the scrolled view.
    r.observe(&cfg(), "s", 60_000, WORK, view(&live, 3, false), &none);
    r.observe(&cfg(), "s", 61_000, IDLE, view(&old, 4, false), &none);
    // Not vacuous: the live screen was saved, and only it.
    assert!(!r.rings["s"].snaps.is_empty());
    let mut saw_live = false;
    for snap in &r.rings["s"].snaps {
        let f = r.frame("s", Some(snap.id), None).unwrap();
        assert!(!text_of(&f).contains("old output"));
        saw_live |= text_of(&f).contains("live");
    }
    assert!(saw_live);
}

#[test]
fn no_header_state_closes_the_open_segment_as_unknown() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    r.observe(&cfg(), "s", 0, WORK, None, &none);
    r.observe(&cfg(), "s", 500, None, None, &none);
    r.observe(&cfg(), "s", 1000, None, None, &none);
    r.observe(&cfg(), "s", 1500, WORK, None, &none);
    let (segs, _, _) = r.listing("s", 0, 10, 2000);
    let states: Vec<_> = segs.iter().map(|s| s["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["working", "unknown", "working"]);
    assert_eq!(segs[0]["end_ms"], 500);
    assert_eq!(segs[1]["end_ms"], 1500);
    // A pane that never had a state records nothing for "no state".
    r.observe(&cfg(), "t", 0, None, None, &none);
    assert!(r.listing("t", 0, 10, 10).0.is_empty());
}

#[test]
fn times_come_back_as_wall_time_and_requests_are_read_as_wall_time() {
    let mut r = Recorder::at(1_000_000);
    let none = |t: &str| t.to_owned();
    let a = screen(&["x"], 4);
    r.observe(&cfg(), "s", 100, WORK, view(&a, 1, false), &none);
    let (segs, snaps, _) = r.listing("s", 0, 10, 200);
    assert_eq!(segs[0]["start_ms"], 1_000_100);
    assert_eq!(snaps[0]["at_ms"], 1_000_100);
    assert!(r.frame("s", None, Some(1_000_099)).is_none());
    assert_eq!(
        r.frame("s", None, Some(1_000_100)).unwrap()["at_ms"],
        1_000_100
    );
    assert!(
        r.frame("s", None, Some(5)).is_none(),
        "before the recorder existed"
    );
}

#[test]
fn a_held_screen_counts_against_the_caps_and_is_dropped_when_too_big() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let a = screen(&["x"; 24], 80);
    let held = screen_bytes(&a);
    assert!(held > 24 * 80 * std::mem::size_of::<Cell>());
    r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
    assert!(r.rings["s"].bytes() >= held, "last is counted");
    // A pane cap below the held screen leaves no pinned screen.
    let mut c = cfg();
    c.pane_bytes = held / 2;
    r.observe(&c, "s", 100, WORK, view(&a, 2, false), &none);
    assert!(r.rings["s"].last.is_none());
    assert!(r.bytes_of("s") <= c.pane_bytes);
    // The total cap counts it too.
    let mut r = Recorder::at(0);
    for name in ["a", "b", "c"] {
        r.observe(&cfg(), name, 0, WORK, view(&a, 1, false), &none);
    }
    let mut c = cfg();
    c.total_bytes = held * 2;
    r.observe(&c, "a", 100, WORK, view(&a, 1, false), &none);
    assert!(r.total_bytes() <= c.total_bytes);
}

#[test]
fn segments_count_against_a_small_total_and_no_pane_is_forgotten() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let mut c = cfg();
    c.total_bytes = 20 * SEGMENT_COST;
    for pane in 0..4 {
        for i in 0..30u64 {
            let st = if i % 2 == 0 { WORK } else { IDLE };
            r.observe(&c, &format!("p{pane}"), i * 10, st, None, &none);
        }
    }
    assert!(r.total_bytes() <= c.total_bytes, "{}", r.total_bytes());
    assert_eq!(r.rings.len(), 4);
    assert!(r.rings.values().all(|g| !g.segments.is_empty()));
}

#[test]
fn a_secret_split_over_framed_rows_of_a_full_screen_program_is_hidden() {
    let mut r = Recorder::at(0);
    let secret = ["SNTL", "0123456789abcdef"].join("-");
    let (head, tail) = secret.split_at(9);
    let mask = |t: &str| t.replace(secret.as_str(), "***");
    // Two rows of a drawn frame, not soft-wrapped: neither row holds the whole secret.
    let rows = [
        format!("\u{2502} key {head} \u{2502}"),
        format!("\u{2502} {tail} done \u{2502}"),
        "plain".to_owned(),
    ];
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let s = screen(&refs, 40);
    r.observe(&cfg(), "s", 0, WORK, view(&s, 1, false), &mask);
    let t = text_of(&r.frame("s", None, Some(0)).unwrap());
    assert!(!t.contains(head) && !t.contains(tail), "{t}");
    assert!(t.contains("[redacted]") && t.contains("plain"), "{t}");
}

#[test]
fn identical_rows_share_one_allocation_and_count_once() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let lines = vec!["same line"; 20];
    let a = screen(&lines, 16);
    r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
    let ring = &r.rings["s"];
    let snap = &ring.snaps[0];
    assert_eq!(ring.rows.len(), 1);
    assert!(snap.rows.windows(2).all(|w| Arc::ptr_eq(&w[0], &w[1])));
    assert_eq!(ring.row_bytes, snap.rows[0].len() + ROW_COST);
    // The same screen again adds no row bytes.
    let before = ring.row_bytes;
    let b = screen(&lines, 16);
    r.observe(&cfg(), "s", 30_000, IDLE, view(&b, 2, false), &none);
    assert_eq!(r.rings["s"].row_bytes, before);
    // Dropping every snapshot releases every row.
    while r.rings.get_mut("s").unwrap().drop_oldest_snapshot() {}
    assert!(r.rings["s"].rows.is_empty() && r.rings["s"].row_bytes == 0);
}

#[test]
fn caps_hold_under_a_flood_of_changing_screens() {
    let mut r = Recorder::at(0);
    let none = |t: &str| t.to_owned();
    let mut c = cfg();
    c.interval_ms = 0;
    c.pane_bytes = 256 * 1024;
    c.total_bytes = 768 * 1024;
    for i in 0..3000u64 {
        let lines: Vec<String> = (0..24)
            .map(|l| format!("flood {i} line {l} {}", "x".repeat(40)))
            .collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let s = screen(&refs, 80);
        for session in ["a", "b", "c"] {
            let st = if i % 7 == 0 { WORK } else { IDLE };
            r.observe(&c, session, i * 100, st, view(&s, i + 1, false), &none);
        }
        assert!(r.total_bytes() <= c.total_bytes, "total at {i}");
        for session in ["a", "b", "c"] {
            assert!(r.bytes_of(session) <= c.pane_bytes, "pane at {i}");
            assert!(r.rings[session].snaps.len() <= MAX_SNAPSHOTS);
        }
    }
    assert!(
        r.rings["a"].snaps.len() > 1,
        "something is still kept: {:?}",
        r.rings
            .iter()
            .map(|(k, v)| (k.clone(), v.snaps.len(), v.bytes(), v.row_bytes))
            .collect::<Vec<_>>()
    );
}

#[test]
fn masking_changes_a_secret_even_across_wrapped_rows_and_drops_images() {
    let mut r = Recorder::at(0);
    let secret = &["SNTL", "0123456789abcdef"].join("-");
    let mask = |t: &str| t.replace(secret.as_str(), "***");
    // The secret wraps from row 0 into row 1.
    let mut s = (*screen(&["xx SNTL-01234567", "89abcdef tail", "plain"], 16)).clone();
    s.wrapped = vec![true, false, false];
    s.title = format!("t {secret}");
    s.cwd = Some(format!("/tmp/{secret}"));
    s.images = vec![seyal_protocol::screen::ImagePlacement {
        id: 1,
        generation: 1,
        col: 0,
        row: 0,
        x_offset: 0,
        y_offset: 0,
        width: 1,
        height: 1,
        cols: 1,
        rows: 1,
        source: [0; 4],
        z: 0,
    }];
    let s = Arc::new(s);
    r.observe(&cfg(), "s", 0, WORK, view(&s, 1, false), &mask);
    let f = r.frame("s", None, Some(0)).unwrap();
    let t = text_of(&f);
    assert!(t.contains("***") && t.contains("plain"), "{t}");
    assert!(!f.to_string().contains(secret));
    let raw =
        seyal_protocol::screen_sync::b64_decode(f["frame"]["data"].as_str().unwrap()).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("SNTL"));
    assert_eq!(f["frame"]["meta"]["images"], json!([]));
    assert_eq!(f["frame"]["meta"]["title"], "t ***");
}

/// Measured, not estimated: run with `--nocapture` to print bytes and CPU per snapshot,
/// through the same masking the runtime uses (credential shapes and a configured literal).
#[test]
fn snapshot_cost_is_measured_and_small() {
    let mask = masker(vec!["not-on-screen-literal".into()]);
    for (rows, cols) in [(24usize, 80u16), (50, 200)] {
        // Distinct, coloured text on every cell: the high-water case.
        let mut s = Screen {
            cols,
            ..Default::default()
        };
        for r in 0..rows {
            s.rows.push(
                (0..usize::from(cols))
                    .map(|c| Cell {
                        text: char::from(b'a' + ((r + c) % 26) as u8).to_string(),
                        fg: Rgb((c % 7) as u8 * 30, 120, (r % 5) as u8 * 40),
                        ..Default::default()
                    })
                    .collect(),
            );
            s.wrapped.push(false);
        }
        let held = screen_bytes(&s);
        let s = Arc::new(s);
        let mut r = Recorder::at(0);
        let mut c = cfg();
        c.interval_ms = 0;
        let n = 200u64;
        let start = std::time::Instant::now();
        for i in 0..n {
            r.observe(&c, "s", i, None, view(&s, i + 1, false), &mask);
        }
        let per = start.elapsed().as_micros() as f64 / n as f64;
        let ring = &r.rings["s"];
        let one = {
            let mut r1 = Recorder::at(0);
            r1.observe(&c, "s", 0, None, view(&s, 1, false), &mask);
            r1.rings["s"].bytes() - screen_bytes(&s)
        };
        println!(
            "snapshot {rows}x{cols}: {one} bytes distinct, {per:.1} us each with masking; held screen estimate {held} bytes; identical repeats: {} kept, {} bytes total",
            ring.snaps.len(),
            ring.bytes()
        );
        assert!(
            per < 20_000.0,
            "a snapshot should cost well under 20 ms: {per} us"
        );
        assert!(one <= MAX_ONE_SNAPSHOT);
    }
}

#[test]
fn closing_a_session_drops_its_ring() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "mux.undo_close_secs", "value": 0}),
    )
    .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    let wait = |what: &str, f: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < end {
            if f() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    };
    wait("a ring", &|| rt.timeline.locked().rings_len() == 1);
    rt.call("pane.close", json!({"pane": pane, "confirm": true}))
        .unwrap();
    wait("the ring to go with its session", &|| {
        rt.timeline.locked().rings_len() == 0
    });
}

/// Measured: what one 500 ms check costs with agents present. The old check called the full
/// `agent.list` (observing every agent's screen) and read the header status from it.
#[test]
fn the_check_is_cheap_next_to_the_agent_list_it_replaced() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    for i in 0..4 {
        let tab = rt
            .call(
                "tab.create",
                json!({"workspace": ws, "argv": ["/bin/sh", "-c", format!("sleep 3{i}")]}),
            )
            .unwrap();
        let pane = tab["pane"].as_str().unwrap().to_owned();
        rt.call("pane.report", json!({"pane": pane, "state": "working"}))
            .unwrap();
    }
    let time = |f: &dyn Fn()| {
        f();
        let start = std::time::Instant::now();
        for _ in 0..100 {
            f();
        }
        start.elapsed().as_micros() as f64 / 100.0
    };
    let old = time(&|| {
        let _ = rt.call("agent.list", json!({}));
    });
    let new = time(&|| {
        let _ = rt.agent_status_views();
    });
    let tick = time(&|| rt.track_timeline());
    println!(
        "4 agents: agent.list {old:.1} us, agent_status_views {new:.1} us, whole track_timeline {tick:.1} us per check"
    );
    assert!(new < old);
}

#[test]
fn background_comes_from_the_reported_wait_and_nothing_else_changes() {
    let bg = json!({"report": {"state": "idle", "wait": {"kind": "background"}}});
    let plain = json!({"report": {"state": "idle", "wait": {"kind": null}}});
    let idle = Some(("idle", "agent_report"));
    assert_eq!(state_of(idle, Some(&bg)).unwrap().0, State::Background);
    assert_eq!(state_of(idle, Some(&plain)).unwrap().0, State::Idle);
    // A shell's idle prompt is not background work, whatever an agent elsewhere says.
    assert_eq!(
        state_of(Some(("idle", "shell_integration")), Some(&bg))
            .unwrap()
            .0,
        State::Idle
    );
    assert_eq!(
        state_of(Some(("approval", "runtime_approval")), Some(&bg))
            .unwrap()
            .0,
        State::NeedsYou
    );
    assert!(state_of(None, Some(&bg)).is_none());
}

#[test]
fn a_pane_that_leaves_the_scope_ends_its_open_segment_as_unknown_once() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    let states = || -> Vec<String> {
        let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
        t["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["state"].as_str().unwrap().to_owned())
            .collect()
    };
    let wait = |what: &str, f: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < end {
            if f() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    };
    wait("working", &|| states() == ["working"]);
    // The agent goes away: the pane is out of scope (`agents`), so nothing checks it again.
    rt.agents.locked().clear();
    wait("unknown", &|| states() == ["working", "unknown"]);
    std::thread::sleep(std::time::Duration::from_millis(1200));
    assert_eq!(
        states(),
        ["working", "unknown"],
        "ended once, not repeatedly"
    );
    let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
    assert_eq!(t["recording"]["states"], false, "{t}");
}

fn agent_named(name: &str, pane: &str, session: &str) -> crate::agent::Agent {
    let now = std::time::Instant::now();
    crate::agent::Agent {
        run: crate::agents::runs::Identity::observed(),
        name: name.into(),
        kind: "test".into(),
        pane: Some(pane.into()),
        session: session.into(),
        unplaced_start: false,
        discovered_pgid: None,
        parent: None,
        role: None,
        lifetime: Default::default(),
        report: None,
        approval_guard: None,
        submission_generation: 0,
        report_generation: 0,
        submission_report: None,
        submission_seq: 0,
        awaiting_reported_idle: false,
        reported_work: None,
        completion_emitted: false,
        provider_session: None,
        observed_provider_session: None,
        transcript: None,
        created: now,
        state_since: now,
        state_since_ms: 0,
        observed_work_ended: None,
        last_state: crate::agent::State::Unknown,
        last_display_state: crate::agent::State::Unknown,
        last_wait: None,
        wait_since: now,
        turn_record: Default::default(),
        conversation: Default::default(),
    }
}

fn pane_with_agent(rt: &Arc<Runtime>, ws: &str) -> (String, String) {
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    let session = rt.pane_session(&pane).unwrap();
    (pane, session)
}

fn workspace(rt: &Arc<Runtime>) -> String {
    rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn two_agents_on_one_pane_resolve_by_name_like_the_panel() {
    let rt = Runtime::new();
    let ws = workspace(&rt);
    let (pane, _) = pane_with_agent(&rt, &ws);
    // Eight agents on the pane. Each carries its own name as its session label, so the order of
    // the views shows the order the agents were read in. Unsorted, a hash map would give them
    // in an arbitrary order (1 in 40320 to match by chance).
    {
        let mut agents = rt.agents.locked();
        agents.clear();
        for n in 0..8 {
            let name = format!("a{n}");
            agents.insert(name.clone(), agent_named(&name, &pane, &name));
        }
    }
    let order: Vec<String> = rt
        .agent_status_views()
        .into_iter()
        .map(|(p, s, _)| {
            assert_eq!(p, pane);
            s
        })
        .collect();
    let want: Vec<String> = (0..8).map(|n| format!("a{n}")).collect();
    assert_eq!(order, want, "read in name order, so the later name wins");
}

#[test]
fn an_agent_on_another_pane_does_not_keep_this_pane_in_scope() {
    let rt = Runtime::new();
    let ws = workspace(&rt);
    let (pane, session) = pane_with_agent(&rt, &ws);
    let (other, _) = pane_with_agent(&rt, &ws);
    let states = |p: &str| -> Vec<String> {
        let t = rt.call("pane.timeline", json!({"pane": p})).unwrap();
        t["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["state"].as_str().unwrap().to_owned())
            .collect()
    };
    let wait = |what: &str, f: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < end {
            if f() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    };
    wait("both working", &|| {
        states(&pane) == ["working"] && states(&other) == ["working"]
    });
    // The first pane's agent now claims another pane of the same session (and the other pane's
    // agent stays, so the check takes the main loop, not the early return).
    for a in rt.agents.locked().values_mut() {
        if a.pane.as_deref() == Some(pane.as_str()) {
            a.pane = Some("elsewhere".into());
            assert_eq!(a.session, session);
        }
    }
    wait("unknown", &|| states(&pane) == ["working", "unknown"]);
    assert_eq!(
        states(&other),
        ["working"],
        "the pane still in scope is untouched"
    );
    let t = rt.call("pane.timeline", json!({"pane": pane})).unwrap();
    assert_eq!(t["recording"]["states"], false, "{t}");
    let t = rt.call("pane.timeline", json!({"pane": other})).unwrap();
    assert_eq!(t["recording"]["states"], true, "{t}");
}
