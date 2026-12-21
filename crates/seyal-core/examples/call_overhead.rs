//! Per-call overhead of `Runtime::call` (F19 ARCH-F19-17): 10^5 `session.send_key` calls on an
//! embedded runtime, reported as ns/call and heap allocations/call (a counting allocator), plus
//! `core.info` (no session, a pure registry round trip) and `emit` with the event log full
//! (4096 events), then layout actions with 40 panes open and a whole `actions.search`, by a person
//! and by a token. One `key=value` line each.
//! Not part of `make test`; run it on two revisions and compare:
//! `cargo run --release --locked -p seyal-core --example call_overhead -- [N]`.
//! Only `Runtime::new`, `call` and `emit` are used, so the file builds on older revisions too.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Instant,
};

use serde_json::json;
use seyal_core::{
    access::{Caller, with_caller},
    runtime::Runtime,
};

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every request unchanged to the system allocator; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size() as u64, Relaxed);
        // SAFETY: same layout the caller gave us.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` came from `System.alloc` with `l`.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n as u64, Relaxed);
        // SAFETY: forwarded with the caller's arguments.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn measure(n: u64, mut f: impl FnMut()) -> (f64, f64, f64) {
    let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
    let t = Instant::now();
    for _ in 0..n {
        f();
    }
    let ns = t.elapsed().as_nanos() as f64 / n as f64;
    let a = (ALLOCS.load(Relaxed) - a0) as f64 / n as f64;
    let b = (BYTES.load(Relaxed) - b0) as f64 / n as f64;
    (ns, a, b)
}

fn main() {
    let n: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(100_000);
    let rt = Runtime::new();
    let s = rt
        .call("session.create", json!({"argv": ["/bin/cat"]}))
        .expect("session.create")["session"]
        .as_str()
        .expect("session id")
        .to_string();
    let p = json!({"session": s, "key": "a"});
    for _ in 0..2000 {
        rt.call("session.send_key", p.clone()).expect("warm-up");
    }
    // The key text is typed into the pty; `session.send_key` itself never waits for the child.
    let (ns, allocs, bytes) = measure(n, || {
        rt.call("session.send_key", p.clone()).expect("send_key");
    });
    // The clone of the parameters is the caller's, counted in both revisions alike.
    let (ns_info, allocs_info, _) = measure(n, || {
        rt.call("core.info", json!({})).expect("core.info");
    });
    for _ in 0..5000 {
        rt.emit("bench.fill", json!({}));
    }
    let (ns_emit, allocs_emit, _) = measure(n, || rt.emit("bench.event", json!({"k": 1})));
    println!(
        "n={n} send_key_ns_per_call={ns:.0} send_key_allocs_per_call={allocs:.1} \
         send_key_bytes_per_call={bytes:.0} core_info_ns_per_call={ns_info:.0} \
         core_info_allocs_per_call={allocs_info:.1} emit_full_log_ns_per_call={ns_emit:.0} \
         emit_full_log_allocs_per_call={allocs_emit:.1}"
    );
    drop(rt);
    layout_and_search(n / 50);
}

/// In memory only (no state file), so the disk write of a save is not counted.
fn layout_and_search(n: u64) {
    let rt = Runtime::new();
    let argv = json!(["/bin/sleep", "600"]);
    let ws = rt
        .call("workspace.create", json!({"name": "w"}))
        .expect("workspace")["workspace"]
        .clone();
    let mut panes = vec![];
    for _ in 0..10 {
        let tab = rt
            .call("tab.create", json!({"workspace": ws, "argv": argv}))
            .expect("tab");
        panes.push(tab["pane"].clone());
        for dir in ["right", "down", "right"] {
            let at = json!({"pane": panes.last(), "dir": dir, "argv": argv});
            panes.push(rt.call("pane.split", at).expect("split")["pane"].clone());
        }
    }
    let (a, b) = (&panes[0], &panes[1]);
    let mut flip = false;
    let mut line = format!("n={n} panes={}", panes.len());
    let mut row = |name: &str, f: &mut dyn FnMut()| {
        f();
        let (ns, allocs, _) = measure(n, f);
        line += &format!(" {name}_ns_per_call={ns:.0} {name}_allocs_per_call={allocs:.0}");
    };
    row("layout_get", &mut || {
        rt.call("layout.get", json!({})).expect("get");
    });
    row("workspace_list", &mut || {
        rt.call("workspace.list", json!({})).expect("list");
    });
    row("swap", &mut || {
        rt.call("pane.swap", json!({"a": a, "b": b})).expect("swap");
    });
    row("focus", &mut || {
        flip = !flip;
        rt.call("pane.focus", json!({"pane": if flip { a } else { b }}))
            .expect("focus");
    });
    let mut token = Caller::full();
    token.scopes.retain(|s| s != "approve" && s != "admin");
    token.token = Some("t".into());
    for (name, caller) in [("search_person", Caller::full()), ("search_token", token)] {
        with_caller(Some(caller), || {
            row(name, &mut || {
                rt.call("actions.search", json!({"brief": true, "limit": 20}))
                    .expect("search");
            })
        });
    }
    println!("{line}");
}
