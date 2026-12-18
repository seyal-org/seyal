//! Process tiles (`docs/design/design-system.md` §4): a rounded square that says what runs in a
//! tab or pane. The colour and the monogram come from the foreground program's name alone, so
//! there is no list of known programs to maintain or to be wrong on someone else's machine; a
//! pane with no known program gets a neutral terminal tile. The status dot sits on the corner,
//! ringed in the surface the tile is on.

use super::appearance::Status;
use super::chrome::{ChromeColors, shape};
use super::gpu::{UiColor, UiScene, UiShape, UiText};

/// Ten pleasant hues, deep enough for white lettering. A program name picks one by hash.
const HUES: [u32; 10] = [
    0x3b6fe0, 0x7c5ae0, 0xd6407f, 0xe0702a, 0x2f9e6e, 0x1e90b0, 0xd9453f, 0xc98a12, 0x5561d6,
    0x1f9d93,
];
const NEUTRAL: u32 = 0x7b7d89;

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

/// The tile colour for a program name: stable across runs and machines.
pub(crate) fn hue(process: &str) -> UiColor {
    // FNV-1a, so the choice never depends on a per-run hash seed.
    let mut hash: u32 = 0x811c_9dc5;
    for byte in program_name(process).bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    rgb(HUES[(hash % HUES.len() as u32) as usize])
}

/// One or two letters standing for the program: the initials of its first two words, or its
/// first two letters.
pub(crate) fn monogram(process: &str) -> String {
    let name = program_name(process);
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut letters = String::new();
    match words.as_slice() {
        [] => {}
        [word] => {
            let mut chars = word.chars();
            letters.extend(chars.next().into_iter().flat_map(char::to_uppercase));
            letters.extend(chars.next());
        }
        [first, second, ..] => {
            for word in [first, second] {
                letters.extend(word.chars().next().into_iter().flat_map(char::to_uppercase));
            }
        }
    }
    letters
}

fn rgb(value: u32) -> UiColor {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8, 255]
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
    let base = process.map_or_else(|| rgb(NEUTRAL), hue);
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
    let glyph = process.map(monogram).filter(|letters| !letters.is_empty());
    let text_size = (size * 0.40).max(7.5);
    scene.text(UiText {
        rect: [x, y, size, size],
        text: glyph.unwrap_or_else(|| ">_".to_owned()),
        color: [255; 4],
        size: text_size,
        weight: true,
        align_center: true,
        ..UiText::default()
    });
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
    fn the_name_decides_the_colour_and_the_letters_without_a_list_of_programs() {
        assert_eq!(hue("zsh"), hue("/bin/zsh"));
        assert_eq!(hue("-zsh"), hue("ZSH"));
        assert_eq!(hue("tool.exe"), hue("tool"));
        assert_eq!(monogram("node"), "No");
        assert_eq!(monogram("/usr/bin/vim"), "Vi");
        assert_eq!(monogram("my-tool"), "MT");
        assert_eq!(monogram("x"), "X");
        assert_eq!(monogram(""), "");
    }

    #[test]
    fn different_programs_spread_over_the_palette() {
        let names = [
            "zsh", "bash", "fish", "node", "python3", "vim", "nvim", "htop", "ssh", "cargo", "git",
            "make", "docker", "kubectl", "less", "man",
        ];
        let distinct: std::collections::HashSet<_> = names.iter().map(|n| hue(n)).collect();
        assert!(distinct.len() >= 5, "{} colours", distinct.len());
    }
}
