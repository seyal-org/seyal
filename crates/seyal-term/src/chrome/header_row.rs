//! The pane header's first-row layout, shared by its drawing (`chrome::header`) and by
//! [`location_rect`], so a press on the host chip is tested where the chip is drawn.

use super::*;

/// Where the first row's room for words ends: at the controls while they are shown.
pub(super) fn header_right(app: &App, view: &PaneView, bounds: Rect, card: Rect) -> f32 {
    let [x, _, w, _] = bounds;
    // Room is reserved only while the controls are (or are about to be) shown: a pane without
    // them gives the title and path the whole header.
    let mut right = x + w - 8.0;
    if controls_visible(app, view, card) {
        for (rect, _) in header_buttons(bounds, app.pop_out_state(&view.pane).is_some()) {
            right = right.min(rect[0] - 4.0);
        }
    }
    if let Some(pager) = app.agent_pager(&view.pane, bounds) {
        right = right.min(pager.left(bounds) - 4.0);
    }
    // The count of waiting messages, where the strip has no room for them.
    if let Some(left) = app.waiting_chip_left(&view.pane) {
        right = right.min(left - 4.0);
    }
    right
}

/// The room a chip's chevron takes inside its pill.
const CHEVRON: f32 = 14.0;

/// What each row of a header says and the room the first row gives each part.
pub(super) struct HeaderRow {
    pub title_x: f32,
    pub detail: Option<String>,
    pub second: Option<String>,
    pub third: Option<String>,
    pub status: Option<Status>,
    pub words: Option<String>,
    pub status_style: PaneStatusStyle,
    pub chip_on_first: bool,
    pub lines: u8,
    pub alloc: HeaderAlloc,
}

/// The header's layout, shared by its drawing and by [`location_rect`].
pub(super) fn header_row(
    app: &App,
    view: &PaneView,
    [x, _, w, h]: Rect,
    right: f32,
    text: &HeaderText<'_>,
) -> HeaderRow {
    let appearance = app.appearance;
    let focused = view.pane == app.focused;
    let first_line = HEADER_HEIGHT
        .max(app.chrome_colors().metrics.text_size + 5.0)
        .min(h);
    let title_x = if w >= 60.0 && first_line >= HEADER_TILE + 4.0 {
        x + 14.0 + HEADER_TILE + crate::app::icon_metrics::TILE_LABEL_GAP
    } else {
        x + 14.0
    };
    let process = text
        .process
        .filter(|_| appearance.show_process)
        .filter(|process| !process.eq_ignore_ascii_case(text.title));
    let status = text
        .status
        .filter(|_| appearance.show_status)
        .filter(|status| *status != Status::Idle || process.is_some());
    let status_style = if app.panels.pane_metadata(&view.pane).is_some_and(|row| {
        row.agent.is_some() && row.status_source.as_deref() != Some("session_exit")
    }) {
        PaneStatusStyle::Agent
    } else {
        PaneStatusStyle::Process
    };
    let words = status.map(|status| {
        text.status_words
            .map_or_else(|| status.label(), str::to_owned)
    });
    let cwd = text.cwd.filter(|_| appearance.show_cwd);
    // Every density is one header row: what it adds after the title is metadata on that row
    // (the folder, the program, or both), elided first by `allocate_header`. It never adds rows
    // or moves the terminal down.
    let detail = header_detail(appearance.header, cwd, process, text.likely_remote);
    // With more rows (`ui.pane_header_lines`) the detail leaves the title's row: two rows put it
    // on the second; three put the folder on the second and the program, a "likely remote"
    // note and the status chip on the third, moving up when a row above has nothing to say.
    // Controls and the grab handle stay on the first.
    let lines = appearance.header_lines.clamp(1, 3);
    let (detail, second, third) = match lines {
        1 => (detail, None, None),
        2 => (None, detail, None),
        _ => (
            None,
            cwd.map(str::to_owned),
            header_detail(HeaderDensity::Compact, None, process, text.likely_remote),
        ),
    };
    let chip_on_first = lines < 3;
    let environment = app
        .panels
        .pane_metadata(&view.pane)
        .and_then(|row| row.environment.as_ref());
    // A chip with a menu keeps room for its chevron.
    let chevron = if app.chip_kind(&view.pane).is_some() || app.place_menu_on(&view.pane) {
        CHEVRON
    } else {
        0.0
    };
    // Every width is measured in the face it is drawn in.
    let title_weight = if focused {
        crate::app::kit::Weight::Semibold
    } else {
        crate::app::kit::Weight::Medium
    };
    let alloc = allocate_header(
        right - title_x,
        HeaderWant {
            title: crate::app::kit::text_width_w(text.title, HEADER_TITLE_SIZE, title_weight),
            location: text.location.map_or(0.0, |chip| {
                crate::app::connections::location_width(chip) + chevron
            }) + environment.map_or(0.0, |tag| tag.width() + 8.0),
            path: detail.as_deref().map_or(0.0, |text| {
                crate::app::kit::text_width(text, HEADER_PATH_SIZE)
            }),
            chip: words
                .as_deref()
                .filter(|_| chip_on_first)
                .map(status_pill_width_for),
            compact_chip: status.map_or(0.0, |status| status_style.compact_width(status)),
        },
    );
    HeaderRow {
        title_x,
        detail,
        second,
        third,
        status,
        words,
        status_style,
        chip_on_first,
        lines,
        alloc,
    }
}

/// Draws the environment label and the host chip from `[cursor, y, room, height]`. Returns where
/// the chip went and where the row goes on.
pub(super) fn place_chips(
    scene: &mut UiScene,
    [mut cursor, y, mut room, height]: Rect,
    environment: Option<&crate::app::environment_tag::EnvTag>,
    location: Option<&crate::app::connections::Chip>,
    menu: bool,
    colors: ChromeColors,
) -> (Option<Rect>, f32) {
    if let Some(tag) = environment.filter(|_| room > 0.0) {
        let used = crate::app::environment_tag::draw(scene, [cursor, y, room, height], tag, colors);
        if used > 0.0 {
            cursor += used + 8.0;
            room = (room - used - 8.0).max(0.0);
        }
    }
    let mut chip = None;
    if let Some(place) = location.filter(|_| room > 0.0) {
        let trail = if menu { CHEVRON } else { 0.0 };
        let used = crate::app::connections::draw_location(
            scene,
            [cursor, y, room, height],
            place,
            trail,
            colors,
        );
        if used > 0.0 {
            if menu {
                chevron_turned(
                    scene,
                    [cursor + used - 12.0, y + height * 0.5],
                    0.0,
                    crate::app::tokens::text_secondary(colors.dark),
                );
            }
            chip = Some([cursor, y, used, height]);
            cursor += used + 8.0;
        }
    }
    (chip, cursor)
}

/// Where [`header`] draws the title when it is cut (the same numbers as the drawing), so a
/// hover over it can say the whole title. `None` when the title is shown whole.
pub(in crate::app) fn cut_title_rect(
    app: &App,
    view: &PaneView,
    bounds: Rect,
    text: &HeaderText<'_>,
) -> Option<Rect> {
    let [_, y, w, h] = bounds;
    if w < PANE_CONTROL_SIZE || h < 14.0 {
        return None;
    }
    let card = app.geometry().view(view).card;
    let row = header_row(
        app,
        view,
        bounds,
        header_right(app, view, bounds, card),
        text,
    );
    let focused = view.pane == app.focused;
    let weight = if focused {
        crate::app::kit::Weight::Semibold
    } else {
        crate::app::kit::Weight::Medium
    };
    let shown =
        crate::app::kit::fit_title(text.title, HEADER_TITLE_SIZE, weight, row.alloc.title);
    let first_line = HEADER_HEIGHT
        .max(app.chrome_colors().metrics.text_size + 5.0)
        .min(h);
    (shown != text.title).then_some([row.title_x, y, row.alloc.title, first_line])
}

/// Where [`header`] draws the host chip for these words, in the pane's own coordinates: the same
/// numbers as the drawing, and nothing kept from it.
pub(in crate::app) fn location_rect(
    app: &App,
    view: &PaneView,
    bounds: Rect,
    text: &HeaderText<'_>,
) -> Option<Rect> {
    let [_, y, w, h] = bounds;
    if w < PANE_CONTROL_SIZE || h < 14.0 {
        return None;
    }
    let colors = app.chrome_colors();
    let card = app.geometry().view(view).card;
    let row = header_row(
        app,
        view,
        bounds,
        header_right(app, view, bounds, card),
        text,
    );
    let first_line = HEADER_HEIGHT.max(colors.metrics.text_size + 5.0).min(h);
    let environment = app
        .panels
        .pane_metadata(&view.pane)
        .and_then(|row| row.environment.as_ref());
    place_chips(
        &mut UiScene::default(),
        [
            row.title_x + row.alloc.title + HEADER_GAP,
            y,
            row.alloc.location,
            first_line,
        ],
        environment,
        text.location,
        app.chip_kind(&view.pane).is_some() || app.place_menu_on(&view.pane),
        colors,
    )
    .0
}
