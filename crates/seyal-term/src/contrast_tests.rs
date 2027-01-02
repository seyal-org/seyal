//! Token contrast: every text-on-fill pair the chrome uses reads at 4.5:1 (WCAG AA for text under
//! 18 pt) in both finishes and in the optional palettes.

use super::*;
use crate::app::tokens::{self, composite, ink_contrast};

const MIN: f32 = 4.5;

/// Every default palette: Porcelain, Sand, Graphite, Aurora.
fn palettes() -> Vec<(&'static str, ChromeColors)> {
    [
        ("porcelain", false, false, false),
        ("sand", false, true, false),
        ("graphite", true, false, false),
        ("aurora", true, false, true),
    ]
    .into_iter()
    .map(|(name, dark, sand, aurora)| {
        let appearance = Appearance {
            mode: if dark { Mode::Dark } else { Mode::Light },
            sand,
            aurora,
            ..Appearance::default()
        };
        (name, appearance.colors(dark, false))
    })
    .collect()
}

fn surfaces(c: ChromeColors) -> [UiColor; 5] {
    [
        c.canvas,
        c.sidebar,
        c.surface,
        c.pane_header,
        tokens::popover_fill(c.dark),
    ]
}

fn check(what: &str, ink: UiColor, bg: UiColor) {
    let got = ink_contrast(ink, bg);
    assert!(got >= MIN, "{what}: {got:.2} ({ink:?} on {bg:?})");
}

const ALL: [Status; 8] = [
    Status::Working,
    Status::AwaitingInput,
    Status::Running,
    Status::Succeeded,
    Status::Failed,
    Status::Idle,
    Status::Background(None),
    Status::Approval,
];

#[test]
fn status_chip_words_read_on_their_tint_over_every_surface() {
    for (name, c) in palettes() {
        for status in ALL {
            let ink = c.status_ink(status);
            for surface in surfaces(c) {
                let tint = chip_tint_over(surface, c.status_color(status), c.dark);
                check(&format!("{name} {status:?} chip"), ink, tint);
            }
        }
    }
}

#[test]
fn the_default_status_inks_need_no_nudge() {
    for (dark, inks) in [(false, STATUS_INK_LIGHT), (true, STATUS_DARK)] {
        let c = Appearance::default().colors(dark, false);
        for status in [
            Status::Working,
            Status::AwaitingInput,
            Status::Running,
            Status::Failed,
        ] {
            let at = ChromeColors::status_index(status);
            assert_eq!(c.status_ink(status), color(inks[at]), "{dark} {status:?}");
        }
    }
}

#[test]
fn one_status_has_one_dot_colour_per_finish_on_every_surface() {
    let light = Appearance::default().colors(false, false);
    let dark = Appearance::default().colors(true, false);
    assert_eq!(dark.status_color(Status::Working), color(STATUS_DARK[0]));
    assert_eq!(light.status_color(Status::Working), color(STATUS_LIGHT[0]));
    // A person's colour wins on both finishes.
    let custom = Appearance {
        statuses: [Some(color(0x123456)), None, None, None, None],
        ..Appearance::default()
    };
    for os_dark in [false, true] {
        assert_eq!(
            custom.colors(os_dark, false).status_color(Status::Working),
            color(0x123456)
        );
    }
}

#[test]
fn white_text_on_every_filled_surface_reads() {
    for (name, c) in palettes() {
        for (what, base) in [("accent", c.accent), ("destructive", c.danger_fill)] {
            let (top, bottom) = tokens::on_fill(base);
            for fill in [top, bottom] {
                check(&format!("{name} {what} white"), tokens::ON_LENS, fill);
                check(
                    &format!("{name} {what} subtitle"),
                    tokens::ON_LENS_MUTED,
                    fill,
                );
                check(
                    &format!("{name} {what} keycap"),
                    tokens::ON_LENS,
                    composite(tokens::ON_ACCENT_CAP, fill),
                );
            }
        }
    }
    // The defaults stay close to the approved blue: no lighter than #3a6df0 behind white text.
    for dark in [false, true] {
        let c = Appearance::default().colors(dark, false);
        let top = tokens::on_fill(c.accent).0;
        assert!(top[0] <= 0x3a && top[2] >= 0xe8, "{top:?}");
    }
}

#[test]
fn needs_you_count_ink_reads_on_its_fill() {
    for (name, c) in palettes() {
        let fill = c.status_color(Status::AwaitingInput);
        check(&format!("{name} pip"), tokens::ink_on(fill), fill);
    }
}

#[test]
fn accent_and_danger_text_read_on_menus_and_dialogs() {
    for (name, c) in palettes() {
        let ink = tokens::accent_ink(c.accent, c.dark);
        let pop = tokens::popover_fill(c.dark);
        // A menu, the dialog's choice card (the field wash over it) and the sidebar's canvas.
        let menus: [UiColor; 3] = [
            pop,
            composite(tokens::field(c.dark), pop),
            if c.dark {
                [0x33, 0x34, 0x37, 255]
            } else {
                [0xf1, 0xf1, 0xf4, 255]
            },
        ];
        for bg in menus {
            check(&format!("{name} accent text"), ink, bg);
            check(&format!("{name} danger text"), c.danger, bg);
        }
    }
}

#[test]
fn secondary_text_reads_on_every_surface_tray_and_selected_row() {
    for dark in [false, true] {
        let c = Appearance::default().colors(dark, false);
        let t2 = tokens::text_secondary(dark);
        for surface in surfaces(c) {
            check(&format!("{dark} secondary"), t2, surface);
            // The sidebar's selected row sits on the raised fill.
            check(
                &format!("{dark} secondary on tray"),
                tokens::text_on_tray(dark),
                composite(tokens::tray(dark), surface),
            );
        }
        check("secondary on raised", t2, tokens::raised(dark).0);
        // The selected sidebar row draws the information text (counts, nested process names,
        // "N more") in secondary on the raised fill; the raised gradient's far end counts too.
        if let Some(end) = tokens::raised(dark).1 {
            check("secondary on raised end", t2, end);
        }
        // The quit table and the inbox tint a needs-you row.
        let pop = tokens::popover_fill(dark);
        let field = composite(tokens::field(dark), pop);
        let mut tint = c.status_color(Status::AwaitingInput);
        tint[3] = tokens::NEEDS_ROW_ALPHA;
        check("secondary on needs-you row", t2, composite(tint, field));
        check(
            "secondary on needs-you inbox row",
            t2,
            composite(tint, c.surface),
        );
        check("sidebar muted", c.sidebar_muted, c.sidebar);
    }
}

#[test]
fn information_text_uses_secondary_and_tertiary_is_left_to_hints() {
    use crate::app::gpu::UiScene;
    use crate::app::kit::{self, RowSpec, RowState};
    for dark in [false, true] {
        let c = Appearance::default().colors(dark, false);
        let mut scene = UiScene::default();
        let spec = RowSpec {
            subtitle: Some("sub"),
            hint: Some("hint"),
            ..RowSpec::new("title")
        };
        let ink = kit::menu_row(
            &mut scene,
            [0.0, 0.0, 300.0, 40.0],
            &spec,
            RowState::Normal,
            c,
        );
        assert_eq!(ink.subtitle, tokens::text_secondary(dark), "row subtitles");
        assert_eq!(
            ink.hint,
            tokens::text_tertiary(dark),
            "a repeated chord hint"
        );
        // Everything a normal row prints for information reads at 4.5:1.
        check("row subtitle", ink.subtitle, tokens::popover_fill(dark));
    }
}

/// Porcelain and Graphite match `docs/design/design-system.md` §2. The table is copied here, not
/// read from the file, so Term does not depend on the docs tree; a change to either side must
/// change both, which review checks.
#[test]
fn porcelain_and_graphite_match_the_design_system_table() {
    // token: (Porcelain, Graphite), as written in §2.
    const TABLE: [(&str, u32, u32); 7] = [
        ("surface.window", 0xf1f1f4, 0x17181b),
        ("surface.card", 0xffffff, 0x1d1e22),
        ("text.primary", 0x1c1c1f, 0xececf0),
        ("text.secondary", 0x4e4e56, 0xc8c9d0),
        ("text.tertiary", 0x606068, 0xaeafb7),
        ("accent", 0x2f6bff, 0x4b82ff),
        ("danger.fill", 0xc8392f, 0xc8392f),
    ];
    const STATUS: [[u32; 5]; 2] = [
        [0x3662e3, 0xe08a1e, 0x2fa14a, 0xd9453b, 0x97a2b6],
        [0x82a6ff, 0xffb246, 0x5fd07a, 0xff857a, 0xa8b1c4],
    ];
    const STATUS_INK_PORCELAIN: [u32; 5] = [0x2a4fc4, 0x85500a, 0x1d6b2f, 0xa82019, 0x566073];
    // §2's raised fill: Porcelain white, Graphite a gradient from #34353b to #2b2c31.
    assert_eq!(tokens::raised(false).0, color(0xffffff));
    assert_eq!(
        (tokens::raised(true).0, tokens::raised(true).1),
        (color(0x34353b), Some(color(0x2b2c31)))
    );
    let order = [
        Status::Working,
        Status::AwaitingInput,
        Status::Running,
        Status::Failed,
        Status::Idle,
    ];
    for (index, dark) in [false, true].into_iter().enumerate() {
        let c = Appearance::default().colors(dark, false);
        let actual = [
            c.canvas,
            c.surface,
            c.text,
            tokens::text_secondary(dark),
            tokens::text_tertiary(dark),
            c.accent,
            c.danger_fill,
        ];
        for ((name, light, darker), got) in TABLE.iter().zip(actual) {
            let want = color(if dark { *darker } else { *light });
            assert_eq!(got, want, "{name} (dark={dark})");
        }
        // The pane card's edge is the palette border, not a §2 token (§2's `line` is an alpha
        // hairline for menus and dividers); pinned here so a change to it is deliberate.
        let border = color(if dark { 0x2c2d32 } else { 0xe3e3e8 });
        assert_eq!(c.border, border, "card edge (dark={dark})");
        // The sidebar shares the window surface.
        assert_eq!(c.sidebar, c.canvas, "sidebar (dark={dark})");
        for (i, status) in order.into_iter().enumerate() {
            assert_eq!(
                c.status_color(status),
                color(STATUS[index][i]),
                "{status:?}"
            );
            let ink = if dark {
                STATUS[1][i]
            } else {
                STATUS_INK_PORCELAIN[i]
            };
            assert_eq!(c.status_ink(status), color(ink), "ink {status:?}");
        }
    }
}

// ---------------------------------------------------------------- B4.2: the faint greys and the ring

#[test]
fn tertiary_text_reads_everywhere_secondary_does_and_stays_the_fainter_of_the_two() {
    for dark in [false, true] {
        let c = Appearance::default().colors(dark, false);
        let t3 = tokens::text_tertiary(dark);
        let t2 = tokens::text_secondary(dark);
        let pop = tokens::popover_fill(dark);
        let mut grounds: Vec<UiColor> = surfaces(c).to_vec();
        grounds.push(composite(tokens::field(dark), pop));
        grounds.push(composite(tokens::tray(dark), pop));
        grounds.push(composite(tokens::tray(dark), c.canvas));
        grounds.push(tokens::raised(dark).0);
        grounds.extend(tokens::raised(dark).1);
        let mut tint = c.status_color(Status::AwaitingInput);
        tint[3] = tokens::NEEDS_ROW_ALPHA;
        grounds.push(composite(tint, composite(tokens::field(dark), pop)));
        for bg in grounds {
            check(&format!("{dark} tertiary"), t3, bg);
            assert!(
                ink_contrast(t2, bg) > ink_contrast(t3, bg),
                "{dark}: secondary is not stronger than tertiary on {bg:?}"
            );
        }
    }
}

#[test]
fn the_focus_ring_reads_at_three_to_one_on_every_surface_in_every_palette() {
    for (name, c) in palettes() {
        for (what, bg) in [
            ("canvas", c.canvas),
            ("card", c.surface),
            ("header", c.pane_header),
            ("menu", tokens::popover_fill(c.dark)),
        ] {
            let got = ink_contrast(c.accent, bg);
            assert!(got >= 3.0, "{name} focus ring on {what}: {got:.2}");
        }
    }
}

// ---------------------------------------------------------------- B4.1: the type scale

#[test]
fn the_type_scale_floors_informative_text_at_12_and_names_at_13() {
    assert_eq!(tokens::INFO_MIN, 12.0);
    assert_eq!(tokens::NAME_SIZE, 13.0);
    for set in [6.0, 8.0, 10.0, 11.0, 12.0, 14.0, 20.0, 32.0] {
        let metrics = Metrics {
            text_size: set,
            ..Metrics::default()
        };
        assert!(metrics.info_size() >= 12.0, "info at {set}");
        assert!(metrics.name_size() >= 13.0, "name at {set}");
        assert!(metrics.name_size() >= metrics.info_size());
        // A larger setting is followed, a smaller one never goes under the floor.
        assert!(metrics.info_size() >= set);
    }
    assert_eq!(Metrics::default().info_size(), 12.0);
    assert_eq!(Metrics::default().name_size(), 13.0);
}

#[test]
fn only_marks_are_drawn_under_the_floor() {
    assert!(!tokens::below_type_scale("Tabs", 12.0, false));
    assert!(tokens::below_type_scale("Tabs", 11.5, false));
    assert!(tokens::below_type_scale("A long detail line", 10.5, false));
    // A count badge, a one-letter tile and a glyph of a process are marks.
    assert!(!tokens::below_type_scale("12", 10.5, false));
    assert!(!tokens::below_type_scale("G", 7.5, false));
    assert!(!tokens::below_type_scale("\u{e000}", 8.0, true));
}

/// Every text drawn by a test is checked in `UiScene::text` (see `ui_gpu.rs`), so the screens the
/// window tests draw cannot go below the floor. This scan covers the code those tests do not
/// reach: a size written as a number next to the call that measures or draws text.
#[test]
fn no_source_line_sets_a_text_size_under_the_floor() {
    // Files whose small sizes are marks (count badges, hold-for-shortcuts badges, key hints).
    const MARKS: [&str; 7] = [
        "kit.rs",
        "app/hints.rs",
        "connections_forwards.rs",
        "panels/right.rs",
        "panels/review_view_draw.rs",
        "panels/right/review_draw.rs",
        "chrome/toolbar.rs",
    ];
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut found = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let name = rel.rsplit('/').next().unwrap();
        if name.contains("test") || rel.contains("tests/") || rel.starts_with("gpu/") {
            continue;
        }
        if MARKS.contains(&rel.as_str()) || rel.starts_with("process_") || rel == "workspaces.rs" {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let line = line.split("//").next().unwrap();
            let sized = line.contains("size:")
                || line.contains("SIZE: f32")
                || line.contains("text_width")
                || line.contains("wrap_lines(")
                || line.contains("fit_end(");
            if !sized {
                continue;
            }
            // A size is an argument or a value (`, 11.5,` `size: 11.5` `= 11.5;`), never the
            // number added to or taken from a width.
            let bytes = line.as_bytes();
            for (at, word) in line
                .match_indices(|c: char| c.is_ascii_digit())
                .filter(|(i, _)| {
                    *i == 0 || !(bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.')
                })
                .map(|(i, _)| {
                    (
                        i,
                        line[i..]
                            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
                            .next()
                            .unwrap(),
                    )
                })
            {
                let before = line[..at].trim_end().chars().last();
                let after = line[at + word.len()..].trim_start().chars().next();
                let number = matches!(before, Some(',' | ':' | '=' | '('))
                    && matches!(after, Some(',' | ')' | ';') | None);
                if number
                    && word.contains('.')
                    && word.parse::<f32>().is_ok_and(|v| (9.0..12.0).contains(&v))
                {
                    found.push(format!("{rel}:{}: {}", n + 1, line.trim()));
                }
            }
        }
    }
    assert!(found.is_empty(), "sizes under 12 pt:\n{}", found.join("\n"));
}

/// The grey at the right of a list row (its hint: a chord, a count, a place) reads at 4.5:1 on the
/// popover in every palette and finish, as do the row's own second line and the empty-state text.
#[test]
fn the_text_at_the_right_of_a_list_row_reads_on_the_popover_in_every_palette() {
    use crate::app::gpu::UiScene;
    use crate::app::kit::{self, RowSpec, RowState};
    for (name, c) in palettes() {
        let mut scene = UiScene::default();
        let spec = RowSpec {
            subtitle: Some("sub"),
            hint: Some("hint"),
            ..RowSpec::new("title")
        };
        let ink = kit::menu_row(&mut scene, [0.0, 0.0, 300.0, 40.0], &spec, RowState::Normal, c);
        let fill = tokens::popover_fill(c.dark);
        check(&format!("{name} hint"), ink.hint, fill);
        check(&format!("{name} subtitle"), ink.subtitle, fill);
        check(&format!("{name} muted"), c.muted, fill);
    }
}
