#![cfg(unix)]
//! Visual regression for the window chrome (#142), through the real renderer (`--snapshot`).
//!
//! * Golden scenes compare small captures with committed baselines in `tests/golden/`, within a
//!   tolerance. Comparison runs on any hardware adapter; a software adapter or no GPU skips, with
//!   the reason and the adapter, and is counted as skipped. `ADAPTER` records the machine that
//!   generated the baselines. `SEYAL_REQUIRE_GOLDEN=1` turns every skip into a failure. Regenerate
//!   on hardware with `SEYAL_UPDATE_GOLDEN=1 scripts/test.sh -p seyal-term --test golden` and
//!   review the images before committing; never refresh a baseline to hide a defect.
//! * The token and focus tests need no baseline (token values and ring contrast on hardware
//!   adapters; the greyscale focus share on any adapter): flat regions
//!   placed from the window's own layout (`{"layout": path}`) carry their design tokens, and with
//!   colour removed every side of a focused card still changes, so focus is never carried by
//!   colour alone.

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

/// Records a skip that names its reason and adapter, counted by the test runner. With
/// `SEYAL_REQUIRE_GOLDEN=1` (set on the reference Mac) any skip fails the test instead, so a
/// machine that should compare every scene never passes without comparing.
fn skip(reason: &str) {
    if std::env::var_os("SEYAL_REQUIRE_GOLDEN").is_some_and(|v| v == "1") {
        panic!("SEYAL_REQUIRE_GOLDEN=1 and this would be skipped: {reason}");
    }
    common::skipped(reason);
}

/// Runs one script with a neutral private HOME and prompt (no account or machine name in the
/// picture). `Err` with the reason when there is no GPU adapter.
fn run(
    dir: PathBuf,
    tag: &str,
    size: &str,
    scale: &str,
    steps: Vec<Value>,
) -> Result<Capture, String> {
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
        .env_remove("SEYAL_PANE_ROUTE")
        .env_remove("SEYAL_SESSION")
        .env_remove("SEYAL_SHELL_INTEGRATION")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if common::no_gpu(&stderr) {
        return Err(format!(
            "golden {tag}: no GPU adapter, nothing rendered ({})",
            stderr.trim()
        ));
    }
    assert!(out.status.success(), "{tag} failed:\n{stderr}");
    let line = stderr
        .lines()
        .find_map(|l| l.strip_prefix("snapshot GPU adapter: "))
        .unwrap_or("unknown (unknown)");
    let hardware = !line.contains("Cpu") && !line.contains("Other") && !line.contains("Virtual");
    let adapter = line.rsplit_once(" (").map_or(line, |(n, _)| n).to_owned();
    Ok(Capture {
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
    if !capture.hardware {
        skip(&format!(
            "golden {scene}: this is a software adapter, {:?}, so the scene is not compared",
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

/// Runs a scene group: `build(dir)` returns the steps, each scene ending with a snapshot into
/// `dir`; every named scene is then compared with its baseline.
fn group(tag: &str, size: &str, scale: &str, scenes: &[&str], build: impl Fn(&str) -> Vec<Value>) {
    let dir = common::unique_dir(tag);
    let steps = build(&dir.to_string_lossy());
    let capture = match run(dir, tag, size, scale, steps) {
        Ok(capture) => capture,
        Err(reason) => return skip(&reason),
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
fn light_scenes_match_their_baselines_from_empty_to_forty_panes() {
    group(
        "golden-light",
        "640x400",
        "1",
        &[
            "light-1pane",
            "light-2panes-busy",
            "light-10panes",
            "light-40panes",
        ],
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
            grow_to(&mut s, 2, 10);
            s.push(shot(d, "light-10panes"));
            grow_to(&mut s, 10, 40);
            s.push(shot(d, "light-40panes"));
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
    group(
        "golden-compact-2x",
        "420x280",
        "2",
        &["compact-2panes-2x"],
        |d| {
            let mut s = vec![json!({"wait_ms":500})];
            grow_to(&mut s, 1, 2);
            s.push(shot(d, "compact-2panes-2x"));
            s
        },
    );
    // Large at 2× is capped at 800x500 points (1600x1000 pixels) to keep the baseline small.
    group(
        "golden-large-2x",
        "800x500",
        "2",
        &["large-2panes-2x"],
        |d| {
            let mut s = vec![json!({"wait_ms":500})];
            grow_to(&mut s, 1, 2);
            s.push(busy());
            s.push(json!({"wait_ms":300}));
            s.push(shot(d, "large-2panes-2x"));
            s
        },
    );
    group(
        "golden-2x-dark",
        "640x400",
        "2",
        &[
            "dark-1pane-2x",
            "dark-2panes-busy-2x",
            "dark-10panes-2x",
            "dark-40panes-2x",
        ],
        |d| {
            let mut s = vec![json!({"wait_ms":500}), shot(d, "dark-1pane-2x")];
            grow_to(&mut s, 1, 2);
            s.push(busy());
            s.push(json!({"wait_ms":300}));
            s.push(shot(d, "dark-2panes-busy-2x"));
            grow_to(&mut s, 2, 10);
            s.push(shot(d, "dark-10panes-2x"));
            grow_to(&mut s, 10, 40);
            s.push(shot(d, "dark-40panes-2x"));
            s
        },
    );
    group(
        "golden-2x-light",
        "640x400",
        "2",
        &["light-1pane-2x"],
        |d| {
            vec![
                json!({"action":"settings.set","params":{"key":"term.theme","value":"light"}}),
                json!({"action":"settings.set","params":{"key":"ui.appearance","value":"light"}}),
                json!({"wait_ms":500}),
                shot(d, "light-1pane-2x"),
            ]
        },
    );
}

fn luma(p: [u8; 3]) -> i32 {
    (299 * i32::from(p[0]) + 587 * i32::from(p[1]) + 114 * i32::from(p[2])) / 1000
}

/// WCAG relative luminance and contrast ratio.
fn luminance(p: [u8; 3]) -> f64 {
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2])
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// How far one channel of a flat region may sit from its token: blending and dithering only.
const TOKEN_TOLERANCE: i32 = 3;

/// `#rrggbb` (an alpha suffix is ignored).
fn rgb(value: &Value) -> [u8; 3] {
    let text = value
        .as_str()
        .unwrap_or_else(|| panic!("not a colour: {value}"));
    let byte = |i: usize| u8::from_str_radix(&text[1 + 2 * i..3 + 2 * i], 16).unwrap();
    [byte(0), byte(1), byte(2)]
}

fn rect(value: &Value) -> [f64; 4] {
    let v: Vec<f64> = value
        .as_array()
        .unwrap_or_else(|| panic!("not a rect: {value}"))
        .iter()
        .map(|n| n.as_f64().unwrap())
        .collect();
    [v[0], v[1], v[2], v[3]]
}

fn near(p: [u8; 3], token: [u8; 3]) -> bool {
    p.iter()
        .zip(token)
        .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= TOKEN_TOLERANCE)
}

/// One window with two panes side by side, captured with focus on each in turn, with the
/// layout (`{"layout": path}`) dumped beside each capture.
struct FocusPair {
    tag: String,
    dark: bool,
    scale: f64,
    adapter: String,
    /// A hardware adapter: token values and contrast are checked only there (a software
    /// rasteriser blends differently); the greyscale share check runs on any adapter.
    hardware: bool,
    /// Focus on the left pane, then on the right one.
    shots: [(Image, Value); 2],
}

impl FocusPair {
    fn px(&self, shot: usize, x: u32, y: u32) -> [u8; 3] {
        let img = &self.shots[shot].0;
        img.rgb[(y * img.width + x) as usize]
    }

    fn layout(&self, shot: usize) -> &Value {
        &self.shots[shot].1
    }

    fn token(&self, name: &str) -> [u8; 3] {
        rgb(&self.layout(0)["tokens"][name])
    }

    /// The card of the pane that has (or lacks) focus in `shot`.
    fn card(&self, shot: usize, focused: bool) -> [f64; 4] {
        let pane = self.layout(shot)["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["focused"] == focused)
            .unwrap_or_else(|| panic!("{}: no pane with focused={focused}", self.tag));
        rect(&pane["card"])
    }

    fn content(&self, shot: usize, index: usize) -> [f64; 4] {
        rect(&self.layout(shot)["panes"][index]["content"])
    }

    /// Physical pixel range covering `[from, to)` logical points.
    fn span(&self, from: f64, to: f64) -> std::ops::Range<u32> {
        ((from * self.scale).ceil() as u32)..((to * self.scale).floor() as u32)
    }
}

/// The captures for every finish and scale, made once and shared by the token and focus tests,
/// or why they could not be made (each test records the skip).
fn focus_pairs() -> &'static Result<Vec<FocusPair>, String> {
    static PAIRS: std::sync::OnceLock<Result<Vec<FocusPair>, String>> = std::sync::OnceLock::new();
    PAIRS.get_or_init(|| {
        let mut pairs = Vec::new();
        for theme in ["dark", "light"] {
            for scale in ["1", "2"] {
                let tag = format!("focus-{theme}-{scale}x");
                let dir = common::unique_dir(&tag);
                let d = dir.to_string_lossy().to_string();
                let steps = vec![
                    json!({"action":"settings.set","params":{"key":"term.theme","value":theme}}),
                    json!({"action":"settings.set","params":{"key":"ui.appearance","value":theme}}),
                    json!({"wait_ms":400}),
                    json!({"action":"pane.split","params":{"dir":"right"}}),
                    json!({"wait_ms":700}),
                    json!({"action":"pane.focus_directional","params":{"direction":"left"}}),
                    json!({"wait_ms":400}),
                    json!({"layout": format!("{d}/left.json")}),
                    shot(&d, "left"),
                    json!({"action":"pane.focus_directional","params":{"direction":"right"}}),
                    json!({"wait_ms":400}),
                    json!({"layout": format!("{d}/right.json")}),
                    shot(&d, "right"),
                ];
                let capture = run(dir.clone(), &tag, "640x400", scale, steps)?;
                let read = |name: &str| -> (Image, Value) {
                    let image = load(&dir.join(format!("{name}.png")));
                    let layout: Value = serde_json::from_slice(
                        &std::fs::read(dir.join(format!("{name}.json"))).unwrap(),
                    )
                    .unwrap();
                    if let Some(out) = std::env::var_os("SEYAL_GOLDEN_OUT").map(PathBuf::from) {
                        std::fs::create_dir_all(&out).unwrap();
                        save(&out.join(format!("{tag}-{name}.png")), &image);
                    }
                    (image, layout)
                };
                pairs.push(FocusPair {
                    dark: theme == "dark",
                    scale: scale.parse().unwrap(),
                    adapter: capture.adapter.clone(),
                    hardware: capture.hardware,
                    shots: [read("left"), read("right")],
                    tag,
                });
            }
        }
        Ok(pairs)
    })
}

/// The pairs, or `None` after recording why they could not be made.
fn pairs_or_skip(test: &str) -> Option<&'static [FocusPair]> {
    match focus_pairs() {
        Ok(pairs) => Some(pairs),
        Err(reason) => {
            skip(&format!("{test}: {reason}"));
            None
        }
    }
}

/// Flat regions of the rendered chrome carry their design tokens (`docs/design/design-system.md`
/// §2), read from the layout the window reports: the sidebar's window surface, the card body, the
/// card's hairline edge and the focus ring's hue. These regions hold no text, so the check does
/// not depend on fonts or on the reference adapter; it runs on any hardware adapter (a software
/// adapter is skipped, with its name). The card edge is the palette's border colour, not a §2
/// token; `contrast_tests.rs` pins it per finish.
#[test]
fn rendered_surfaces_carry_their_design_tokens() {
    let Some(pairs) = pairs_or_skip("tokens") else {
        return;
    };
    for pair in pairs {
        let tag = &pair.tag;
        if !pair.hardware {
            skip(&format!(
                "tokens {tag}: software adapter {:?}; token values are checked on a hardware adapter",
                pair.adapter
            ));
            continue;
        }
        let window = pair.token("surface.window");
        let card = pair.token("surface.card");
        let edge = rgb(&pair.layout(0)["card"]["edge"]);
        let accent = pair.token("accent");
        let radius = pair.layout(0)["card"]["radius"].as_f64().unwrap();
        // Sidebar: a strip at its right margin, beside the rows, over the middle of the grid.
        // Focus is on the right pane, so no ring or halo is near it.
        let side = rect(&pair.layout(1)["left_panel"]);
        let grid = rect(&pair.layout(1)["workspace"]);
        let right = side[0] + side[2];
        for y in pair.span(grid[1] + grid[3] * 0.3, grid[1] + grid[3] * 0.7) {
            for x in pair.span(right - 9.0, right - 3.0) {
                let p = pair.px(1, x, y);
                assert!(
                    near(p, window),
                    "{tag}: sidebar pixel ({x},{y}) {p:?} is not surface.window {window:?}"
                );
            }
        }
        // Card body: the lower part of each pane's terminal, below the prompt.
        for (shot, index) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let c = pair.content(shot, index);
            for y in pair.span(c[1] + c[3] * 0.6, c[1] + c[3] - 8.0) {
                for x in pair.span(c[0] + 8.0, c[0] + c[2] - 8.0) {
                    let p = pair.px(shot, x, y);
                    assert!(
                        near(p, card),
                        "{tag}: card pixel ({x},{y}) {p:?} is not surface.card {card:?}"
                    );
                }
            }
        }
        // Hairline: the outer side of the card without focus (the side next to the focused card
        // carries its halo), along its straight part. At 2× the 0.5 pt edge fills one pixel with
        // its colour; at 1× it covers half of the card's first pixel, so that pixel has moved from
        // the card at least a third of the way to the edge colour (a missing hairline leaves it
        // the card, or a card and window blend that has moved less, or away from the edge).
        for shot in [0, 1] {
            let c = pair.card(shot, false);
            let column = if shot == 0 {
                ((c[0] + c[2]) * pair.scale).ceil() as u32 - 1
            } else {
                (c[0] * pair.scale).floor() as u32
            };
            {
                let x = column;
                for y in pair.span(c[1] + radius + 2.0, c[1] + c[3] - radius - 2.0) {
                    let p = pair.px(shot, x, y);
                    let ok = if pair.scale >= 2.0 {
                        near(p, edge)
                    } else {
                        let coverage: Vec<f64> = (0..3)
                            .filter(|&i| (i32::from(edge[i]) - i32::from(card[i])).abs() >= 10)
                            .map(|i| {
                                (f64::from(p[i]) - f64::from(card[i]))
                                    / (f64::from(edge[i]) - f64::from(card[i]))
                            })
                            .collect();
                        !coverage.is_empty() && coverage.iter().all(|c| (0.35..=1.1).contains(c))
                    };
                    assert!(
                        ok,
                        "{tag}: hairline pixel ({x},{y}) {p:?}; edge {edge:?}, card {card:?}, window {window:?}"
                    );
                }
            }
        }
        // Focus ring: its strongest pixel at the middle of each side of the focused card is the
        // accent laid over what was there without focus (one coverage for every channel), not
        // another hue.
        for shot in [0, 1] {
            for side in ring_sides(pair, shot) {
                let (peak, under) = side.middle_peak(pair, shot);
                let alphas: Vec<f64> = (0..3)
                    .filter(|&i| (i32::from(accent[i]) - i32::from(under[i])).abs() >= 40)
                    .map(|i| {
                        (f64::from(peak[i]) - f64::from(under[i]))
                            / (f64::from(accent[i]) - f64::from(under[i]))
                    })
                    .collect();
                let (lo, hi) = alphas
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(lo, hi), a| (lo.min(*a), hi.max(*a)));
                assert!(
                    !alphas.is_empty() && lo >= 0.45 && hi <= 1.05 && hi - lo <= 0.2,
                    "{tag} {}: ring pixel {peak:?} over {under:?} is not accent {accent:?} (coverage per channel {alphas:?})",
                    side.name
                );
            }
        }
        eprintln!("{tag} ({}): tokens match", pair.adapter);
    }
}

/// One side of a card: positions along its straight part, each with the pixels across the edge
/// where the focus ring sits (from 2.5 pt outside to 1.5 pt inside).
struct RingSide {
    name: &'static str,
    /// For each position, the pixels across the edge, outside first.
    across: Vec<Vec<(u32, u32)>>,
}

fn ring_sides(pair: &FocusPair, shot: usize) -> Vec<RingSide> {
    let c = pair.card(shot, true);
    let radius = pair.layout(shot)["card"]["radius"].as_f64().unwrap();
    let s = pair.scale;
    let along = |from: f64, len: f64| pair.span(from + radius + 2.0, from + len - radius - 2.0);
    let across = |edge: f64, outward: f64| -> Vec<u32> {
        let (a, b) = (edge + outward * 2.5, edge - outward * 1.5);
        let (lo, hi) = (a.min(b), a.max(b));
        let mut v: Vec<u32> = ((lo * s).floor() as u32..(hi * s).ceil() as u32).collect();
        if outward > 0.0 {
            v.reverse();
        }
        v
    };
    let (left, right) = (c[0], c[0] + c[2]);
    let (top, bottom) = (c[1], c[1] + c[3]);
    let vertical = |name, edge: f64, outward: f64| RingSide {
        name,
        across: along(top, c[3])
            .map(|y| across(edge, outward).into_iter().map(|x| (x, y)).collect())
            .collect(),
    };
    let horizontal = |name, edge: f64, outward: f64| RingSide {
        name,
        across: along(left, c[2])
            .map(|x| across(edge, outward).into_iter().map(|y| (x, y)).collect())
            .collect(),
    };
    vec![
        vertical("left", left, -1.0),
        vertical("right", right, 1.0),
        horizontal("top", top, -1.0),
        horizontal("bottom", bottom, 1.0),
    ]
}

impl RingSide {
    /// At one position: the pixel that changed most in brightness with focus, with focus and
    /// without it (from the other capture).
    fn peak(pair: &FocusPair, shot: usize, pixels: &[(u32, u32)]) -> ([u8; 3], [u8; 3]) {
        pixels
            .iter()
            .map(|&(x, y)| (pair.px(shot, x, y), pair.px(1 - shot, x, y)))
            .max_by_key(|(on, off)| (luma(*on) - luma(*off)).abs())
            .unwrap()
    }

    fn middle_peak(&self, pair: &FocusPair, shot: usize) -> ([u8; 3], [u8; 3]) {
        Self::peak(pair, shot, &self.across[self.across.len() / 2])
    }
}

/// The weakest focus ring contrast against `surface.window` that the light finishes reach today
/// (Porcelain measured 2.65–2.82:1 on the reference Mac). It is below the 3:1 of WCAG 1.4.11; the
/// owner kept the approved ring (2026-12-22, #527) and this floor stops it getting weaker.
const LIGHT_RING_FLOOR: f64 = 2.6;
/// WCAG 1.4.11 non-text contrast, met by the dark finishes.
const RING_CONTRAST: f64 = 3.0;

/// Focus never rests on hue alone: with colour removed, every side of the focused card changes
/// brightness along at least 80% of its straight length when focus moves to it, in both finishes,
/// at 1× and 2×, with focus on either pane. The ring's contrast against `surface.window` is
/// reported per side and must reach 3:1 on dark finishes (the light floor is above). The share
/// check runs on any adapter, software ones included; contrast is checked on hardware adapters.
#[test]
fn focus_is_visible_in_greyscale() {
    let Some(pairs) = pairs_or_skip("focus") else {
        return;
    };
    let mut failures = Vec::new();
    for pair in pairs {
        if !pair.hardware {
            skip(&format!(
                "focus contrast {}: software adapter {:?}; the greyscale share check still runs, the contrast figure is checked on a hardware adapter",
                pair.tag, pair.adapter
            ));
        }
        let window = pair.token("surface.window");
        let wanted = if pair.dark {
            RING_CONTRAST
        } else {
            LIGHT_RING_FLOOR
        };
        for (shot, which) in [(0, "focus left"), (1, "focus right")] {
            for side in ring_sides(pair, shot) {
                let mut moved = 0;
                let mut contrasts = Vec::new();
                for pixels in &side.across {
                    let (on, off) = RingSide::peak(pair, shot, pixels);
                    if (luma(on) - luma(off)).abs() >= 6 {
                        moved += 1;
                    }
                    contrasts.push(
                        pixels
                            .iter()
                            .map(|&(x, y)| contrast(pair.px(shot, x, y), window))
                            .fold(1.0, f64::max),
                    );
                }
                contrasts.sort_by(f64::total_cmp);
                let median = contrasts[contrasts.len() / 2];
                let share = moved as f64 / side.across.len() as f64;
                let line = format!(
                    "{} {which} {}: {:.0}% of the side changed brightness, ring {median:.2}:1 against surface.window (wanted {wanted}:1)",
                    pair.tag,
                    side.name,
                    share * 100.0
                );
                eprintln!("{line}");
                if share < 0.8 || (pair.hardware && median < wanted) {
                    failures.push(line);
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "focus must not rely on colour:\n{}",
        failures.join("\n")
    );
}

/// The halo reaches past the pane grid, where the title bar above and the margin below are
/// painted over the cards' layer. It must carry on onto them, not stop along the grid's edge
/// (#529). The samples sit 6.5 pt from the card, beyond the 5 pt the grid keeps clear, inside
/// the halo's middle band. Runs on any adapter.
#[test]
fn the_focus_halo_is_not_cut_off_at_the_edge_of_the_pane_grid() {
    const PAST_GRID: f64 = 6.5;
    let Some(pairs) = pairs_or_skip("focus halo") else {
        return;
    };
    for pair in pairs {
        for (shot, other) in [(0, 1), (1, 0)] {
            let [x, y, w, h] = pair.card(shot, true);
            let column = ((x + w * 0.5) * pair.scale) as u32;
            for (side, at) in [("above", y - PAST_GRID), ("below", y + h + PAST_GRID)] {
                let row = (at * pair.scale) as u32;
                let (on, off) = (pair.px(shot, column, row), pair.px(other, column, row));
                let moved = on
                    .iter()
                    .zip(off)
                    .map(|(a, b)| (i32::from(*a) - i32::from(b)).abs())
                    .max()
                    .unwrap_or_default();
                assert!(
                    moved >= 3,
                    "{}: no halo {side} the focused card past the pane grid ({on:?} and {off:?})",
                    pair.tag
                );
            }
        }
    }
}
