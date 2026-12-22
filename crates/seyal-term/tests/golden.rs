#![cfg(unix)]
//! Visual regression for the window chrome (#142), through the real renderer (`--snapshot`).
//!
//! * Golden scenes compare small captures with committed baselines in `tests/golden/`, within a
//!   tolerance. Baselines depend on the GPU adapter and the installed fonts, so a scene is
//!   compared only on the adapter named in `tests/golden/ADAPTER` (a hardware adapter); on any
//!   other it is skipped and counted as skipped. Regenerate on that hardware with
//!   `SEYAL_UPDATE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden` and review the images
//!   before committing; never refresh a baseline to hide a defect.
//! * The focus test needs no baseline: with colour removed, a focused pane must still differ from
//!   an unfocused one, so focus is never carried by colour alone.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Fraction of pixels allowed to differ, and how far one channel may move before a pixel counts.
const MAX_DIFFERENT: f64 = 0.005;
const CHANNEL_TOLERANCE: i32 = 24;

struct Capture {
    dir: PathBuf,
    adapter: String,
    hardware: bool,
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Runs one script with a neutral private HOME and prompt (no account or machine name in the
/// picture). `None`, recorded as skipped, when there is no GPU adapter.
fn run(tag: &str, size: &str, scale: &str, steps: Vec<Value>) -> Option<Capture> {
    let dir = common::unique_dir(tag);
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".profile"), "PS1='seyal$ '\n").unwrap();
    let mut steps = steps;
    steps.push(json!({"snapshot": dir.join("final.png")}));
    std::fs::write(dir.join("steps.json"), json!(steps).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .args(["--snapshot"])
        .arg(dir.join("final.png"))
        .args(["--size", size, "--scale", scale, "--script"])
        .arg(dir.join("steps.json"))
        .current_dir(&home)
        .env("HOME", &home)
        .env("SHELL", "/bin/sh")
        .env("ENV", home.join(".profile"))
        .env("SEYAL_STATE_DIR", dir.join("state"))
        .env("SEYAL_SOCKET", dir.join("s.sock"))
        .env_remove("SEYAL_CONFIG")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("SEYAL_SNAPSHOT_FONT")
        .env_remove("SEYAL_PANE")
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_SESSION")
        .env_remove("SEYAL_SHELL_INTEGRATION")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if common::no_gpu(&stderr) {
        common::skipped(&format!("golden {tag}: {stderr}"));
        return None;
    }
    assert!(out.status.success(), "{tag} failed:\n{stderr}");
    let line = stderr
        .lines()
        .find_map(|l| l.strip_prefix("snapshot GPU adapter: "))
        .unwrap_or("unknown (unknown)");
    let hardware = !line.contains("Cpu") && !line.contains("Other") && !line.contains("Virtual");
    let adapter = line.rsplit_once(" (").map_or(line, |(n, _)| n).to_owned();
    Some(Capture {
        dir,
        adapter,
        hardware,
    })
}

struct Image {
    width: u32,
    height: u32,
    rgb: Vec<[u8; 3]>,
}

fn load(path: &Path) -> Image {
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    ))
    .read_info()
    .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let step = info.color_type.samples();
    let rgb = buf[..info.buffer_size()]
        .chunks(step)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    Image {
        width: info.width,
        height: info.height,
        rgb,
    }
}

fn save(path: &Path, img: &Image) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    let mut w = enc.write_header().unwrap();
    let flat: Vec<u8> = img.rgb.iter().flatten().copied().collect();
    w.write_image_data(&flat).unwrap();
}

/// The share of pixels where any channel moved more than the tolerance.
fn different(a: &Image, b: &Image) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height), "size changed");
    let n = a
        .rgb
        .iter()
        .zip(&b.rgb)
        .filter(|(p, q)| {
            p.iter()
                .zip(q.iter())
                .any(|(x, y)| (i32::from(*x) - i32::from(*y)).abs() > CHANNEL_TOLERANCE)
        })
        .count();
    n as f64 / a.rgb.len() as f64
}

/// Compares `scene` (a file of the capture) with its baseline, or writes the baseline.
fn check(capture: &Capture, scene: &str) {
    let actual = load(&capture.dir.join(format!("{scene}.png")));
    let baseline = golden_dir().join(format!("{scene}.png"));
    if std::env::var_os("SEYAL_UPDATE_GOLDEN").is_some() {
        if !capture.hardware {
            panic!(
                "baselines are generated on a hardware adapter, not {}",
                capture.adapter
            );
        }
        std::fs::create_dir_all(golden_dir()).unwrap();
        save(&baseline, &actual);
        std::fs::write(
            golden_dir().join("ADAPTER"),
            format!("{}\n", capture.adapter),
        )
        .unwrap();
        return;
    }
    let wanted = std::fs::read_to_string(golden_dir().join("ADAPTER")).unwrap_or_default();
    if !capture.hardware || wanted.trim() != capture.adapter {
        common::skipped(&format!(
            "golden {scene}: baselines are for {:?}, this is {:?}",
            wanted.trim(),
            capture.adapter
        ));
        return;
    }
    let expected = load(&baseline);
    let share = different(&actual, &expected);
    if share > MAX_DIFFERENT {
        let keep = std::env::var_os("SEYAL_GOLDEN_OUT").map(PathBuf::from);
        if let Some(out) = keep {
            std::fs::create_dir_all(&out).unwrap();
            save(&out.join(format!("{scene}.actual.png")), &actual);
        }
        panic!(
            "{scene}: {:.2}% of pixels differ from the baseline (limit {:.2}%); set SEYAL_GOLDEN_OUT=<dir> to keep the capture",
            share * 100.0,
            MAX_DIFFERENT * 100.0
        );
    }
}

fn shot(dir: &str, name: &str) -> Value {
    // The runner resolves the path at run time; a placeholder is replaced below.
    json!({"snapshot": format!("{dir}/{name}.png")})
}

/// Splits the focused pane until `total` panes exist, alternating the direction.
fn grow_to(steps: &mut Vec<Value>, from: usize, total: usize) {
    for i in from..total {
        let dir = if i % 2 == 1 { "right" } else { "down" };
        steps.push(json!({"action":"pane.split","params":{"dir":dir}}));
        steps.push(json!({"wait_ms":60}));
    }
    steps.push(json!({"wait_ms":700}));
    // The model really holds that many panes, even where the window can only show some of them.
    steps.push(json!({"assert_panes": total}));
}

fn busy() -> Value {
    json!({"type":"text","session":"focused","text":"printf 'line %s\\n' 1 2 3 4 5 6\n"})
}

/// Runs a scene group: `build(dir)` returns the steps, each ending a scene with a snapshot.
fn group(tag: &str, size: &str, scale: &str, scenes: &[&str], build: impl Fn(&str) -> Vec<Value>) {
    // The scene directory is only known once created, so make it first and reuse it.
    let dir = common::unique_dir(&format!("{tag}-paths"));
    let dir_text = dir.to_string_lossy().to_string();
    let steps = build(&dir_text);
    let Some(capture) = run(tag, size, scale, steps) else {
        return;
    };
    // Scenes were written into `dir_text`; wrap them as a capture from that folder.
    let capture = Capture {
        dir,
        adapter: capture.adapter,
        hardware: capture.hardware,
    };
    for scene in scenes {
        check(&capture, scene);
    }
}

#[test]
fn dark_scenes_match_their_baselines_from_empty_to_forty_panes() {
    group(
        "golden-dark",
        "640x400",
        "1",
        &[
            "dark-1pane",
            "dark-2panes-busy",
            "dark-10panes",
            "dark-40panes",
        ],
        |d| {
            let mut s = vec![json!({"wait_ms":500}), shot(d, "dark-1pane")];
            grow_to(&mut s, 1, 2);
            s.push(busy());
            s.push(json!({"wait_ms":300}));
            s.push(shot(d, "dark-2panes-busy"));
            grow_to(&mut s, 2, 10);
            s.push(shot(d, "dark-10panes"));
            grow_to(&mut s, 10, 40);
            s.push(shot(d, "dark-40panes"));
            s
        },
    );
}

#[test]
fn light_scenes_match_their_baselines() {
    group(
        "golden-light",
        "640x400",
        "1",
        &["light-1pane", "light-2panes-busy"],
        |d| {
            let mut s = vec![
                json!({"action":"settings.set","params":{"key":"term.theme","value":"light"}}),
                json!({"action":"settings.set","params":{"key":"ui.appearance","value":"light"}}),
                json!({"wait_ms":500}),
                shot(d, "light-1pane"),
            ];
            grow_to(&mut s, 1, 2);
            s.push(busy());
            s.push(json!({"wait_ms":300}));
            s.push(shot(d, "light-2panes-busy"));
            s
        },
    );
}

#[test]
fn compact_large_and_high_density_windows_match_their_baselines() {
    group("golden-compact", "420x280", "1", &["compact-2panes"], |d| {
        let mut s = vec![json!({"wait_ms":500})];
        grow_to(&mut s, 1, 2);
        s.push(shot(d, "compact-2panes"));
        s
    });
    group("golden-large", "960x600", "1", &["large-2panes"], |d| {
        let mut s = vec![json!({"wait_ms":500})];
        grow_to(&mut s, 1, 2);
        s.push(busy());
        s.push(json!({"wait_ms":300}));
        s.push(shot(d, "large-2panes"));
        s
    });
    group("golden-2x", "400x260", "2", &["dark-1pane-2x"], |d| {
        vec![json!({"wait_ms":500}), shot(d, "dark-1pane-2x")]
    });
}

fn luma(p: [u8; 3]) -> i32 {
    (299 * i32::from(p[0]) + 587 * i32::from(p[1]) + 114 * i32::from(p[2])) / 1000
}

/// With colour removed, moving focus from one pane to the other still changes what is drawn in
/// the pane that gained or lost it: focus never rests on hue alone. Both themes, any adapter.
#[test]
fn focus_is_visible_in_greyscale() {
    for (tag, theme) in [("focus-dark", "dark"), ("focus-light", "light")] {
        let dir = common::unique_dir(&format!("{tag}-paths"));
        let d = dir.to_string_lossy().to_string();
        let mut steps = vec![
            json!({"action":"settings.set","params":{"key":"term.theme","value":theme}}),
            json!({"action":"settings.set","params":{"key":"ui.appearance","value":theme}}),
            json!({"wait_ms":400}),
            json!({"action":"pane.split","params":{"dir":"right"}}),
            json!({"wait_ms":700}),
            json!({"action":"pane.focus_directional","params":{"direction":"left"}}),
            json!({"wait_ms":400}),
            shot(&d, "left"),
            json!({"action":"pane.focus_directional","params":{"direction":"right"}}),
            json!({"wait_ms":400}),
        ];
        steps.push(json!({"wait_ms":100}));
        let Some(_) = run(tag, "640x400", "1", {
            let mut s = steps.clone();
            s.push(shot(&d, "right"));
            s
        }) else {
            return;
        };
        let (left, right) = (load(&dir.join("left.png")), load(&dir.join("right.png")));
        assert_eq!((left.width, left.height), (right.width, right.height));
        // Pixels whose brightness (not hue) moved by a visible step between the two captures.
        let moved = left
            .rgb
            .iter()
            .zip(&right.rgb)
            .filter(|(a, b)| (luma(**a) - luma(**b)).abs() >= 6)
            .count();
        eprintln!("{theme}: {moved} pixels changed brightness with focus");
        assert!(
            moved >= 150,
            "{theme}: moving focus changed only {moved} pixels in greyscale; focus must not rely on colour"
        );
    }
}
