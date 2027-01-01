#![cfg(unix)]
//! Interface text weight through the real renderer (the offscreen snapshot harness): dark text on
//! the light menu keeps solid stem cores (the share of solid pixels among edge pixels), the same
//! perceptual coverage the terminal uses. Skipped, with a recorded reason, when no GPU adapter
//! exists. Thresholds are loose: the measured share is 0.29 without the coverage mapping and
//! about 0.55 with it, against 0.49 for the approved mockup.

mod common;

use std::process::{Command, Stdio};

use serde_json::json;

fn render_dropdown() -> Option<(usize, usize, Vec<u8>)> {
    let dir = std::env::temp_dir().join(format!("seyal-uiweight-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let steps = json!([
        {"action":"settings.set","params":{"key":"ui.appearance","value":"light"}},
        {"action":"settings.set","params":{"key":"term.theme","value":"porcelain"}},
        {"key":"Workspaces"},
        {"wait_ms":700}
    ]);
    std::fs::write(dir.join("steps.json"), steps.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            dir.join("final.png").to_str().unwrap(),
            "--size",
            "1180x740",
            "--scale",
            "2",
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
        let gray = buf[..info.buffer_size()]
            .chunks(channels)
            .map(|p| p[0])
            .collect();
        Some((info.width as usize, info.height as usize, gray))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        if common::no_gpu(&err) {
            common::skipped(&format!("interface text weight GPU test: {err}"));
            None
        } else {
            let _ = common::remove_own(&dir);
            panic!("{err}");
        }
    };
    let _ = common::remove_own(&dir);
    result
}

#[test]
fn dark_interface_text_keeps_solid_stems() {
    let Some((width, _height, gray)) = render_dropdown() else {
        return;
    };
    // The dropdown's footer label ("New Workspace"), in physical pixels. The dropdown sits in the
    // sidebar's top corner now and the text is larger, so the box is the label alone, clear of
    // the selected (blue) row above it.
    let (mut solid, mut partial) = (0usize, 0usize);
    for y in 430..485 {
        for x in 95..310 {
            let v = f64::from(gray[y * width + x]);
            let amount = ((255.0 - v) / (255.0 - 28.0)).clamp(0.0, 1.0);
            if amount > 0.85 {
                solid += 1;
            } else if amount > 0.08 {
                partial += 1;
            }
        }
    }
    assert!(solid + partial > 300, "text is on screen");
    let share = solid as f64 / (solid + partial) as f64;
    assert!(share >= 0.42, "solid share {share:.2} is too thin");
    assert!(share <= 0.70, "solid share {share:.2} is too heavy");
}
