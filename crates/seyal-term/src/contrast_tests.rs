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
