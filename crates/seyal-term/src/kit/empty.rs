use super::*;

/// The empty state's neutral tile size.
pub(in crate::app) const EMPTY_TILE: f32 = super::super::icon_metrics::TILE_PROMINENT;

/// The wrapped detail lines of an empty state and the y of its tile, centred in `rect`.
fn empty_metrics(rect: UiRect, detail: &str, has_action: bool) -> (Vec<String>, f32) {
    let [_, y, w, h] = rect;
    let lines: Vec<String> = if detail.is_empty() {
        Vec::new()
    } else {
        wrap_lines(detail, (w - 32.0).max(40.0), 12.0, 2)
    };
    let button_h = if has_action {
        BUTTON_HEIGHT + 12.0
    } else {
        0.0
    };
    let content = EMPTY_TILE + 10.0 + 18.0 + lines.len() as f32 * 16.0 + button_h;
    (lines, y + ((h - content) * 0.5).max(0.0))
}

/// Where [`empty_state`] puts its button, for a caller that hit-tests it.
pub(in crate::app) fn empty_state_button(rect: UiRect, detail: &str, label: &str) -> UiRect {
    let (lines, top) = empty_metrics(rect, detail, true);
    let bw = button_width(label, None, false);
    let at = top + EMPTY_TILE + 10.0 + 18.0 + lines.len() as f32 * 16.0;
    [rect[0] + (rect[2] - bw) * 0.5, at + 12.0, bw, BUTTON_HEIGHT]
}

/// Draws a centred empty state in `rect`: a 26 pt tile, a 13 pt semibold title, up to two lines of
/// 12 pt detail and an optional Secondary button. Returns the button's rect when there is one.
pub(in crate::app) fn empty_state(
    scene: &mut UiScene,
    rect: UiRect,
    tile: TileKind<'_>,
    title: &str,
    detail: &str,
    action: Option<(&str, ButtonKind)>,
    colors: ChromeColors,
) -> Option<UiRect> {
    let [x, _, w, _] = rect;
    let (lines, mut top) = empty_metrics(rect, detail, action.is_some());
    glyph_tile(
        scene,
        [x + (w - EMPTY_TILE) * 0.5, top],
        EMPTY_TILE,
        tile,
        None,
        surface_fill(colors),
        colors,
    );
    top += EMPTY_TILE + 10.0;
    label(
        scene,
        [x, top, w, 18.0],
        title,
        13.0,
        colors.text,
        Weight::Semibold,
        Align::Center,
    );
    top += 18.0;
    for line in &lines {
        label(
            scene,
            [x + 16.0, top, w - 32.0, 16.0],
            line,
            12.0,
            tokens::text_secondary(colors.dark),
            Weight::Regular,
            Align::Center,
        );
        top += 16.0;
    }
    action.map(|(text, kind)| {
        let bw = button_width(text, None, false);
        let button = [x + (w - bw) * 0.5, top + 12.0, bw, BUTTON_HEIGHT];
        pill_button(
            scene,
            button,
            text,
            kind,
            ButtonState::default(),
            None,
            colors,
        );
        button
    })
}
