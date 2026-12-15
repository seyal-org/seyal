//! Screen sync: diffs equal full snapshots, resume, backpressure, and a follower across a
//! client reconnect (the window closing and reopening).
mod common;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    client::Client,
    engine::api::Screen,
    runtime::Runtime,
    screen_client::{ImageFetch, ScreenFollower},
    screen_sync::{ApplyError, Mirror},
    server,
};

fn text(screen: &Screen) -> String {
    screen
        .rows
        .iter()
        .map(|r| r.iter().map(|c| c.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn shell(rt: &Arc<Runtime>, cols: u16, rows: u16) -> String {
    rt.call(
        "session.create",
        json!({"argv":["/bin/sh","-i"],"cols":cols,"rows":rows}),
    )
    .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn sync(rt: &Arc<Runtime>, held: &[(&str, u64)], epoch: Option<u64>, wait: u64) -> Value {
    let sessions: Vec<_> = held
        .iter()
        .map(|(s, g)| json!({"session": s, "generation": g}))
        .collect();
    rt.call(
        "screen.sync",
        json!({"version":1,"epoch":epoch,"sessions":sessions,"wait_ms":wait}),
    )
    .unwrap()
}

/// Pull until `want` shows on the mirrored screen; returns how many frames were diffs.
fn follow_until(
    rt: &Arc<Runtime>,
    id: &str,
    m: &mut Mirror,
    epoch: &mut Option<u64>,
    want: &str,
) -> usize {
    let mut diffs = 0;
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let a = sync(rt, &[(id, m.generation)], *epoch, 200);
        *epoch = a["epoch"].as_u64();
        for f in a["frames"].as_array().unwrap() {
            diffs += usize::from(f["base"].as_u64().unwrap() != 0);
            match m.apply(f) {
                Ok(()) => {}
                Err(ApplyError::Stale) => *m = Mirror::default(),
                Err(e) => panic!("{e:?}"),
            }
        }
        if text(&m.screen).contains(want) {
            return diffs;
        }
    }
    panic!("never saw {want}: {}", text(&m.screen));
}

fn assert_same(rt: &Arc<Runtime>, id: &str, m: &Mirror) {
    // The screen may have moved on; compare against the generation the mirror holds.
    let live = rt.session(id).unwrap().snapshot();
    if live.generation == m.generation {
        assert_eq!(live.screen.rows, m.screen.rows);
        assert_eq!(live.screen.wrapped, m.screen.wrapped);
        assert_eq!(live.screen.cursor, m.screen.cursor);
        assert_eq!(live.screen.title, m.screen.title);
        assert_eq!(live.screen.cols, m.screen.cols);
    }
}

#[test]
fn diffs_reproduce_full_snapshots() {
    let rt = Runtime::new();
    let id = shell(&rt, 80, 24);
    let (mut m, mut epoch) = (Mirror::default(), None);
    rt.call(
        "session.type_text",
        json!({"session":id,"text":"echo first-$((6*7))\n"}),
    )
    .unwrap();
    follow_until(&rt, &id, &mut m, &mut epoch, "first-42");
    rt.call(
        "session.type_text",
        json!({"session":id,"text":"echo second-$((7*7))\n"}),
    )
    .unwrap();
    let diffs = follow_until(&rt, &id, &mut m, &mut epoch, "second-49");
    assert!(diffs > 0, "later frames are row diffs");
    // Quiesce, then the incrementally built mirror equals a mirror built from one full frame.
    thread::sleep(Duration::from_millis(300));
    let a = sync(&rt, &[(&id, m.generation)], epoch, 0);
    for f in a["frames"].as_array().unwrap() {
        m.apply(f).unwrap();
    }
    let mut fresh = Mirror::default();
    let full = sync(&rt, &[(&id, 0)], epoch, 0);
    let frame = &full["frames"][0];
    assert_eq!(frame["base"], 0);
    assert_eq!(frame["rows"].as_array().unwrap().len(), 24);
    fresh.apply(frame).unwrap();
    assert_eq!(fresh.generation, m.generation);
    assert_eq!(fresh.screen, m.screen);
    assert_same(&rt, &id, &fresh);
}

#[test]
fn up_to_date_clients_wait_and_a_diff_carries_only_changed_rows() {
    let rt = Runtime::new();
    let id = shell(&rt, 100, 30);
    let (mut m, mut epoch) = (Mirror::default(), None);
    follow_until(&rt, &id, &mut m, &mut epoch, "$");
    thread::sleep(Duration::from_millis(300));
    let a = sync(&rt, &[(&id, 0)], epoch, 0);
    m.apply(&a["frames"][0]).unwrap();
    let held = m.generation;
    let t = Instant::now();
    let idle = sync(&rt, &[(&id, held)], epoch, 300);
    assert!(idle["frames"].as_array().unwrap().is_empty());
    assert!(
        t.elapsed() >= Duration::from_millis(250),
        "waits when nothing changed"
    );
    rt.call("session.type_text", json!({"session":id,"text":"echo d\n"}))
        .unwrap();
    let a = sync(&rt, &[(&id, held)], epoch, 3000);
    let f = &a["frames"][0];
    assert_eq!(f["base"], held);
    let changed = f["rows"].as_array().unwrap().len();
    assert!((1..30).contains(&changed), "{changed} of 30 rows");
}

#[test]
fn resume_rejects_stale_diffs_and_a_new_epoch_sends_full_frames() {
    let rt = Runtime::new();
    let id = shell(&rt, 80, 24);
    let (mut m, mut epoch) = (Mirror::default(), None);
    follow_until(&rt, &id, &mut m, &mut epoch, "$");
    let a = sync(&rt, &[(&id, m.generation)], epoch, 0);
    assert!(a["frames"].as_array().unwrap().is_empty());
    rt.call(
        "session.type_text",
        json!({"session":id,"text":"echo r1\n"}),
    )
    .unwrap();
    let mut diff = None;
    let end = Instant::now() + Duration::from_secs(5);
    while diff.is_none() && Instant::now() < end {
        let a = sync(&rt, &[(&id, m.generation)], epoch, 500);
        diff = a["frames"].as_array().unwrap().first().cloned();
    }
    let diff = diff.expect("a diff frame");
    assert_ne!(diff["base"], 0);
    // A mirror that holds some other generation must not apply it, and stays untouched.
    let mut other = Mirror::default();
    assert_eq!(other.apply(&diff), Err(ApplyError::Stale));
    assert_eq!(other.generation, 0);
    // A client from another service run (different epoch) gets a full frame, not a diff.
    let a = sync(&rt, &[(&id, m.generation)], Some(1), 0);
    assert_eq!(a["frames"][0]["base"], 0);
    // A client claiming a generation from the future is also answered in full.
    let a = sync(&rt, &[(&id, u64::MAX / 2)], epoch, 0);
    assert_eq!(a["frames"][0]["base"], 0);
    // A closed session is reported, not an error.
    let a = sync(&rt, &[("s999", 0)], epoch, 0);
    assert_eq!(a["gone"], json!(["s999"]));
}

#[test]
fn malformed_frames_are_rejected_without_changing_the_mirror() {
    let rt = Runtime::new();
    let id = shell(&rt, 80, 24);
    let (mut m, mut epoch) = (Mirror::default(), None);
    follow_until(&rt, &id, &mut m, &mut epoch, "$");
    let before = (m.generation, m.screen.clone());
    let mut f = sync(&rt, &[(&id, 0)], epoch, 0)["frames"][0].clone();
    f["data"] = json!("AAAA");
    assert!(matches!(m.apply(&f), Err(ApplyError::Malformed(_))));
    f["data"] = json!("!!!");
    assert!(m.apply(&f).is_err());
    f["rows"] = json!([9999]);
    assert!(m.apply(&f).is_err());
    f["cols"] = json!(70000);
    f["nrows"] = json!(70000);
    assert!(m.apply(&f).is_err());
    assert_eq!((m.generation, m.screen.clone()), before);
}

#[test]
fn answers_are_bounded_and_ask_for_an_immediate_next_call() {
    let rt = Runtime::new();
    let ids: Vec<String> = (0..4).map(|_| shell(&rt, 200, 60)).collect();
    for id in &ids {
        rt.call(
            "session.type_text",
            json!({"session":id,"text":"seq 1 80\n"}),
        )
        .unwrap();
    }
    thread::sleep(Duration::from_millis(800));
    let held: Vec<(&str, u64)> = ids.iter().map(|s| (s.as_str(), 0)).collect();
    let sessions: Vec<_> = held
        .iter()
        .map(|(s, g)| json!({"session": s, "generation": g}))
        .collect();
    let a = rt
        .call(
            "screen.sync",
            json!({"sessions":sessions,"wait_ms":0,"max_bytes":4096}),
        )
        .unwrap();
    let n = a["frames"].as_array().unwrap().len();
    assert!((1..4).contains(&n), "{n} frames fit the budget");
    assert_eq!(a["pending"], true);
    // Following the pending flag drains everything without waiting.
    let mut got = std::collections::HashMap::new();
    let mut epoch = a["epoch"].as_u64();
    let mut answer = a;
    let t = Instant::now();
    loop {
        for f in answer["frames"].as_array().unwrap() {
            got.insert(
                f["session"].as_str().unwrap().to_owned(),
                f["generation"].as_u64().unwrap(),
            );
        }
        if got.len() == 4 {
            break;
        }
        let sessions: Vec<_> = ids
            .iter()
            .map(|s| json!({"session": s, "generation": got.get(s).copied().unwrap_or(0)}))
            .collect();
        answer = rt
            .call(
                "screen.sync",
                json!({"epoch":epoch,"sessions":sessions,"wait_ms":0,"max_bytes":4096}),
            )
            .unwrap();
        epoch = answer["epoch"].as_u64();
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}

fn serve(rt: Arc<Runtime>) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "sync{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let sock = dir.join("s.sock");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

#[test]
fn a_follower_resumes_after_its_connection_drops_and_sees_a_restarted_session_set() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let id = shell(&rt, 80, 24);
    let woke = Arc::new(Mutex::new(0u32));
    let w = woke.clone();
    let path = sock.clone();
    let follower = ScreenFollower::start(
        move || Client::connect(&path),
        move || *w.lock().unwrap() += 1,
    );
    follower.follow(vec![id.clone()]);
    rt.call(
        "session.type_text",
        json!({"session":id,"text":"echo survive-$((5*5))\n"}),
    )
    .unwrap();
    let wait = |f: &ScreenFollower, want: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if f.held(&id).is_some_and(|h| text(&h.screen).contains(want)) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("follower never showed {want}");
    };
    wait(&follower, "survive-25");
    assert!(*woke.lock().unwrap() > 0);
    // The window goes away; the shell keeps running and a new window sees the same screen.
    drop(follower);
    rt.call(
        "session.type_text",
        json!({"session":id,"text":"echo later-$((9*9))\n"}),
    )
    .unwrap();
    let path = sock.clone();
    let again = ScreenFollower::start(move || Client::connect(&path), || {});
    again.follow(vec![id.clone()]);
    wait(&again, "later-81");
    let held = again.held(&id).unwrap();
    assert!(
        text(&held.screen).contains("survive-25"),
        "earlier output is still on screen"
    );
}

/// A kitty-protocol image (2x2 RGB) drawn by a program, sent as the shell's own output.
const KITTY_2X2: &str = r"printf '\033_Ga=T,f=24,s=2,v=2,q=2;/wAAAP8AAAD/////\033\\'";

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("never saw {what}");
}

#[test]
fn image_placements_travel_in_frames_and_pixels_are_fetched_on_demand() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let id = shell(&rt, 40, 10);
    rt.call(
        "session.resize",
        json!({"session":id,"cols":40,"rows":10,"cell_w":8,"cell_h":16}),
    )
    .unwrap();
    let follower = ScreenFollower::start(
        {
            let path = sock.clone();
            move || Client::connect(&path)
        },
        || {},
    );
    follower.follow(vec![id.clone()]);
    rt.call(
        "session.type_text",
        json!({"session":id,"text":format!("{KITTY_2X2}\n")}),
    )
    .unwrap();
    let p = wait_for("the placement", || {
        follower.held(&id)?.screen.images.first().copied()
    });
    assert_eq!((p.width, p.height), (2, 2));
    assert_eq!(p.source, [0, 0, 2, 2]);
    // Frames carry no pixels: a full frame with an image stays small.
    let full = sync(&rt, &[(&id, 0)], None, 0);
    assert!(full["frames"][0]["data"].as_str().unwrap().len() < 20_000);
    assert!(!full["frames"][0].to_string().contains("AAAP8"));
    // The first request misses and starts a fetch; the pixels arrive for the same (id, generation).
    let image = wait_for("the pixels", || {
        match follower.image(&id, p.id, p.generation) {
            ImageFetch::Ready(image) => Some(image),
            ImageFetch::Pending => None,
            ImageFetch::Failed => panic!("fetch failed"),
        }
    });
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(&image.rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
    assert_eq!(image.generation, p.generation);
    // The action itself, including its refusals.
    let a = rt
        .call("screen.image", json!({"session":id,"image":p.id}))
        .unwrap();
    assert_eq!(a["generation"], p.generation);
    let e = rt
        .call("screen.image", json!({"session":id,"image":p.id + 1000}))
        .unwrap_err();
    assert_eq!(e.code, "no_image");
    // Clearing the screen removes the placement from later frames.
    rt.call(
        "session.type_text",
        json!({"session":id,"text":"printf '\\033_Ga=d,d=A\\033\\\\'\n"}),
    )
    .unwrap();
    wait_for("the placement gone", || {
        follower.held(&id)?.screen.images.is_empty().then_some(())
    });
}

#[test]
fn image_answers_are_checked_before_a_client_trusts_them() {
    use seyal_core::screen_sync::decode_image;
    let ok = json!({"generation":1,"width":1,"height":1,"data":"/wAA/w=="});
    assert_eq!(decode_image(&ok).unwrap().rgba, [255, 0, 0, 255]);
    for bad in [
        json!({"generation":1,"width":2,"height":1,"data":"/wAA/w=="}),
        json!({"generation":1,"width":0,"height":1,"data":""}),
        json!({"generation":1,"width":100000,"height":100000,"data":""}),
        json!({"generation":1,"width":1,"height":1,"data":"/wAA/w==/wAA/w=="}),
        json!({"generation":1,"width":1,"height":1}),
    ] {
        assert!(decode_image(&bad).is_err(), "{bad}");
    }
}
