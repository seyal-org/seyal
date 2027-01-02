#![cfg(unix)]
//! Pane state signals and chrome tokens through the real window pipeline (the offscreen
//! snapshot harness). Checks colours at tolerance rather than whole images, so a GPU or font
//! difference does not fail it. Skipped when no GPU adapter exists.

mod common;

use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn snapshot(tag: &str, size: &str, steps: Vec<Value>) -> Option<(u32, u32, Vec<u8>)> {
    let dir = std::env::temp_dir().join(format!("seyal-signals-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            size,
            "--scale",
            "1",
            "--script",
            dir.join("steps.json").to_str().unwrap(),
        ])
        .env("HOME", &dir)
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let result = if out.status.success() {
        let mut reader = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(dir.join("final.png")).unwrap(),
        ))
        .read_info()
        .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let channels = info.color_type.samples();
        let rgba = buf[..info.buffer_size()]
            .chunks(channels)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        Some((info.width, info.height, rgba))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        if common::no_gpu(&err) {
            common::skipped(&format!("pane signals GPU test: {err}"));
            None
        } else {
            let _ = common::remove_own(&dir);
            panic!("{err}");
        }
    };
    let _ = common::remove_own(&dir);
    result
}

fn px((w, _h, rgb): &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 3) as usize;
    [rgb[i], rgb[i + 1], rgb[i + 2]]
}

/// Amber-hued pixels (any brightness above the dark chrome) on one row, right of the sidebar.
fn amber_on_row(image: &(u32, u32, Vec<u8>), y: u32) -> usize {
    (210..image.0)
        .filter(|x| {
            let [r, g, b] = px(image, *x, y).map(i32::from);
            r > 140 && r > g + 30 && g > b + 25
        })
        .count()
}

/// Blue-hued pixels (the working or accent colour) on one row between two columns.
fn blue_between(image: &(u32, u32, Vec<u8>), y: u32, x0: u32, x1: u32) -> usize {
    (x0..x1.min(image.0))
        .filter(|x| {
            let [r, g, b] = px(image, *x, y).map(i32::from);
            b > 150 && b > r + 60 && b > g + 40
        })
        .count()
}

/// The most working-blue pixels on any of the rows just inside a pane's top edge, where quiet
/// mode draws the working line, across the unfocused cards right of the sidebar (the focused
/// card wears the accent ring). The tabs live in the sidebar, so the cards start near the top
/// of the window; header icons start lower, so they do not count.
fn top_blue(image: &(u32, u32, Vec<u8>)) -> usize {
    (4..16)
        .map(|y| blue_between(image, y, 260, 630))
        .max()
        .unwrap_or(0)
}

fn agents(signals: &str) -> Vec<Value> {
    let start = |name: &str, script: &str, split: bool| {
        json!({"action":"agent.start","params":{"name":name,"kind":"custom",
            "argv":["/bin/sh","-c",script],"placement": if split {"split"} else {"auto"}}})
    };
    let report = |name: &str, state: &str| json!({"action":"agent.report","params":{"agent":name,"state":state,"message":"x","seq":1}});
    vec![
        json!({"action":"settings.set","params":{"key":"ui.pane_signals","value":signals}}),
        json!({"action":"settings.set","params":{"key":"ui.appearance","value":"dark"}}),
        // The fixture's geometry is the one with the right panel shown (it was the default).
        json!({"action":"settings.set","params":{"key":"ui.right_panel","value":"auto"}}),
        start("deploy", "printf 'ask\\n'; sleep 60", false),
        report("deploy", "blocked"),
        start("editor", "printf 'edit\\n'; sleep 60", true),
        report("editor", "working"),
        start("tests", "printf 'ok\\n'", true),
        json!({"wait_ms":500}),
    ]
}

#[test]
fn quiet_signals_mark_a_waiting_pane_and_focus_is_the_accent_ring() {
    let Some(image) = snapshot("quiet", "1080x675", agents("quiet")) else {
        return;
    };
    let (_, h, _) = image;
    let y = h / 2;
    assert!(
        top_blue(&image) >= 40,
        "a working pane shows a line on its header top"
    );
    assert!(
        amber_on_row(&image, y) >= 2,
        "a waiting pane shows an amber edge"
    );
    // The focused pane wears the accent ring: its two sides cross a row near the bottom of the
    // window, where no terminal text can be and no working line is drawn.
    let ring = blue_between(&image, h - 40, 210, image.0);
    assert!(
        ring >= 2,
        "the focused pane has the accent ring, got {ring}"
    );
}

#[test]
fn classic_signals_leave_every_pane_edge_neutral() {
    let Some(image) = snapshot("classic", "1080x675", agents("classic")) else {
        return;
    };
    let y = image.1 / 2;
    assert_eq!(amber_on_row(&image, y), 0, "classic draws no state edge");
    assert!(top_blue(&image) < 5, "classic draws no working line");
}
