#![cfg(unix)]
//! Terminal text weight and shade fills through the real renderer (the offscreen snapshot
//! harness): a run of U+2591 is one flat colour with no seams, and regular text keeps solid stem
//! cores with a comparable weight on light and dark backgrounds. The weight thresholds were
//! calibrated with the default font on one macOS adapter; they are loose on purpose. Skipped when
//! no GPU adapter exists.

mod common;

use std::process::{Command, Stdio};

use serde_json::json;

struct Shot {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

impl Shot {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    /// Bounding box (x0, y0, x1, y1 exclusive) of every pixel exactly equal to `color`.
    fn bounds_of(&self, color: [u8; 3]) -> Option<(usize, usize, usize, usize)> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..self.height {
            for x in 0..self.width {
                if self.at(x, y) == color {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
        }
        (x1 > x0).then_some((x0, y0, x1, y1))
    }
}

/// Runs `printf` in the focused pane at the given scale and returns the frame, or None when there is no GPU.
fn render(tag: &str, scale: &str, command: &str) -> Option<Shot> {
    let dir = std::env::temp_dir().join(format!("seyal-weight-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let steps = json!([
        {"type": "text", "session": "focused", "text": format!("{command}\n")},
        {"wait_ms": 1200}
    ]);
    std::fs::write(dir.join("steps.json"), steps.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            "900x300",
            "--scale",
            scale,
            "--script",
            dir.join("steps.json").to_str().unwrap(),
        ])
        .env("HOME", &dir)
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let shot = if out.status.success() {
        let mut reader = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(dir.join("final.png")).unwrap(),
        ))
        .read_info()
        .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let channels = info.color_type.samples();
        let rgb = buf[..info.buffer_size()]
            .chunks(channels)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        Some(Shot {
            width: info.width as usize,
            height: info.height as usize,
            rgb,
        })
    } else {
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        if common::no_gpu(&err) {
            common::skipped(&format!("text weight GPU test: {err}"));
            None
        } else {
            let _ = common::remove_own(&dir);
            panic!("{err}");
        }
    };
    let _ = common::remove_own(&dir);
    shot
}

const LIGHT: [u8; 3] = [247, 247, 247];
const DARK: [u8; 3] = [49, 51, 66];

fn sgr(fg: [u8; 3], bg: [u8; 3]) -> String {
    format!(
        "\\033[38;2;{};{};{}m\\033[48;2;{};{};{}m",
        fg[0], fg[1], fg[2], bg[0], bg[1], bg[2]
    )
}

/// Ink on the red channel between background and foreground, over the line's own cells:
/// (total ink, pixels at >= 90% ink, pixels between 10% and 90%).
fn ink(shot: &Shot, fg: [u8; 3], bg: [u8; 3]) -> (f64, usize, usize) {
    let (x0, y0, x1, y1) = shot.bounds_of(bg).expect("the styled line is on screen");
    let (mut total, mut solid, mut partial) = (0.0, 0, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            let r = f64::from(shot.at(x, y)[0]);
            let amount =
                ((r - f64::from(bg[0])) / (f64::from(fg[0]) - f64::from(bg[0]))).clamp(0.0, 1.0);
            total += amount;
            if amount >= 0.9 {
                solid += 1;
            } else if amount >= 0.1 {
                partial += 1;
            }
        }
    }
    (total, solid, partial)
}

#[test]
fn full_blocks_and_light_shade_tracks_are_one_flat_colour() {
    for (tag, fg, bg) in [("shade-light", DARK, LIGHT), ("shade-dark", LIGHT, DARK)] {
        // Padding cells keep the line's background visible on both sides of the track.
        let line = format!(
            "printf '{}  ██████░░░░░░░░░░░░░░  \\033[0m\\n'",
            sgr(fg, bg)
        );
        let Some(shot) = render(tag, "1", &line) else {
            return;
        };
        let (x0, y0, x1, y1) = shot.bounds_of(bg).expect("padding cells are on screen");
        let mut colours = std::collections::BTreeSet::new();
        for y in y0..y1 {
            for x in x0..x1 {
                colours.insert(shot.at(x, y));
            }
        }
        // The line's background, the filled blocks and the track: no dots, no seams between cells.
        assert_eq!(colours.len(), 3, "{tag}: bar colours {colours:?}");
        assert!(
            colours.contains(&bg) && colours.contains(&fg),
            "{tag}: background or filled block missing"
        );
    }
}

#[test]
fn text_keeps_solid_stems_with_comparable_weight_on_both_backgrounds() {
    let text = "the minimum width  the minimum width";
    let mut results = Vec::new();
    for (tag, fg, bg) in [("text-light", DARK, LIGHT), ("text-dark", LIGHT, DARK)] {
        let line = format!("printf '{}  {text}  \\033[0m\\n'", sgr(fg, bg));
        let Some(shot) = render(tag, "2", &line) else {
            return;
        };
        results.push(ink(&shot, fg, bg));
    }
    for (name, (_, solid, partial)) in ["dark on light", "light on dark"].iter().zip(&results) {
        let core = *solid as f64 / (*solid + *partial) as f64;
        assert!(
            core >= 0.40,
            "{name}: only {core:.2} of stem pixels are solid"
        );
    }
    // The solid-core check above is what tells this renderer from the previous one; this ratio
    // only guards against bringing back a polarity bias (thin on one background, heavy on the other).
    let (light_bg, dark_bg) = (results[0].0, results[1].0);
    let ratio = light_bg / dark_bg;
    assert!(
        (0.7..=1.2).contains(&ratio),
        "weight on light vs dark background differs: {ratio:.2}"
    );
}
