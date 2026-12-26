//! How Quick Connect is drawn, from the [`Layout`](super::draw::Layout) a press is read by.

use super::super::{UiRect, UiScene};
use super::draw::*;
use super::rows::{self, Button, Dot, Tile};
use super::{App, Item, PLACEHOLDER, Row, Target, contains, items, selected};
use crate::app::appearance::{ChromeColors, Status};
use crate::app::chrome::{self, Icon};
use crate::app::environment_tag::{self, EnvTag};
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, CapSurface, Weight};
use crate::app::process_tile::TileKind;
use crate::app::tokens;

fn words(
    scene: &mut UiScene,
    rect: UiRect,
    text: impl Into<String>,
    size: f32,
    color: UiColor,
    weight: Weight,
) {
    if rect[2] <= 0.0 {
        return;
    }
    scene.text(UiText {
        rect,
        text: text.into(),
        color,
        size,
        weight: weight == Weight::Semibold,
        medium: weight == Weight::Medium,
        ..UiText::default()
    });
}

fn fill(scene: &mut UiScene, rect: UiRect, radius: f32, color: UiColor) {
    scene.shape(UiShape {
        rect,
        fill: color,
        border_width: Some(0.0),
        radii: [radius; 4],
        ..UiShape::default()
    });
}

fn line(scene: &mut UiScene, x: f32, y: f32, w: f32, colors: ChromeColors) {
    fill(scene, [x, y, w, 1.0], 0.0, tokens::line(colors.dark));
}

fn draw_field(app: &App, scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    let [x, y, w, h] = rect;
    fill(scene, rect, 12.0, tokens::field(colors.dark));
    scene.shape(UiShape {
        rect: [x - 2.0, y - 2.0, w + 4.0, h + 4.0],
        border: colors.accent,
        border_width: Some(2.0),
        radii: [14.0; 4],
        ..UiShape::default()
    });
    chrome::icon(
        scene,
        [x + 20.0, y + h * 0.5],
        Icon::Search,
        tokens::text_secondary(colors.dark),
    );
    let typed = &app.cx.quick.field;
    let empty = typed.is_empty() && app.preedit.is_empty();
    let field = UiText {
        rect: [x + 36.0, y + (h - 20.0) * 0.5, (w - 49.0).max(0.0), 20.0],
        text: format!("{typed}{}", app.preedit),
        color: colors.text,
        size: 14.0,
        caret: true,
        caret_index: Some(typed.chars().count() + app.preedit.chars().count()),
        ellipsize_start: true,
        ..UiText::default()
    };
    if empty {
        scene.caret_and_hint(field, PLACEHOLDER, tokens::text_secondary(colors.dark));
    } else {
        scene.text(field);
    }
}

/// A small filled tile with a white glyph, for the rows no program or host tile stands for.
fn plain_tile(scene: &mut UiScene, [x, y]: [f32; 2], top: UiColor, bottom: UiColor) {
    scene.shape(UiShape {
        rect: [x, y, TILE, TILE],
        fill: top,
        fill_end: Some(bottom),
        highlight: [255, 255, 255, 64],
        border_width: Some(0.0),
        radii: [7.0; 4],
        ..UiShape::default()
    });
}

fn draw_tile(scene: &mut UiScene, row: &Row, at: [f32; 2], surface: UiColor, colors: ChromeColors) {
    let centre = [at[0] + TILE * 0.5, at[1] + TILE * 0.5];
    if row.spinner {
        spinner(scene, centre, colors.accent);
        return;
    }
    let status = row.dot.map(|dot| match dot {
        Dot::Open => Status::Succeeded,
        Dot::Ended => Status::Failed,
    });
    let kind = match row.tile {
        Tile::Host => TileKind::Servers,
        Tile::Kube => TileKind::Process(Some("kubectl")),
        // The green prompt tile of a shell, from the program icons.
        Tile::Connect => TileKind::Process(Some("sh")),
        Tile::Local => {
            plain_tile(scene, at, [0x5f, 0xae, 0x83, 255], [0x36, 0x80, 0x5a, 255]);
            chrome::icon(scene, centre, Icon::Remote, tokens::ON_LENS);
            return;
        }
        Tile::Add => {
            plain_tile(scene, at, [0x5d, 0x62, 0x6d, 255], [0x44, 0x48, 0x52, 255]);
            chrome::icon(scene, centre, Icon::Add, tokens::ON_LENS);
            return;
        }
    };
    kit::glyph_tile(scene, at, TILE, kind, status, surface, colors);
}

/// An open ring, still: nothing asks for frames to turn it.
fn spinner(scene: &mut UiScene, [cx, cy]: [f32; 2], color: UiColor) {
    let at = |step: u8| {
        let angle = f32::from(step) * std::f32::consts::TAU / 24.0;
        [cx + 8.0 * angle.cos(), cy + 8.0 * angle.sin()]
    };
    for step in 3..21 {
        scene.shape(UiShape::stroke(at(step), at(step + 1), 2.0, color));
    }
}

/// The environment capsule. On the accent lens it is white, as the label's own colour would not
/// read there.
fn draw_env(
    scene: &mut UiScene,
    right: f32,
    mid: f32,
    tag: &EnvTag,
    on_lens: bool,
    colors: ChromeColors,
) -> f32 {
    let width = environment_tag::compact_width(tag);
    let left = right - width;
    if !on_lens {
        environment_tag::draw(scene, [left, mid - 10.0, width, 20.0], tag, colors);
        return width;
    }
    let white = tokens::ON_LENS;
    scene.shape(UiShape {
        rect: [left, mid - 10.0, width, 20.0],
        border: [255, 255, 255, 178],
        border_width: Some(1.0),
        radii: [10.0; 4],
        ..UiShape::default()
    });
    let lead = if tag.protected { 10.0 } else { 8.0 };
    if tag.protected {
        scene.shape(UiShape {
            rect: [left + 10.0, mid - 5.5, 6.0, 7.0],
            border: white,
            border_width: Some(1.0),
            radii: [3.0; 4],
            ..UiShape::default()
        });
        fill(scene, [left + 8.0, mid - 1.5, 10.0, 7.0], 1.5, white);
    } else {
        fill(scene, [left + 8.0, mid - 4.0, 8.0, 8.0], 4.0, white);
    }
    words(
        scene,
        [left + 14.0 + lead, mid - 10.0, width - 14.0 - lead, 20.0],
        tag.display.clone(),
        11.0,
        white,
        Weight::Medium,
    );
    width
}

fn draw_row(
    app: &App,
    scene: &mut UiScene,
    row: &Row,
    rect: UiRect,
    chosen: bool,
    buttons: &[(Target, Button, UiRect)],
    colors: ChromeColors,
) {
    let [x, y, w, _] = rect;
    let focus = app.cx.quick.focus.filter(|_| chosen);
    // With the keyboard on a button the row is marked, not lit.
    let lit = chosen && focus.is_none();
    let row_rect = [x, y, w, ROW];
    if lit {
        scene.shape(tokens::menu_lens_shape(row_rect, 10.0, colors.accent));
    } else if chosen {
        fill(scene, row_rect, 10.0, tokens::hover(colors.dark));
    }
    let surface = if lit {
        colors.accent
    } else {
        kit::surface_fill(colors)
    };
    let mid = y + ROW * 0.5;
    draw_tile(scene, row, [x + 10.0, mid - TILE * 0.5], surface, colors);
    let (title, subtitle) = if lit {
        (tokens::ON_LENS, tokens::ON_LENS_MUTED)
    } else {
        (colors.text, tokens::text_secondary(colors.dark))
    };

    let mut right = x + w - 10.0;
    let mine: Vec<_> = buttons.iter().filter(|(t, ..)| *t == row.target).collect();
    if !row.buttons_below && !mine.is_empty() {
        right = mine.iter().map(|(.., r)| r[0]).fold(right, f32::min) - 10.0;
    } else if chosen {
        let word = match (row.action, row.return_mark) {
            (Some(action), _) => Some(format!("{action} \u{23ce}")),
            (None, true) => Some("\u{23ce}".to_owned()),
            (None, false) => None,
        };
        if let Some(word) = word {
            let width = kit::text_width_w(&word, 13.0, Weight::Medium) + 2.0;
            right -= width;
            words(
                scene,
                [right, mid - 10.0, width, 20.0],
                word,
                13.0,
                title,
                Weight::Medium,
            );
            right -= 10.0;
        }
    }
    if let Some(env) = &row.env {
        right -= draw_env(scene, right, mid, env, lit, colors) + 10.0;
    }
    if let Some(badge) = row.badge.filter(|_| !chosen) {
        let width = kit::text_width(badge, 11.5) + 14.0;
        right -= width;
        fill(
            scene,
            [right, mid - 11.0, width, 22.0],
            6.0,
            tokens::tray(colors.dark),
        );
        words(
            scene,
            [right + 7.0, mid - 10.0, width - 7.0, 20.0],
            badge,
            11.5,
            tokens::text_secondary(colors.dark),
            Weight::Regular,
        );
        right -= 10.0;
    }

    let left = x + 10.0 + TILE + 10.0;
    let room = (right - left).max(0.0);
    words(
        scene,
        [left, y + 6.0, room, 19.0],
        kit::fit_end(&row.title, 13.0, Weight::Medium, room),
        13.0,
        title,
        Weight::Medium,
    );
    let second = row
        .selected_subtitle
        .as_ref()
        .filter(|_| chosen)
        .unwrap_or(&row.subtitle);
    words(
        scene,
        [left, y + 25.0, room, 17.0],
        kit::fit_end(second, 12.0, Weight::Regular, room),
        12.0,
        subtitle,
        Weight::Regular,
    );

    let pointer = app.logical_pointer();
    for (at, (_, button, rect)) in mine.iter().enumerate() {
        kit::pill_button(
            scene,
            *rect,
            button.label(),
            ButtonKind::Secondary,
            ButtonState {
                hot: contains(*rect, pointer),
                focused: focus == Some(at),
                ..ButtonState::default()
            },
            None,
            colors,
        );
    }
}

/// A link of the card's foot: an icon and words in the link colour, and a chord after them.
fn draw_link(
    app: &App,
    scene: &mut UiScene,
    rect: UiRect,
    icon: Option<Icon>,
    text: &str,
    chord: Option<&str>,
    colors: ChromeColors,
) {
    let [x, y, _, h] = rect;
    if contains(rect, app.logical_pointer()) {
        fill(scene, rect, 9.0, tokens::hover(colors.dark));
    }
    let ink = tokens::accent_ink(colors.accent, colors.dark);
    let mid = y + h * 0.5;
    match icon {
        Some(icon) => chrome::icon(scene, [x + 15.0, mid], icon, ink),
        // Four small squares: everything, arranged.
        None => {
            for (dx, dy) in [(-5.0, -5.0), (1.0, -5.0), (-5.0, 1.0), (1.0, 1.0)] {
                scene.shape(UiShape {
                    rect: [x + 15.0 + dx, mid + dy, 4.5, 4.5],
                    border: ink,
                    border_width: Some(1.2),
                    radii: [1.0; 4],
                    ..UiShape::default()
                });
            }
        }
    }
    let width = kit::text_width(text, 12.5) + 2.0;
    words(
        scene,
        [x + 29.0, mid - 10.0, width, 20.0],
        text,
        12.5,
        ink,
        Weight::Medium,
    );
    if let Some(chord) = chord {
        kit::keycap(
            scene,
            x + 29.0 + width + 4.0,
            mid,
            chord,
            CapSurface::Plain,
            colors,
        );
    }
}

fn draw_line(app: &App, scene: &mut UiScene, item: &Item, rect: UiRect, colors: ChromeColors) {
    let [x, y, w, _] = rect;
    let second = tokens::text_secondary(colors.dark);
    let caption = |scene: &mut UiScene, text: &str| {
        words(
            scene,
            [x + 10.0, y + 10.0, (w - 20.0).max(0.0), 17.0],
            text,
            12.0,
            second,
            Weight::Semibold,
        );
    };
    match item {
        Item::Caption(title) => caption(scene, title),
        Item::ConfigCaption(path) => {
            caption(scene, rows::FROM_CONFIG);
            let taken = kit::text_width(rows::FROM_CONFIG, 12.0) + 40.0;
            scene.text(UiText {
                rect: [x + taken, y + 10.0, (w - taken - 10.0).max(0.0), 17.0],
                text: path.clone(),
                color: second,
                size: 12.0,
                mono: true,
                align_right: true,
                ellipsize_start: true,
                ..UiText::default()
            });
        }
        Item::Rule => line(scene, x + 4.0, y + 6.0, w - 8.0, colors),
        Item::ReadAs(chips) => {
            words(
                scene,
                [x + 10.0, y + 7.0, 60.0, 18.0],
                READ_AS,
                12.0,
                second,
                Weight::Regular,
            );
            let mut left = x + 16.0 + kit::text_width(READ_AS, 12.0);
            for chip in chips {
                let width = kit::text_width(chip, 11.5) + 14.0;
                if left + width > x + w - 6.0 {
                    break;
                }
                fill(
                    scene,
                    [left, y + 5.0, width, 22.0],
                    6.0,
                    tokens::field(colors.dark),
                );
                words(
                    scene,
                    [left + 7.0, y + 6.0, width - 7.0, 20.0],
                    chip.clone(),
                    11.5,
                    second,
                    Weight::Regular,
                );
                left += width + 6.0;
            }
        }
        Item::Message(text) => words(
            scene,
            [x + 10.0, y + 7.0, (w - 20.0).max(0.0), 18.0],
            kit::fit_end(text, 12.0, Weight::Regular, w - 20.0),
            12.0,
            second,
            Weight::Regular,
        ),
        Item::Reading => words(
            scene,
            [x + 10.0, y + 15.0, (w - 20.0).max(0.0), 18.0],
            rows::READING,
            12.0,
            second,
            Weight::Regular,
        ),
        Item::Note => {
            fill(
                scene,
                [x + 2.0, y + 4.0, w - 4.0, NOTE - 8.0],
                12.0,
                tokens::tray(colors.dark),
            );
            words(
                scene,
                [x + 12.0, y + 14.0, (w - 24.0).max(0.0), 18.0],
                kit::fit_end(rows::NOTE, 13.0, Weight::Regular, w - 24.0),
                13.0,
                colors.text,
                Weight::Regular,
            );
            let width = kit::button_width(rows::SAVE_THESE, None, false);
            button(
                app,
                scene,
                [x + 12.0, y + 42.0, width, kit::BUTTON_HEIGHT],
                rows::SAVE_THESE,
                colors,
            );
        }
        Item::Empty => {
            words(
                scene,
                [x + 10.0, y + 12.0, (w - 20.0).max(0.0), 20.0],
                HEADING,
                15.0,
                colors.text,
                Weight::Semibold,
            );
            let before = kit::text_width(EXAMPLE_BEFORE, 13.0);
            // The terminal face's advance, about 0.6 of its size.
            let mono = EXAMPLE.len() as f32 * 13.0 * 0.6;
            words(
                scene,
                [x + 10.0, y + 40.0, before, 19.0],
                EXAMPLE_BEFORE,
                13.0,
                second,
                Weight::Regular,
            );
            scene.text(UiText {
                rect: [x + 10.0 + before, y + 40.0, mono + 4.0, 19.0],
                text: EXAMPLE.into(),
                color: colors.text,
                size: 13.0,
                mono: true,
                ..UiText::default()
            });
            words(
                scene,
                [
                    x + 10.0 + before + mono + 2.0,
                    y + 40.0,
                    kit::text_width(EXAMPLE_AFTER, 13.0) + 2.0,
                    19.0,
                ],
                EXAMPLE_AFTER,
                13.0,
                second,
                Weight::Regular,
            );
            words(
                scene,
                [x + 10.0, y + 60.0, (w - 20.0).max(0.0), 19.0],
                COME_BACK,
                13.0,
                second,
                Weight::Regular,
            );
            let [new, choose] = empty_buttons(rect);
            button(app, scene, new, NEW_HOST, colors);
            button(app, scene, choose, CHOOSE, colors);
        }
        Item::Row(_) => {}
    }
}

fn button(app: &App, scene: &mut UiScene, rect: UiRect, label: &str, colors: ChromeColors) {
    kit::pill_button(
        scene,
        rect,
        label,
        ButtonKind::Secondary,
        ButtonState {
            hot: contains(rect, app.logical_pointer()),
            ..ButtonState::default()
        },
        None,
        colors,
    );
}

pub(in super::super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    scene.start_overlay();
    scene.shape(UiShape {
        rect: [0.0, 0.0, width, height],
        fill: tokens::scrim(colors.dark),
        ..UiShape::default()
    });
    scene.start_popover();
    let list = items(app);
    let layout = layout(app, &list);
    let [x, y, w, h] = layout.card;
    kit::popover_surface(scene, [x, y, w, h], kit::Radius::Popover, colors);
    draw_field(app, scene, layout.field, colors);
    if let (Some(rect), Some(error)) = (layout.error, &app.cx.quick.error) {
        words(
            scene,
            [rect[0], rect[1] + 2.0, rect[2], 18.0],
            kit::fit_end(error, 12.0, Weight::Regular, rect[2]),
            12.0,
            colors.danger,
            Weight::Regular,
        );
    }
    let chosen = selected(app, &list).map(|(line, _)| line);
    for (i, rect) in &layout.lines {
        match &list[*i] {
            Item::Row(row) => draw_row(
                app,
                scene,
                row,
                *rect,
                chosen == Some(*i),
                &layout.buttons,
                colors,
            ),
            item => draw_line(app, scene, item, *rect, colors),
        }
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        layout.first,
        layout.lines.len(),
        layout.total,
        kit::surface_fill(colors),
        colors,
    );
    if let Some(rule) = layout.rule {
        line(scene, x + 12.0, rule + 6.0, w - 24.0, colors);
    }
    for (rect, hit) in &layout.hits {
        match hit {
            Hit::NewHost if layout.rule.is_some_and(|rule| rect[1] > rule) => {
                draw_link(app, scene, *rect, Some(Icon::Add), NEW_HOST, None, colors)
            }
            Hit::Manage => draw_link(
                app,
                scene,
                *rect,
                None,
                MANAGE,
                Some(&manage_chord()),
                colors,
            ),
            _ => {}
        }
    }
    if let Some(foot) = layout.foot {
        line(scene, x, foot, w, colors);
    }
    let second = tokens::text_secondary(colors.dark);
    for hint in &layout.hints {
        let [left, top] = hint.at;
        let mid = top + HINT_LINE * 0.5;
        let cap = kit::keycap(scene, left, mid, &hint.cap, CapSurface::Plain, colors);
        let width = kit::text_width(hint.word, 12.0) + 2.0;
        words(
            scene,
            [left + cap + 5.0, mid - 9.0, width, 18.0],
            hint.word,
            12.0,
            second,
            Weight::Regular,
        );
    }
}
