//! A pane's environment label (CONN-004, #449): Core resolves it (`panel.state` rows carry
//! `environment: {name, display, color, protected}`); the client only draws it. The label's
//! colour marks it, its words say it, and a protected target adds a lock and the word
//! "Protected", so colour is never the only signal. Text keeps the chrome's own text colour, so a
//! user-chosen label colour cannot make the words unreadable.

use serde_json::Value;

use super::appearance::{ChromeColors, hex_color};
use super::chrome;
use super::gpu::{UiColor, UiRect, UiScene};
use super::kit;
use super::tokens;

/// The word a protected target adds after its label.
pub(super) const PROTECTED: &str = "Protected";

const SIZE: f32 = 11.0;
const PAD: f32 = 8.0;
const SWATCH: f32 = 8.0;
const LOCK: f32 = 10.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct EnvTag {
    pub name: String,
    pub display: String,
    pub color: Option<UiColor>,
    pub protected: bool,
}

/// A `panel.state` row's `environment`, bounded like the rest of the row.
pub(super) fn parse(v: &Value) -> Option<EnvTag> {
    // Cleaned, not refused: a label that protects must not vanish for how it is spelled.
    let name = crate::app::panels::plain(v["name"].as_str()?, 64);
    if name.is_empty() {
        return None;
    }
    let display = v["display"]
        .as_str()
        .map(|d| crate::app::panels::plain(d, 64))
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| name.clone());
    Some(EnvTag {
        name,
        display,
        color: v["color"].as_str().and_then(hex_color),
        protected: v["protected"] == true,
    })
}

/// What a Kubernetes pane whose place Core cannot name wears: protected until it is known.
pub(super) fn unknown_place() -> EnvTag {
    EnvTag {
        name: "unknown".into(),
        display: "unknown".into(),
        color: None,
        protected: true,
    }
}

impl EnvTag {
    /// What a screen reader and the pane description say: "staging" or "prod, protected".
    pub(super) fn words(&self) -> String {
        if self.protected {
            format!("{}, protected", self.display)
        } else {
            self.display.clone()
        }
    }

    /// The badge's full width in points.
    pub(super) fn width(&self) -> f32 {
        let lead = if self.protected { LOCK } else { SWATCH };
        let mut w = PAD + lead + 6.0 + kit::text_width(&self.display, SIZE) + PAD;
        if self.protected {
            w += 6.0 + kit::text_width(&format!("\u{b7} {PROTECTED}"), SIZE);
        }
        w
    }
}

/// The badge without the "Protected" word: what a sidebar tab row has room for.
pub(super) fn compact_width(tag: &EnvTag) -> f32 {
    let lead = if tag.protected { LOCK } else { SWATCH };
    PAD + lead + 6.0 + kit::text_width(&tag.display, SIZE) + PAD
}

/// A pane's spoken description: the program, then how its identity was inferred, then its
/// environment label.
pub(super) fn describe(
    process: Option<String>,
    row: Option<&super::panels::PaneRow>,
) -> Option<String> {
    let process = match (process, row.and_then(|row| row.inference_note())) {
        (Some(process), Some(note)) => Some(format!("{process}. {note}")),
        (None, note) => note,
        (process, None) => process,
    };
    let Some(tag) = row.and_then(|row| row.environment.as_ref()) else {
        return process;
    };
    Some(match process {
        Some(process) => format!("{process}. Environment: {}", tag.words()),
        None => format!("Environment: {}", tag.words()),
    })
}

/// A small padlock in `color`: a shackle ring over a solid body.
fn lock(scene: &mut UiScene, [x, y]: [f32; 2], color: UiColor) {
    chrome::shape(scene, [x + 2.0, y, 6.0, 7.0], 3.0, [0; 4], color);
    chrome::shape(scene, [x, y + 4.0, LOCK, 7.0], 1.5, color, [0; 4]);
}

/// A protected tab's smallest possible badge. It stays visible even after its name yields
/// its space; unprotected labels have no lock and may disappear at this width.
pub(super) fn draw_tab_lock(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    tag: &EnvTag,
    colors: ChromeColors,
) {
    if tag.protected {
        lock(scene, [x, y - 5.5], tag.color.unwrap_or(colors.accent));
    }
}

/// Draws the badge at the start of `rect`; returns the width used (0 when it does not fit).
/// When short of room the "Protected" word goes first; the lock stays.
pub(super) fn draw(scene: &mut UiScene, rect: UiRect, tag: &EnvTag, colors: ChromeColors) -> f32 {
    let [x, y, w, h] = rect;
    let height = 20.0_f32.min(h);
    let accent = tag.color.unwrap_or(colors.accent);
    let lead = if tag.protected { LOCK } else { SWATCH };
    let name_w = kit::text_width(&tag.display, SIZE);
    let full = tag.width();
    let (used, word) = if full <= w {
        (full, tag.protected)
    } else {
        ((PAD + lead + 6.0 + name_w + PAD).min(w), false)
    };
    if used < 36.0 {
        return 0.0;
    }
    let top = y + (h - height) * 0.5;
    let mut border = accent;
    border[3] = 200;
    chrome::shape(
        scene,
        [x, top, used, height],
        height * 0.5,
        tokens::tray(colors.dark),
        border,
    );
    let mid = top + height * 0.5;
    if tag.protected {
        lock(scene, [x + PAD, mid - 5.5], accent);
    } else {
        chrome::shape(
            scene,
            [x + PAD, mid - SWATCH * 0.5, SWATCH, SWATCH],
            SWATCH * 0.5,
            accent,
            [0; 4],
        );
    }
    let text_x = x + PAD + lead + 6.0;
    let name_room = (used - (text_x - x) - PAD).max(0.0);
    let name = if word { name_w } else { name_room };
    chrome::label(
        scene,
        [text_x, top, name, height],
        &tag.display,
        SIZE,
        colors.text,
        false,
    );
    if word {
        chrome::label(
            scene,
            [
                text_x + name + 6.0,
                top,
                used - name - (text_x - x) - PAD,
                height,
            ],
            &format!("\u{b7} {PROTECTED}"),
            SIZE,
            colors.text,
            false,
        );
    }
    used
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_row_label_is_bounded_and_says_protected_in_words() {
        let tag = parse(
            &json!({"name": "prod", "display": "prod", "color": "#C8463D",
            "protected": true}),
        )
        .unwrap();
        assert_eq!(tag.words(), "prod, protected");
        assert_eq!(tag.color, Some([0xC8, 0x46, 0x3D, 255]));
        let plain = parse(&json!({"name": "dev", "color": "nope"})).unwrap();
        assert_eq!(
            (plain.display.as_str(), plain.color, plain.words()),
            ("dev", None, "dev".into())
        );
        assert!(parse(&json!({"name": ""})).is_none());
        assert!(parse(&Value::Null).is_none());
        assert!(tag.width() > plain.width(), "the protected word takes room");
    }
}
