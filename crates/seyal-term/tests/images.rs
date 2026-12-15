#![cfg(unix)]
//! Inline images through the real window pipeline: a program draws with the kitty graphics
//! protocol (APC), the snapshot harness renders the frame on the GPU, and the PNG is checked.
//! Skipped when no GPU adapter is available.
mod common;

use std::{
    path::Path,
    process::{Command, Stdio},
};

use serde_json::json;

const MAGENTA: [u8; 3] = [255, 0, 255];

fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            A[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            A[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

/// A solid magenta PNG, made here.
fn magenta_png() -> String {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 16, 16);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&[255, 0, 255].repeat(256)).unwrap();
    drop(w);
    b64(&out)
}

/// The shell command that makes a program send `apc` (kitty graphics) to the terminal.
fn printf_apc(control: &str) -> String {
    format!("printf '\\033_G{control}\\033\\\\\\\\'\n")
}

struct Frame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Frame {
    /// Bounding box (x0, y0, x1, y1 exclusive) and count of pure magenta pixels.
    fn magenta(&self) -> Option<([u32; 4], usize)> {
        let (mut x0, mut y0, mut x1, mut y1, mut n) = (u32::MAX, u32::MAX, 0, 0, 0);
        for y in 0..self.height {
            for x in 0..self.width {
                let i = ((y * self.width + x) * 4) as usize;
                if self.rgba[i..i + 3] == MAGENTA {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                    n += 1;
                }
            }
        }
        (n > 0).then_some(([x0, y0, x1, y1], n))
    }
}

/// Runs the snapshot harness with `text` typed into the focused shell. None: no GPU.
fn render(tag: &str, scale: &str, steps: &[String]) -> Option<Frame> {
    let dir = std::env::temp_dir().join(format!("seyal-img-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("frame.png");
    let mut script = Vec::new();
    for text in steps {
        script.push(json!({"type":"text","session":"focused","text":text}));
        script.push(json!({"wait_ms":700}));
    }
    std::fs::write(dir.join("steps.json"), json!(script).to_string()).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args([
            "--snapshot",
            out.to_str().unwrap(),
            "--size",
            "800x500",
            "--scale",
            scale,
            "--script",
            dir.join("steps.json").to_str().unwrap(),
        ])
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    if !run.status.success() {
        let err = String::from_utf8_lossy(&run.stderr);
        if common::no_gpu(&err) {
            common::skipped(&format!("image GPU test: {err}"));
            return None;
        }
        panic!("snapshot failed: {err}");
    }
    let frame = read_png(&out);
    let _ = common::remove_own(&dir);
    Some(frame)
}

fn read_png(path: &Path) -> Frame {
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        other => panic!("unexpected PNG color type {other:?}"),
    };
    Frame {
        width: info.width,
        height: info.height,
        rgba,
    }
}

#[test]
fn a_kitty_image_is_drawn_in_its_cells_and_scales_with_the_display() {
    let draw = printf_apc(&format!("a=T,f=100,c=10,r=4,q=2;{}", magenta_png()));
    let Some(one) = render("one", "1", std::slice::from_ref(&draw)) else {
        return;
    };
    let ([x0, y0, x1, y1], n) = one.magenta().expect("the image is on screen");
    let (w, h) = (x1 - x0, y1 - y0);
    // Ten by four cells of a monospace font: wider than tall per cell, and solid.
    assert!(w >= 70 && h >= 50 && w > h, "unexpected size {w}x{h}");
    assert!(
        n as f64 > 0.97 * f64::from(w * h),
        "image is not solid: {n} of {}",
        w * h
    );
    // Inside the window, below the title bar and header, and inside the pane padding.
    assert!(x0 >= 8 && y0 >= 60 && x1 <= one.width - 8 && y1 <= one.height - 8);

    let Some(two) = render("two", "2", &[draw]) else {
        return;
    };
    let ([a, b, c, d], _) = two.magenta().expect("the image is on screen at 2x");
    let (w2, h2) = (c - a, d - b);
    // Cells are whole pixels at each scale, so "twice" holds within a few percent.
    let (rw, rh) = (f64::from(w2) / f64::from(w), f64::from(h2) / f64::from(h));
    assert!(
        (1.8..2.2).contains(&rw) && (1.8..2.2).contains(&rh),
        "HiDPI size {w2}x{h2} is not twice {w}x{h}"
    );
}

#[test]
fn images_scroll_away_are_deleted_and_stay_inside_the_pane() {
    let image =
        |extra: &str| printf_apc(&format!("a=T,f=100,c=10,r=4,q=2{extra};{}", magenta_png()));
    let Some(base) = render("base", "1", &[image("")]) else {
        return;
    };
    assert!(base.magenta().is_some());
    // Scrolled out of the viewport by output after it.
    let scrolled = render("scroll", "1", &[image(""), "seq 1 80\n".into()]).unwrap();
    assert!(
        scrolled.magenta().is_none(),
        "image stayed after scrolling away"
    );
    // Deleted by the program (all placements).
    let deleted = render("delete", "1", &[image(""), printf_apc("a=d,d=A,q=2")]).unwrap();
    assert!(deleted.magenta().is_none(), "image stayed after a=d");
    // Far taller than the pane (and not moving the cursor): clipped to the pane card.
    let tall = render(
        "tall",
        "1",
        &[printf_apc(&format!(
            "a=T,f=100,c=10,r=200,C=1,q=2;{}",
            magenta_png()
        ))],
    )
    .unwrap();
    let ([_, _, _, y1], _) = tall.magenta().expect("the tall image is drawn");
    assert!(
        y1 <= tall.height - 8,
        "image drawn past the pane: bottom {y1}"
    );
}
