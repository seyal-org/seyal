#![cfg(unix)]
//! Dropping files on the window through the real window pipeline (the offscreen snapshot harness
//! drives the same handlers the OS events do): the path goes to the pane under the pointer, and
//! that pane is highlighted while files hover. Skipped when no GPU adapter is available.
mod common;

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::{Value, json};

struct Run {
    dir: PathBuf,
}

/// Runs the harness with `steps` on a window of 800x500 points. None: no GPU.
fn run(tag: &str, steps: Vec<Value>) -> Option<Run> {
    let dir = std::env::temp_dir().join(format!("seyal-drop-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            "800x500",
            "--scale",
            "1",
            "--script",
            dir.join("steps.json").to_str().unwrap(),
        ])
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if common::no_gpu(&err) {
            common::skipped(&format!("drop GPU test: {err}"));
            return None;
        }
        panic!("snapshot failed: {err}");
    }
    Some(Run { dir })
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = common::remove_own(&self.dir);
    }
}

fn pixels(path: &Path) -> (u32, u32, usize, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, info.color_type.samples(), buf)
}

fn two_panes() -> Vec<Value> {
    vec![
        json!({"action":"pane.split","params":{"dir":"right"}}),
        json!({"assert_views":2}),
        json!({"wait_ms":800}),
    ]
}

/// The key that toggles the sidebar. The snapshot window opens with it showing (about 200 px), so
/// pane rectangles depend on whether a test closed it first.
fn sidebar_key() -> Value {
    json!({"key": if cfg!(target_os = "macos") { "Cmd+\\" } else { "Ctrl+Shift+\\" }})
}

#[test]
fn a_dropped_file_goes_to_the_pane_under_the_pointer() {
    // Sidebar closed: the two panes are 0..400 and 400..800 of the 800-point window.
    let mut steps = two_panes();
    steps.push(sidebar_key());
    steps.push(json!({"wait_ms":700}));
    // The right pane is focused after the split; drop over the left one, then over the right.
    // (Drops within `BATCH` of each other all go to the first one's pane, so wait between them.)
    steps.push(json!({"drop":"/tmp/seyal-left-only.txt","x":150,"y":300}));
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-right-only.txt","x":650,"y":300}));
    // Several files of one drop all go to the first one's pane.
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-one.txt","x":150,"y":300}));
    steps.push(json!({"drop":"/tmp/seyal-two.txt","x":150,"y":300}));
    steps.push(json!({"assert_pane_text":{"pane":0,"contains":"seyal-left-only.txt","absent":"seyal-right-only"}}));
    steps.push(json!({"assert_pane_text":{"pane":1,"contains":"seyal-right-only.txt","absent":"seyal-left-only"}}));
    steps.push(json!({"assert_pane_text":{"pane":0,"contains":"seyal-two.txt"}}));
    steps.push(json!({"assert_pane_text":{"pane":1,"absent":"seyal-two"}}));
    // Over the title bar there is no pane: the focused one (the right) gets it.
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-fallback.txt","x":400,"y":5}));
    steps.push(json!({"assert_pane_text":{"pane":1,"contains":"seyal-fallback.txt"}}));
    steps.push(json!({"assert_pane_text":{"pane":0,"absent":"seyal-fallback"}}));
    let _ = run("target", steps);
}

#[test]
fn a_failed_assertion_after_the_adapter_is_up_is_a_failure_not_a_skip() {
    let dir = std::env::temp_dir().join(format!("seyal-drop-{}-bad", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("steps.json"),
        json!([{"assert_views": 7}]).to_string(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            "800x500",
            "--scale",
            "1",
            "--script",
            dir.join("steps.json").to_str().unwrap(),
        ])
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    let _ = common::remove_own(&dir);
    if common::no_gpu(&err) {
        common::skipped("no GPU adapter: the assertion path could not run");
        return;
    }
    assert!(
        !out.status.success(),
        "the impossible assertion passed: {err}"
    );
    assert!(
        err.contains("snapshot GPU adapter:"),
        "the adapter line is printed once it is up: {err}"
    );
    assert!(
        !common::no_gpu(&err),
        "a failed assertion is not a missing GPU: {err}"
    );
    // The helper reads exactly the one marker.
    assert!(common::no_gpu(
        "snapshot failed: no GPU: No suitable graphics adapter found"
    ));
    assert!(!common::no_gpu(
        "snapshot GPU adapter: X (IntegratedGpu)\nsnapshot failed: pane 0 text does not match"
    ));
}

#[test]
fn the_pane_under_dragged_files_is_highlighted() {
    let mut steps = two_panes();
    steps.push(json!({"snapshot": "{DIR}/plain.png"}));
    steps.push(json!({"drop":"/tmp/x","x":650,"y":300,"hover_only":true}));
    steps.push(json!({"snapshot": "{DIR}/hover.png"}));
    // The harness resolves names relative to its working directory: patch in the run directory.
    let dir = std::env::temp_dir().join(format!("seyal-drop-{}-hl", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = json!(steps)
        .to_string()
        .replace("{DIR}", dir.to_str().unwrap());
    let steps: Vec<Value> = serde_json::from_str(&text).unwrap();
    let Some(r) = run("hl", steps) else { return };
    let (w, h, n, plain) = pixels(&dir.join("plain.png"));
    let (_, _, _, hover) = pixels(&dir.join("hover.png"));
    let differs = |x: u32, y: u32| {
        let i = (y * w + x) as usize * n;
        plain[i..i + 3] != hover[i..i + 3]
    };
    let count = |xs: std::ops::Range<u32>| {
        xs.map(|x| (0..h).filter(|y| differs(x, *y)).count())
            .sum::<usize>()
    };
    let (left, right) = (count(0..w / 2 - 20), count(w / 2 + 20..w));
    assert_eq!(left, 0, "the other pane is untouched");
    assert!(right > 5000, "the target pane is highlighted: {right}");
    drop(r);
    let _ = common::remove_own(dir);
}

#[test]
fn drops_follow_the_pane_rects_when_the_sidebar_shrinks_them() {
    let mut steps = two_panes();
    // Sidebar showing (the window's default, about 200 px): the panes are about 200..500 and
    // 500..800. 350 is in the left pane and 720 in the right; 450 is still the left pane.
    steps.push(json!({"drop":"/tmp/seyal-open-left.txt","x":350,"y":300}));
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-open-right.txt","x":720,"y":300}));
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-open-mid.txt","x":450,"y":300}));
    steps.push(json!({"assert_pane_text":{"pane":0,"contains":"seyal-open-left.txt"}}));
    steps.push(json!({"assert_pane_text":{"pane":0,"contains":"seyal-open-mid.txt"}}));
    steps.push(json!({"assert_pane_text":{"pane":1,"contains":"seyal-open-right.txt","absent":"seyal-open-mid"}}));
    // Sidebar closed: the panes are 0..400 and 400..800, so 150 is the left pane (it was the
    // sidebar before) and 450 is now the right pane (it was the left one).
    steps.push(sidebar_key());
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-closed-left.txt","x":150,"y":300}));
    steps.push(json!({"wait_ms":700}));
    steps.push(json!({"drop":"/tmp/seyal-closed-right.txt","x":450,"y":300}));
    steps.push(json!({"assert_pane_text":{"pane":0,"contains":"seyal-closed-left.txt","absent":"seyal-closed-right"}}));
    steps.push(json!({"assert_pane_text":{"pane":1,"contains":"seyal-closed-right.txt","absent":"seyal-closed-left"}}));
    let _ = run("sidebar", steps);
}
