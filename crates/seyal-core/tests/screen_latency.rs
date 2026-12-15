//! Key-to-echo latency through screen sync against reading the session in-process. The target
//! is one extra frame (16.7 ms at 60 Hz) at the median. Timing-sensitive, so run it alone:
//! `cargo test -p seyal-core --test screen_latency -- --ignored --nocapture`.
mod common;

use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::{client::Client, runtime::Runtime, screen_client::ScreenFollower, server};

const SAMPLES: usize = 60;

fn text(screen: &seyal_core::engine::api::Screen) -> String {
    screen
        .rows
        .iter()
        .flat_map(|r| r.iter().map(|c| c.text.as_str()))
        .collect()
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lat{}", std::process::id()));
    let sock = dir.join("s.sock");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

#[test]
#[ignore = "timing; run alone with --ignored --nocapture"]
fn screen_sync_adds_at_most_one_frame_to_key_to_echo() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let id = rt
        .call(
            "session.create",
            json!({"argv":["/bin/cat"],"cols":120,"rows":40}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    thread::sleep(Duration::from_millis(300));

    // In-process: type, then wait on the session's own generation.
    let session = rt.session(&id).unwrap();
    let mut local = vec![];
    for i in 0..SAMPLES {
        let token = format!("l{i:02}");
        let t = Instant::now();
        rt.call("session.type_text", json!({"session":id,"text":token}))
            .unwrap();
        loop {
            let snap = session.snapshot();
            if text(&snap.screen).contains(&token) {
                break;
            }
            session.wait_change(snap.generation, Duration::from_millis(100));
        }
        local.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    // As a window: input over the socket, the echo through the follower's frames.
    let bell = Arc::new((Mutex::new(0u64), Condvar::new()));
    let b = bell.clone();
    let path = sock.clone();
    let follower = ScreenFollower::start(
        move || Client::connect(&path),
        move || {
            *b.0.lock().unwrap() += 1;
            b.1.notify_all();
        },
    );
    follower.follow(vec![id.clone()]);
    let mut input = Client::connect(&sock).unwrap();
    thread::sleep(Duration::from_millis(500));
    let mut remote = vec![];
    for i in 0..SAMPLES {
        let token = format!("r{i:02}");
        let t = Instant::now();
        input
            .call("session.type_text", json!({"session":id,"text":token}))
            .unwrap();
        loop {
            if follower
                .held(&id)
                .is_some_and(|h| text(&h.screen).contains(&token))
            {
                break;
            }
            let g = bell.0.lock().unwrap();
            let seen = *g;
            let _ = bell
                .1
                .wait_timeout_while(g, Duration::from_millis(100), |n| *n == seen);
            assert!(t.elapsed() < Duration::from_secs(5), "echo never arrived");
        }
        remote.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (l, r) = (median(&mut local), median(&mut remote));
    println!(
        "key-to-echo median: in-process {l:.2} ms, via screen sync {r:.2} ms (+{:.2} ms)",
        r - l
    );
    assert!(r - l <= 16.7, "more than one frame slower");
}
