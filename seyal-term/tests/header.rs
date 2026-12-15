#![cfg(unix)]
//! Pane headers and the sidebar heading through the real window pipeline (the offscreen
//! snapshot harness): with many narrow panes every header still shows its title text, and a
//! scrolled sidebar list draws its heading and range apart. Skipped when no GPU adapter exists.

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
    let mut steps: Vec<Value> = (0..7)
        .map(|_| json!({"action":"pane.split","params":{"dir":"right"}}))
        .collect();
    steps.push(json!({"action":"pane.title","params":{
        "title":"a very long pane title that has to be truncated with an ellipsis"}}));
    steps.push(json!({"wait_ms":300}));
    let Some(img) = snapshot("crowd", "1280x800", steps) else {
        return;
    };
    // The first card spans x 268..388. Its title sits right of the icon (x ~290) and left of the
    // controls (x ~340+); before the fix the controls took the whole header and nothing was drawn.
    let lit = lit_pixels(&img, 190, 290, 58, 336, 104);
    assert!(lit > 20, "the header title is missing: {lit} light pixels");
    // The focused (last) card shows the long title truncated inside its own header.
    let lit = lit_pixels(&img, 190, 1172, 58, 1218, 104);
    assert!(lit > 20, "the long title is missing: {lit} light pixels");
}

#[test]
fn a_scrolled_sidebar_draws_heading_and_range_apart() {
    let steps: Vec<Value> = (0..9)
        .map(|_| json!({"action":"pane.split","params":{"dir":"right"}}))
        .collect();
    let Some(img) = snapshot("sidebar", "1280x500", steps) else {
        return;
    };
    // Heading "PANES" starts at x 18 and is about 40px wide; the "1-N of 10" range starts at
    // x ~70. The gap between them holds no text, and both texts are present.
    assert_eq!(
        lit_pixels(&img, 110, 56, 92, 66, 106),
        0,
        "heading and range overlap"
    );
    assert!(
        lit_pixels(&img, 110, 18, 92, 56, 106) > 20,
        "heading missing"
    );
    assert!(
        lit_pixels(&img, 110, 70, 92, 130, 106) > 20,
        "range missing"
    );
}
