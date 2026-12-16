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

pub(in crate::app) fn draw_bell(
    scene: &mut UiScene,
    window_width: f32,
    items: &[Value],
    selected: usize,
    pointer: Point,
    colors: ChromeColors,
) {
    let (frame, rows) = bell_layout(window_width, items.len());
    shape(scene, frame, 12.0, colors.bar, colors.border);
    label(
        scene,
        [frame[0] + 14.0, frame[1] + 8.0, frame[2] - 28.0, 22.0],
        "Needs you · every workspace",
        12.5,
        colors.text,
        true,
    );
    if items.is_empty() {
        label(
            scene,
            [frame[0] + 14.0, frame[1] + 40.0, frame[2] - 28.0, 22.0],
            "No agent is waiting or finished",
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
