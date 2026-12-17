//! The bell: a dropdown of agents that need the person or just finished.

use super::*;

const BELL_ROW: f32 = 46.0;
pub(super) const BELL_MAX_ROWS: usize = 8;

/// The dropdown under the bell: its frame and one rect per listed agent.
pub(in crate::app) fn bell_layout(window_width: f32, count: usize) -> (Rect, Vec<Rect>) {
    let w = 340.0_f32.min((window_width - 16.0).max(0.0));
    let rows = count.min(BELL_MAX_ROWS);
    let h = 44.0 + rows.max(1) as f32 * BELL_ROW + 6.0;
    let x = (window_width - w - 8.0).max(0.0);
    let y = 46.0;
    let rects = (0..rows)
        .map(|i| {
            [
                x + 8.0,
                y + 38.0 + i as f32 * BELL_ROW,
                w - 16.0,
                BELL_ROW - 2.0,
            ]
        })
        .collect();
    ([x, y, w, h], rects)
}

/// The centre's header. The number is the badge's own (`App::attention_count`), passed in: the
/// rows read are one page of requests, so counting them here could disagree with the badge.
pub(in crate::app) fn bell_title(needs_you: usize) -> String {
    format!("Needs you · {needs_you}")
}

pub(in crate::app) fn draw_bell(
    scene: &mut UiScene,
    window_width: f32,
    items: &[Value],
    needs_you: usize,
    selected: usize,
    pointer: Point,
    colors: ChromeColors,
) {
    let (frame, rows) = bell_layout(window_width, items.len());
    shape(scene, frame, 12.0, colors.bar, colors.border);
    label(
        scene,
        [frame[0] + 14.0, frame[1] + 8.0, frame[2] - 28.0, 22.0],
        &bell_title(needs_you),
        12.5,
        colors.text,
        true,
    );
    if items.is_empty() {
        label(
            scene,
            [frame[0] + 14.0, frame[1] + 40.0, frame[2] - 28.0, 22.0],
            "Nothing needs you",
            12.0,
            colors.muted,
            false,
        );
        return;
    }
    for (i, (r, item)) in rows.iter().zip(items).enumerate() {
        if i == selected || contains(*r, pointer) {
            shape(
                scene,
                *r,
                8.0,
                colors.surface,
                if i == selected { colors.accent } else { NONE },
            );
        }
        if let Some(kind) = item["type"].as_str() {
            let (dot, title, tail) = if kind == "request" {
                let aside = item["aside"] == true;
                (
                    state_color("blocked", colors),
                    format!(
                        "{} · {}",
                        item["kind"].as_str().unwrap_or("Request"),
                        if aside {
                            "set aside, open to answer"
                        } else {
                            "waiting"
                        }
                    ),
                    item["age_secs"].as_u64().map_or(String::new(), age_text),
                )
            } else {
                let error = item["error"] == true;
                (
                    state_color(if error { "failed" } else { "done" }, colors),
                    if error {
                        "Problem · click to clear"
                    } else {
                        "Notice · click to clear"
                    }
                    .to_owned(),
                    item["age_secs"].as_u64().map_or(String::new(), age_text),
                )
            };
            shape(scene, [r[0] + 8.0, r[1] + 11.0, 7.0, 7.0], 3.5, dot, NONE);
            label(
                scene,
                [r[0] + 22.0, r[1] + 3.0, r[2] - 100.0, 18.0],
                &title,
                12.5,
                colors.text,
                true,
            );
            label(
                scene,
                [r[0] + 22.0, r[1] + 22.0, r[2] - 30.0, 16.0],
                &plain(item["headline"].as_str().unwrap_or(""), 120),
                11.0,
                colors.muted,
                false,
            );
            label(
                scene,
                [r[0] + r[2] - 70.0, r[1] + 3.0, 62.0, 18.0],
                &tail,
                10.5,
                colors.muted,
                false,
            );
            continue;
        }
        let state = item["state"].as_str().unwrap_or("unknown");
        let source = item["source"].as_str().unwrap_or("unknown");
        shape(
            scene,
            [r[0] + 8.0, r[1] + 11.0, 7.0, 7.0],
            3.5,
            state_color(state, colors),
            NONE,
        );
        label(
            scene,
            [r[0] + 22.0, r[1] + 3.0, r[2] - 100.0, 18.0],
            &plain(item["agent"].as_str().unwrap_or("agent"), 48),
            12.5,
            colors.text,
            true,
        );
        label(
            scene,
            [r[0] + 22.0, r[1] + 22.0, r[2] - 30.0, 16.0],
            &format!(
                "{} · {}",
                match Wait::parse(&item["wait"]).filter(|_| state == "blocked") {
                    Some(wait) => wait.headline(),
                    None => state_text(state).to_owned(),
                },
                evidence_text(source).to_lowercase()
            ),
            11.0,
            state_color(state, colors),
            false,
        );
        let age = item["state_secs"].as_u64().map_or(String::new(), age_text);
        label(
            scene,
            [r[0] + r[2] - 70.0, r[1] + 3.0, 62.0, 18.0],
            &age,
            10.5,
            colors.muted,
            false,
        );
    }
}

pub(super) fn age_text(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

/// Pop-up notices: errors that stay until dismissed, and (for `all`) short confirmations. Rows
/// are escaped ASCII laid out to fit; the technical detail is behind the Details button.
pub(in crate::app) fn draw_popups(
    scene: &mut UiScene,
    popups: &[crate::app::notices::Popup],
    colors: ChromeColors,
) {
    for p in popups {
        let edge = state_color(if p.error { "failed" } else { "done" }, colors);
        shape(scene, p.rect, 10.0, colors.surface, colors.border);
        shape(
            scene,
            [p.rect[0], p.rect[1] + 6.0, 3.0, p.rect[3] - 12.0],
            1.5,
            edge,
            NONE,
        );
        let mut y = p.rect[1] + 10.0;
        for row in &p.rows {
            label(
                scene,
                [p.rect[0] + 16.0, y, p.rect[2] - 32.0, 18.0],
                row,
                12.5,
                colors.text,
                true,
            );
            y += 18.0;
        }
        for row in &p.detail_rows {
            label(
                scene,
                [p.rect[0] + 16.0, y, p.rect[2] - 32.0, 16.0],
                row,
                11.0,
                colors.muted,
                false,
            );
            y += 16.0;
        }
        for (rect, text) in [(Some(p.dismiss), "Dismiss"), (p.details, "Details")] {
            if let Some(r) = rect {
                shape(scene, r, 7.0, colors.bar, colors.border);
                label(
                    scene,
                    [r[0] + 10.0, r[1], r[2] - 20.0, r[3]],
                    text,
                    12.0,
                    colors.text,
                    false,
                );
            }
        }
    }
}
