//! Process tiles (`docs/design/design-system.md` §4): a rounded square that says what runs in a
//! tab or pane. The glyph and the colour come from the process-icon manifest (`process_manifest`),
//! which the user can extend; a program the manifest does not name, and every shell, gets the
//! shell-prompt glyph. The status dot sits on the corner, ringed in the surface the tile is on.

use super::appearance::Status;
use super::chrome::{ChromeColors, shape};
use super::gpu::{UiColor, UiRect, UiScene, UiShadow, UiShape, UiText};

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

/// The program a row names beside its title: the bare program, or `tile` when that is the same
/// program with a subcommand (`cargo test` for `cargo`).
pub(crate) fn shown_program(process: &str, tile: Option<&str>) -> String {
    let program = program_name(process);
    tile.filter(|t| {
        t.strip_prefix(program.as_str())
            .is_some_and(|rest| rest.starts_with(' '))
    })
    .map_or(program, str::to_owned)
}

/// The tile token of a pane that runs an agent: the program's own tile when the icon list knows
/// the program (or the token already names a glyph), else the agent glyph. A program the list does
/// not know is still an agent, so it never gets the generic run tile. Every surface that shows an
/// agent pane's tile resolves it here.
pub(crate) fn agent_token(token: &str) -> String {
    use super::process_manifest::{GLYPH_TOKEN, UNKNOWN_GLYPH, icon_for};
    if token.starts_with(GLYPH_TOKEN) || icon_for(&program_name(token)).glyph != UNKNOWN_GLYPH {
        token.to_owned()
    } else {
        format!("{GLYPH_TOKEN}agent")
    }
}

fn mix(a: UiColor, b: UiColor, t: f32) -> UiColor {
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8
    })
}

/// What a tile stands for. Process tiles come from the process-icon manifest by program name; the
/// other kinds take their glyph and hue from the manifest's `@kind` lines, so users can override
/// them. See `kit` (K3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileKind<'a> {
    /// A program (`None` or empty: the neutral shell tile).
    Process(Option<&'a str>),
    /// A notice: the bell glyph.
    Notice,
    /// A problem: the alert glyph.
    Problem,
    /// A command or action: the named glyph on the action hue (an unknown name draws the prompt).
    Action(&'a str),
    /// A saved workflow: the play glyph on the workflow hue.
    Workflow,
    /// A remote host.
    Host,
    /// A remote host in the Connections surfaces: the two servers on the host's hue. A host
    /// glyph the user set in the manifest is kept.
    Servers,
    /// A changed file's status letter (`M`, `A`, `D`, `R`, `C`, ...): a small lettered tile.
    FileStatus(char),
}

/// The tile sizes of the design, with their corner radii (`docs/design/design-system.md` §4).
pub(crate) const SIZES: [(f32, f32); 10] = [
    (16.0, 5.0),
    (18.0, 6.0),
    (20.0, 6.0),
    (22.0, 7.0),
    (24.0, 7.0),
    (26.0, 8.0),
    (28.0, 9.0),
    (30.0, 9.0),
    (32.0, 10.0),
    (38.0, 12.0),
];

/// The corner radius of a tile of `size`: the design's value for a listed size, else 31%.
pub(crate) fn tile_radius(size: f32) -> f32 {
    SIZES
        .iter()
        .find(|(s, _)| (*s - size).abs() < 0.01)
        .map_or((size * 0.31).round(), |(_, r)| *r)
}

/// Draws a process tile in the square `[x, y, size, size]`. `process` is `None` (or empty) for the
/// neutral terminal tile. `status` adds the corner dot, ringed in `surface`.
pub(crate) fn draw(
    scene: &mut UiScene,
    at: [f32; 2],
    size: f32,
    process: Option<&str>,
    status: Option<Status>,
    surface: UiColor,
    colors: ChromeColors,
) {
    draw_kind(
        scene,
        at,
        size,
        TileKind::Process(process),
        status,
        surface,
        colors,
    );
}

/// Draws a tile of any kind. Finish: the two-stop gradient, a gloss over the top half and a soft
/// drop shadow, then the glyph.
pub(crate) fn draw_kind(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    size: f32,
    kind: TileKind<'_>,
    status: Option<Status>,
    surface: UiColor,
    colors: ChromeColors,
) {
    use super::process_manifest::{icon_for, kind_icon};
    if let TileKind::FileStatus(letter) = kind {
        file_status(scene, [x, y], size, letter, colors);
        return;
    }
    let icon = match kind {
        TileKind::Process(process) => {
            let process = process.map(str::trim).filter(|name| !name.is_empty());
            icon_for(&process.map(program_name).unwrap_or_default())
        }
        TileKind::Notice => kind_icon("notice"),
        TileKind::Problem => kind_icon("problem"),
        TileKind::Action(glyph) => {
            let mut icon = kind_icon("action");
            glyph.clone_into(&mut icon.glyph);
            icon
        }
        TileKind::Workflow => kind_icon("workflow"),
        TileKind::Host => kind_icon("host"),
        TileKind::Servers => {
            let mut icon = kind_icon("host");
            if icon.glyph == "remote" {
                super::process_glyph::SERVERS.clone_into(&mut icon.glyph);
            }
            icon
        }
        TileKind::FileStatus(_) => return,
    };
    let base = icon.color;
    let radius = tile_radius(size);
    scene.shape(UiShape {
        rect: [x, y, size, size],
        fill: mix(base, [255; 4], 0.16),
        fill_end: Some(mix(base, [0, 0, 0, 255], 0.14)),
        highlight: [255, 255, 255, 80],
        border: [0, 0, 0, 28],
        border_width: Some(0.5),
        radii: [radius; 4],
        shadows: [TILE_SHADOW, UiShadow::default()],
        ..UiShape::default()
    });
    gloss(scene, [x, y, size, size], radius);
    // Give the key and the two logomarks more room inside the same tile.
    let glyph_ratio = match icon.glyph.as_str() {
        "git" | "rust" | "ssh" => 0.75,
        _ => 0.56,
    };
    super::process_glyph::draw(
        scene,
        [x + size * 0.5, y + size * 0.5],
        (size * glyph_ratio).max(8.0),
        &icon.glyph,
        [255; 4],
    );
    if let Some(status) = status {
        status_corner(scene, [x + size, y + size], size, status, surface, colors);
    }
}

/// The soft drop shadow under every tile: 0 1 2 at 18% black.
const TILE_SHADOW: UiShadow = UiShadow {
    color: [0, 0, 0, 46],
    offset: [0.0, 1.0],
    blur: 1.0,
    spread: 0.0,
};

/// The gloss: inset 8% on each side and 4% from the top, 46% tall. Its top corners follow the
/// tile, its bottom corners are 40% of its height. A white veil fading to nothing.
fn gloss(scene: &mut UiScene, [x, y, w, _]: UiRect, radius: f32) {
    let (gw, gh) = (w * 0.84, w * 0.46);
    let bottom = gh * 0.4;
    scene.shape(UiShape {
        rect: [x + w * 0.08, y + w * 0.04, gw, gh],
        fill: [255, 255, 255, 128],
        fill_end: Some([255, 255, 255, 0]),
        border: [0; 4],
        border_width: Some(0.0),
        radii: [radius.min(gw * 0.5), radius.min(gw * 0.5), bottom, bottom],
        ..UiShape::default()
    });
}

/// A file status tile: a 16 pt square (radius 5) with the status letter in white. Modified, Added
/// and Deleted take their hue from the manifest (`@file-m`, `@file-a`, `@file-d`); renamed and
/// copied use the accent, anything else the tertiary text colour.
fn file_status(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    size: f32,
    letter: char,
    colors: ChromeColors,
) {
    let letter = letter.to_ascii_uppercase();
    let fill = match letter {
        'M' | 'A' | 'D' => {
            super::process_manifest::kind_icon(&format!("file-{}", letter.to_ascii_lowercase()))
                .color
        }
        'R' | 'C' => colors.accent,
        _ => super::tokens::text_tertiary(colors.dark),
    };
    scene.shape(UiShape {
        rect: [x, y, size, size],
        fill,
        border: [0; 4],
        border_width: Some(0.0),
        radii: [5.0_f32.min(size * 0.5); 4],
        ..UiShape::default()
    });
    scene.text(UiText {
        rect: [x, y, size, size],
        text: letter.to_string(),
        color: [255; 4],
        size: 10.0,
        weight: true,
        align_center: true,
        ..UiText::default()
    });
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
    if !super::kit::has_state_mark(status)
        && !matches!(status, Status::Running | Status::Exited | Status::Succeeded)
    {
        return;
    }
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
    if super::kit::has_state_mark(status) {
        super::kit::state_mark(
            scene,
            [cx, cy],
            status,
            if tile >= 26.0 {
                super::kit::MarkSize::Rail
            } else {
                super::kit::MarkSize::Tab
            },
            colors,
        );
    } else {
        // Ordinary process completion/running/exited keeps the pre-agent-mark corner dot.
        shape(
            scene,
            [cx - dot * 0.5, cy - dot * 0.5, dot, dot],
            dot * 0.5,
            colors.status_color(status),
            [0; 4],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_programs_keep_their_dot_and_absent_agent_reports_do_not_gain_one() {
        let colors = super::super::appearance::Appearance::default().colors(true, false);
        for status in [Status::Running, Status::Exited, Status::Succeeded] {
            let mut scene = UiScene::default();
            status_corner(
                &mut scene,
                [20.0, 20.0],
                22.0,
                status,
                colors.surface,
                colors,
            );
            assert_eq!(scene.shapes().len(), 2, "{status:?} keeps its original dot");
        }
        for status in [Status::Idle, Status::Stale, Status::Background(Some(2))] {
            let mut scene = UiScene::default();
            status_corner(
                &mut scene,
                [20.0, 20.0],
                22.0,
                status,
                colors.surface,
                colors,
            );
            assert!(scene.shapes().is_empty(), "{status:?} is not an agent mark");
        }
    }

    #[test]
    fn an_agent_running_an_unlisted_program_gets_the_agent_glyph() {
        assert_eq!(agent_token("zz-unlisted-tool"), ":agent");
        assert_eq!(agent_token("claude"), "claude");
        assert_eq!(agent_token(":folder"), ":folder");
    }

    #[test]
    fn the_program_name_is_bare_and_lower_case() {
        assert_eq!(program_name("/bin/zsh"), "zsh");
        assert_eq!(program_name("-zsh"), "zsh");
        assert_eq!(program_name("ZSH"), "zsh");
        assert_eq!(program_name("tool.exe"), "tool");
        assert_eq!(program_name(""), "");
    }

    #[test]
    fn process_tiles_draw_distinct_glyphs_for_the_shell_unknown_programs_and_git() {
        let colors = crate::app::appearance::Appearance::default().colors(false, false);
        let tile = |process: Option<&str>| {
            let mut scene = UiScene::default();
            draw(&mut scene, [0.0; 2], 28.0, process, None, [255; 4], colors);
            scene
        };
        let shell = tile(Some("zsh"));
        let unknown = tile(Some("never-heard-of-it"));
        assert!(shell.texts().is_empty() && unknown.texts().is_empty());
        assert_eq!(shell.shapes().len(), tile(None).shapes().len());
        assert_ne!(shell.shapes().len(), unknown.shapes().len());
        let git = tile(Some("git"));
        assert_eq!(git.texts().len(), 1);
        assert_eq!(git.texts()[0].process_mark, Some('\u{e000}'));
    }

    #[test]
    fn a_tile_has_a_gloss_under_its_glyph_and_a_soft_drop_shadow() {
        let colors = crate::app::appearance::Appearance::default().colors(false, false);
        let mut scene = UiScene::default();
        draw(
            &mut scene,
            [10.0, 10.0],
            30.0,
            Some("git"),
            None,
            [255; 4],
            colors,
        );
        let shapes = scene.shapes();
        let tile = shapes[0];
        assert!(tile.shadows[0].color[3] > 0 && tile.shadows[0].offset[1] > 0.0);
        let gloss = shapes[1];
        assert_eq!(gloss.fill[3], 128);
        assert_eq!(gloss.fill_end.map(|c| c[3]), Some(0));
        assert!((gloss.rect[0] - 12.4).abs() < 0.01 && (gloss.rect[1] - 11.2).abs() < 0.01);
        assert!((gloss.rect[2] - 25.2).abs() < 0.01 && (gloss.rect[3] - 13.8).abs() < 0.01);
        assert_eq!(gloss.radii[0], tile.radii[0]);
        assert!((gloss.radii[2] - 13.8 * 0.4).abs() < 0.01);
    }

    #[test]
    fn kinds_take_their_glyph_and_hue_from_the_manifest() {
        let colors = crate::app::appearance::Appearance::default().colors(false, false);
        let fill_of = |kind| {
            let mut scene = UiScene::default();
            draw_kind(&mut scene, [0.0; 2], 30.0, kind, None, [255; 4], colors);
            scene.shapes()[0].fill
        };
        assert_ne!(fill_of(TileKind::Notice), fill_of(TileKind::Problem));
        assert_eq!(
            fill_of(TileKind::Notice),
            fill_of(TileKind::Action("search"))
        );
        let mut scene = UiScene::default();
        draw_kind(
            &mut scene,
            [0.0; 2],
            16.0,
            TileKind::FileStatus('m'),
            None,
            [255; 4],
            colors,
        );
        assert_eq!(scene.shapes()[0].fill, [0xd3, 0x9a, 0x2b, 255]);
        assert_eq!(scene.texts()[0].text, "M");
        assert_eq!(scene.shapes()[0].radii[0], 5.0);
    }

    #[test]
    fn listed_sizes_use_their_design_radius() {
        assert_eq!(tile_radius(24.0), 7.0);
        assert_eq!(tile_radius(38.0), 12.0);
        assert_eq!(tile_radius(28.0), 9.0);
    }
}
