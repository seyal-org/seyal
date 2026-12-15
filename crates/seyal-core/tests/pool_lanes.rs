//! Per-class pool lanes (F07): a saturated workload class is bounded, is refused with a typed
//! `busy`, and cannot starve the others. Its own binary: the pool is process-wide.
mod common;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use seyal_core::pool::{self, Class};

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "never happened: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn lane(c: Class) -> (usize, usize) {
    let (v, _) = pool::lanes();
    v.into_iter()
        .find(|(k, _, _)| *k == c)
        .map(|(_, r, q)| (r, q))
        .unwrap()
}

#[test]
fn a_full_lane_is_bounded_refused_with_busy_and_leaves_other_lanes_working() {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Every class, nested composed calls included, is held to its ceilings and cannot starve
    // the other lanes (the nested lane has its own ceiling instead of the whole pool).
    for class in [Class::Script, Class::Nested] {
        full_lane(class);
    }
}

fn full_lane(class: Class) {
    let release = Arc::new(AtomicBool::new(false));
    let hold = |release: Arc<AtomicBool>| {
        move || {
            while !release.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(2));
            }
        }
    };
    // Fill the lane: its running ceiling, then its queue ceiling.
    for _ in 0..class.max_running() {
        pool::submit_in(class, hold(release.clone())).unwrap();
    }
    until("lane workers started", || {
        lane(class).0 == class.max_running()
    });
    for _ in 0..class.max_queued() {
        pool::submit_in(class, hold(release.clone())).unwrap();
    }
    until("lane running at its ceiling", || {
        lane(class) == (class.max_running(), class.max_queued())
    });
    // The next one is refused, naming the lane, and nothing grows.
    let e = pool::submit_in(class, || {}).err().expect("lane is full");
    assert_eq!(e.code, "busy");
    assert!(e.message.contains(&format!("{class:?}")), "{}", e.message);
    assert_eq!(lane(class), (class.max_running(), class.max_queued()));
    // Other classes still run at once, although workers of this one are saturated.
    let (tx, rx) = mpsc::channel();
    let others = [
        Class::Script,
        Class::Schedule,
        Class::Subscription,
        Class::Dispatch,
        Class::Nested,
    ];
    let others: Vec<Class> = others.into_iter().filter(|c| *c != class).collect();
    for c in others.iter().copied() {
        let tx = tx.clone();
        pool::submit_in(c, move || {
            let _ = tx.send(c);
        })
        .unwrap();
    }
    for _ in 0..others.len() {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("a free lane must not wait behind a full one");
    }
    release.store(true, Ordering::SeqCst);
    until("pool idle", || pool::load() == (0, 0));
}

#[test]
fn hammering_every_lane_never_exceeds_the_thread_or_queue_ceilings() {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let release = Arc::new(AtomicBool::new(false));
    let accepted = Arc::new(Mutex::new(0usize));
    let refused = Arc::new(Mutex::new(0usize));
    let mut clients = vec![];
    for i in 0..16 {
        let (release, accepted, refused) = (release.clone(), accepted.clone(), refused.clone());
        clients.push(thread::spawn(move || {
            let class = [
                Class::Script,
                Class::Schedule,
                Class::Subscription,
                Class::Dispatch,
                Class::Nested,
            ][i % 5];
            for _ in 0..50 {
                let r2 = release.clone();
                match pool::submit_in(class, move || {
                    while !r2.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(2));
                    }
                }) {
                    Ok(_) => *accepted.lock().unwrap() += 1,
                    Err(e) => {
                        assert_eq!(e.code, "busy");
                        *refused.lock().unwrap() += 1;
                    }
                }
                // Sample the ceilings while the load is applied.
                let (running, queued) = pool::load();
                assert!(running <= pool::MAX_WORKERS && queued <= pool::MAX_QUEUED);
                let (lanes, peak) = pool::lanes();
                assert!(peak <= pool::MAX_WORKERS, "threads grew to {peak}");
                for (c, r, q) in lanes {
                    assert!(r <= c.max_running() && q <= c.max_queued(), "{c:?} {r} {q}");
                }
            }
        }));
    }
    for c in clients {
        c.join().unwrap();
    }
    assert!(*refused.lock().unwrap() > 0, "saturation refuses work");
    assert!(*accepted.lock().unwrap() <= pool::MAX_WORKERS + pool::MAX_QUEUED);
    release.store(true, Ordering::SeqCst);
    until("pool idle", || pool::load() == (0, 0));
    assert!(pool::lanes().1 <= pool::MAX_WORKERS);
}
