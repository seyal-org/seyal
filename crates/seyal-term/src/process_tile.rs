//! Process tiles (`docs/design/design-system.md` §4): a rounded square that says what runs in a
//! tab or pane. The glyph and the colour come from the process-icon manifest (`process_manifest`),
//! which the user can extend; a program the manifest does not name, and every shell, gets the
//! shell-prompt glyph. The status dot sits on the corner, ringed in the surface the tile is on.

use super::appearance::Status;
use super::chrome::{ChromeColors, shape};
use super::gpu::{UiColor, UiScene, UiShape};

/// The program's bare name: no directory, no login-shell dash, no extension, lower case.
pub(crate) fn program_name(process: &str) -> String {
    let base = process
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(process)
        .trim()
        .trim_start_matches('-');
    let base = base.rsplit_once('.').map_or(base, |(stem, extension)| {
        if stem.is_empty() || extension.len() > 4 {
            base
        } else {
            stem
        }
    });
    base.to_lowercase()
}

fn mix(a: UiColor, b: UiColor, t: f32) -> UiColor {
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8
    })
}

/// Draws the tile in the square `[x, y, size, size]`. `process` is `None` (or empty) for the
/// neutral terminal tile. `status` adds the corner dot, ringed in `surface`.
pub(crate) fn draw(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    size: f32,
    process: Option<&str>,
    status: Option<Status>,
    surface: UiColor,
    colors: ChromeColors,
) {
    let process = process.map(str::trim).filter(|name| !name.is_empty());
    let icon = super::process_manifest::icon_for(&process.map(program_name).unwrap_or_default());
    let base = icon.color;
    let radius = (size * 0.31).round();
    scene.shape(UiShape {
        rect: [x, y, size, size],
        fill: mix(base, [255; 4], 0.16),
        fill_end: Some(mix(base, [0, 0, 0, 255], 0.14)),
        highlight: [255, 255, 255, 80],
        border: [0, 0, 0, 28],
        border_width: Some(0.5),
        radii: [radius; 4],
        ..UiShape::default()
    });
    super::process_glyph::draw(
        scene,
        [x + size * 0.5, y + size * 0.5],
        (size * 0.56).max(8.0),
        &icon.glyph,
        [255; 4],
    );
    if let Some(status) = status {
        status_corner(scene, [x + size, y + size], size, status, surface, colors);
    }
}

/// The status dot centred on a tile's bottom-right corner, with a ring of the surface colour.
fn status_corner(
    scene: &mut UiScene,
    [cx, cy]: [f32; 2],
    tile: f32,
    status: Status,
    surface: UiColor,
    colors: ChromeColors,
) {
    let dot = (tile * 0.27).clamp(5.0, 9.0);
    let ring = 1.5;
    let (cx, cy) = (cx - dot * 0.25, cy - dot * 0.25);
    let outer = dot + 2.0 * ring;
    shape(
        scene,
        [cx - outer * 0.5, cy - outer * 0.5, outer, outer],
        outer * 0.5,
        surface,
        [0; 4],
    );
    let colour = colors.status_color(status);
    if matches!(status, Status::Background(_)) {
        // A hollow ring says "waiting" without colour.
        shape(
            scene,
            [cx - dot * 0.5, cy - dot * 0.5, dot, dot],
            dot * 0.5,
            [0; 4],
            colour,
        );
    } else {
        shape(
            scene,
            [cx - dot * 0.5, cy - dot * 0.5, dot, dot],
            dot * 0.5,
            colour,
            [0; 4],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_name_is_bare_and_lower_case() {
        assert_eq!(program_name("/bin/zsh"), "zsh");
        assert_eq!(program_name("-zsh"), "zsh");
        assert_eq!(program_name("ZSH"), "zsh");
        assert_eq!(program_name("tool.exe"), "tool");
        assert_eq!(program_name(""), "");
    }

    #[test]
    fn a_tile_shows_a_glyph_not_letters_and_shells_and_unknown_programs_get_the_prompt() {
        let colors = crate::app::appearance::Appearance::default().colors(false, false);
        let count = |process: Option<&str>| {
            let mut scene = UiScene::default();
            draw(&mut scene, [0.0; 2], 28.0, process, None, [255; 4], colors);
            assert!(scene.texts().is_empty(), "{process:?} draws no letters");
            scene.shapes().len()
        };
        assert_eq!(count(Some("bash")), count(None));
        assert_eq!(count(Some("zsh")), count(Some("never-heard-of-it")));
        assert_ne!(count(Some("git")), count(Some("zsh")));
    }
}
