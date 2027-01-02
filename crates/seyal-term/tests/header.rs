#![cfg(unix)]
//! Pane headers and the sidebar heading through the real window pipeline (the offscreen
//! snapshot harness): with many narrow panes every header still shows its title text, and a
//! scrolled sidebar list keeps its heading visible. Skipped when no GPU adapter exists.

mod common;

use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn snapshot(tag: &str, size: &str, steps: Vec<Value>) -> Option<(u32, u32, Vec<u8>)> {
    let dir = std::env::temp_dir().join(format!("seyal-header-{}-{tag}", std::process::id()));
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
            common::skipped(&format!("header GPU test: {err}"));
            None
        } else {
            let _ = common::remove_own(&dir);
            panic!("{err}");
        }
    };
    let _ = common::remove_own(&dir);
    result
}

/// Pixels in the rectangle brighter than `floor` on every channel (text on the dark theme).
fn lit_pixels(
    (w, _h, rgb): &(u32, u32, Vec<u8>),
    floor: u8,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> usize {
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 3) as usize;
            if rgb[i] > floor && rgb[i + 1] > floor && rgb[i + 2] > floor {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn every_pane_header_shows_its_title_in_a_crowded_grid() {
    let mut steps =
        vec![json!({"action":"settings.set","params":{"key":"ui.sidebar","value":"hidden"}})];
    steps.extend((0..7).map(|_| json!({"action":"pane.split","params":{"dir":"right"}})));
    steps.push(json!({"action":"pane.title","params":{
        "title":"a very long pane title that has to be truncated with an ellipsis"}}));
    steps.push(json!({"wait_ms":300}));
    let Some(img) = snapshot("crowd", "1280x800", steps) else {
        return;
    };
    // With eight columns and no sidebar, each pane card is about 150 points wide. Check title
    // pixels between the process tile and the (hover-only) controls on the first row, which
    // sits right under the 54 point title bar.
    let lit = lit_pixels(&img, 100, 50, 70, 84, 90);
    assert!(lit > 20, "the header title is missing: {lit} light pixels");
    // The focused (last) card shows the long title truncated inside its own header.
    let lit = lit_pixels(&img, 190, 1160, 70, 1196, 90);
    assert!(lit > 20, "the long title is missing: {lit} light pixels");
}

#[test]
fn a_scrolled_sidebar_keeps_its_heading_above_the_rows() {
    let mut steps: Vec<Value> = (0..9)
        .map(|_| json!({"action":"pane.split","params":{"dir":"right"}}))
        .collect();
    steps.push(json!({"mouse":"wheel","x":90,"y":155,"lines":-7}));
    let Some(img) = snapshot("sidebar", "1280x500", steps) else {
        return;
    };
    // The list's heading is the "Tabs" caption under the workspace switcher; the rows of the
    // tab and its panes start below it.
    assert!(
        lit_pixels(&img, 150, 10, 88, 60, 110) > 20,
        "heading missing"
    );
    assert!(
        lit_pixels(&img, 150, 40, 112, 150, 400) > 20,
        "tree rows are missing below the heading"
    );
}
