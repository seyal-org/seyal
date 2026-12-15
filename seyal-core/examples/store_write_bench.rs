//! Store write cost (F19 ARCH-F19-07). On an embedded runtime with a private state directory:
//! N sequential `task.create`, N sequential `settings.set`, and N `task.create` from 8 threads
//! (replies are durable, so concurrent callers share syncs). One `key=value` line.
//! Not part of `make test`; run it with
//! `cargo run --release --locked -p seyal-core --example store_write_bench -- [N]`.
use std::time::Instant;

use serde_json::json;
use seyal_core::runtime::Runtime;

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(4096);
    let dir = std::env::temp_dir().join(format!("seyal-store-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("state dir");
    let prompt = "p".repeat(200);
    let create = |rt: &std::sync::Arc<Runtime>, i: usize| {
        rt.call(
            "task.create",
            json!({"title": format!("task {i}"), "prompt": prompt}),
        )
        .unwrap_or_else(|e| panic!("task.create {i}: {e:?}"));
    };

    let rt = Runtime::with_state(Some(dir.join("terminal-runtime.json")));
    let t = Instant::now();
    for i in 0..n {
        create(&rt, i);
    }
    let seq = t.elapsed();
    let size = std::fs::metadata(dir.join("work/work.json")).map_or(0, |m| m.len());

    let t = Instant::now();
    for i in 0..n {
        rt.call(
            "settings.set",
            json!({"key": "ui.sidebar_width", "value": 20 + (i % 50)}),
        )
        .unwrap_or_else(|e| panic!("settings.set {i}: {e:?}"));
    }
    let set = t.elapsed();
    drop(rt);

    let dir2 = dir.join("concurrent");
    std::fs::create_dir_all(&dir2).expect("state dir");
    let rt = Runtime::with_state(Some(dir2.join("terminal-runtime.json")));
    let t = Instant::now();
    std::thread::scope(|sc| {
        for k in 0..8 {
            let (rt, create) = (&rt, &create);
            sc.spawn(move || {
                for i in 0..n / 8 {
                    create(rt, k * n + i);
                }
            });
        }
    });
    let conc = t.elapsed();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    println!(
        "n={n} task_create_total_ms={:.0} task_create_avg_ms={:.3} work_json_bytes={size} \
         settings_set_total_ms={:.0} settings_set_avg_ms={:.3} \
         task_create_8_threads_total_ms={:.0} task_create_8_threads_avg_ms={:.3}",
        ms(seq),
        ms(seq) / n as f64,
        ms(set),
        ms(set) / n as f64,
        ms(conc),
        ms(conc) / n as f64,
    );
    drop(rt);
    let _ = std::fs::remove_dir_all(&dir);
}
