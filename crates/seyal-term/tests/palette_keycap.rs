#![cfg(unix)]
//! The key cap on the selected palette row, through the real window pipeline (the offscreen
//! snapshot harness): the cap must stay readable on the accent lens in both finishes. The cap is
//! a faint white veil over the lens with white text (it was a white cap with white text). The
//! renderer blends in linear light, so a 20% veil reads about 39% lighter on screen. The text must
//! keep 3:1 against the lens and stay clearly apart from the cap fill. Skipped when no GPU adapter
//! exists.

mod common;

use std::process::{Command, Stdio};

use serde_json::{Value, json};

const ACCENT: [u8; 3] = [0x33, 0x55, 0xff];

fn snapshot(tag: &str, finish: &str) -> Option<(usize, usize, Vec<u8>)> {
    let dir = std::env::temp_dir().join(format!("seyal-keycap-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let open = if cfg!(target_os = "macos") {
        "Cmd+Shift+P"
    } else {
        "Ctrl+Shift+P"
    };
    let steps: Vec<Value> = vec![
        json!({"action":"settings.set","params":{"key":"ui.appearance","value":finish}}),
        json!({"action":"settings.set","params":{"key":"term.theme","value":finish}}),
        json!({"action":"settings.set","params":{"key":"ui.accent","value":"#3355ff"}}),
        json!({"key": open}),
        json!({"wait_ms": 400}),
        json!({"type":"text","text":"find"}),
        json!({"wait_ms": 700}),
    ];
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            "1180x740",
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
        let rgb = buf[..info.buffer_size()]
            .chunks(channels)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        Some((info.width as usize, info.height as usize, rgb))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        if common::no_gpu(&err) {
            common::skipped(&format!("palette key cap GPU test: {err}"));
            None
        } else {
            let _ = common::remove_own(&dir);
            panic!("{err}");
        }
    };
    let _ = common::remove_own(&dir);
    result
}

fn luminance(c: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn near(p: &[u8], c: [u8; 3], tolerance: i32) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= tolerance)
}

fn check(finish: &str) {
    let Some((w, h, rgb)) = snapshot(finish, finish) else {
        return;
    };
    // The cap fill is the lens under a 20% white veil, blended in linear light.
    let to_linear = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let to_srgb = |l: f32| {
        let v = if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round() as u8
    };
    let cap_fill: [u8; 3] = std::array::from_fn(|i| to_srgb(to_linear(ACCENT[i]) * 0.8 + 0.2));
    // The lens first: its box, then the cap at its right end.
    let at = |x: usize, y: usize| &rgb[(y * w + x) * 3..][..3];
    let mut lens = 0usize;
    let (mut x1, mut y0, mut y1) = (0, h, 0);
    for y in 0..h {
        for x in 0..w {
            if near(at(x, y), ACCENT, 3) {
                lens += 1;
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    let mut cap = Vec::new();
    for y in y0..=y1.min(h - 1) {
        for x in x1.saturating_sub(140)..=x1 {
            if near(at(x, y), cap_fill, 4) {
                cap.push((x, y));
            }
        }
    }
    assert!(
        lens > 2000,
        "{finish}: the accent lens is on screen ({lens} px)"
    );
    assert!(
        cap.len() > 120,
        "{finish}: the cap veil is on screen ({} px)",
        cap.len()
    );
    let (x0, x1) = (
        cap.iter().map(|c| c.0).min().unwrap(),
        cap.iter().map(|c| c.0).max().unwrap(),
    );
    let (y0, y1) = (
        cap.iter().map(|c| c.1).min().unwrap(),
        cap.iter().map(|c| c.1).max().unwrap(),
    );
    // The cap sits at the lens's right end, not scattered over the window.
    assert!(
        y1 - y0 < 24 && x1 - x0 < 120,
        "{finish}: {x0}..{x1} {y0}..{y1}"
    );
    let text = (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .filter(|(x, y)| near(&rgb[(y * w + x) * 3..][..3], [255; 3], 24))
        .count();
    assert!(
        text >= 8,
        "{finish}: the cap text is drawn in white ({text} px)"
    );
    let on_lens = contrast([255; 3], ACCENT);
    assert!(
        on_lens >= 3.0,
        "{finish}: cap text on the lens {on_lens:.2}:1"
    );
    let on_cap = contrast([255; 3], cap_fill);
    assert!(
        on_cap >= 2.5,
        "{finish}: cap text on its fill {on_cap:.2}:1"
    );
    assert!(
        contrast(cap_fill, ACCENT) >= 1.4,
        "{finish}: the cap stands out from the lens"
    );
}

#[test]
fn the_key_cap_on_the_selected_palette_row_is_readable_in_the_light_finish() {
    check("light");
}

#[test]
fn the_key_cap_on_the_selected_palette_row_is_readable_in_the_dark_finish() {
    check("dark");
}
