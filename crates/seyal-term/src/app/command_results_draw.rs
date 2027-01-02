//! Layout and drawing of a command's time and buttons, and of the Copy Output dropdown.

use super::command_place;
use super::command_results::{PARTS, Part, Target, lines_label, time_text, viewport_top};
use super::*;
use crate::app::kit::{self, Leading, MAC, Radius, RowSpec, RowState};

pub(super) struct Laid {
    pub rect: Rect,
    pub copy: Rect,
    pub arrow: Rect,
    pub again: Rect,
    /// Open Output, when the line has room for it besides the older buttons.
    pub open: Option<Rect>,
    pub time: Rect,
    pub time_text: String,
    pub size: f32,
}

const PAD: f32 = 7.0;
const GAP: f32 = 4.0;
const ARROW: f32 = 18.0;
const MENU_W: f32 = 300.0;
const MENU_PAD: f32 = 6.0;
/// The dropdown's rows: the three parts to copy, then Open Output.
pub(super) const ROWS: usize = PARTS.len() + 1;

/// Where the buttons of `target` go, or `None` when no line of the command has a free right side.
/// Open Output is the last button to be given room: where the older ones fit and it does not, they
/// stay as they were and the action is still in the menu bar and for a screen reader's press.
pub(super) fn lay_out(app: &App, target: &Target) -> Option<Laid> {
    lay_out_with(app, target, true).or_else(|| lay_out_with(app, target, false))
}

fn lay_out_with(app: &App, target: &Target, with_open: bool) -> Option<Laid> {
    let (cw, ch) = (app.cell.0 / app.scale, app.cell.1 / app.scale);
    let height = ch - 1.0;
    if height < 14.0 || cw <= 0.0 {
        return None;
    }
    let size = (height * 0.68).clamp(tokens::INFO_MIN, 13.0);
    let time_text = time_text(target.item.elapsed_ms, target.item.exit);
    let open_w = if with_open {
        kit::text_width("Open Output", size) + 2.0 * PAD
    } else {
        0.0
    };
    let widths = [
        kit::text_width("Copy Output", size) + 2.0 * PAD,
        ARROW,
        kit::text_width("Run Again", size) + 2.0 * PAD,
        open_w,
        kit::text_width(&time_text, size) + PAD,
    ];
    let gaps = if with_open { GAP * 3.0 } else { GAP * 2.0 };
    let total: f32 = widths.iter().sum::<f32>() + gaps + 1.0;
    let cells = (total / cw).ceil() as usize;
    let top = viewport_top(&target.screen);
    let (first, command, _) = target.item.rows(top);
    let (row, col) = command_place::place(
        &target.screen,
        &command_place::candidates(first, command),
        cells,
    )?;
    let cols = usize::from(target.screen.cols);
    let right = target.geo.content[0] + cols as f32 * cw;
    let y = target.geo.content[1] + row as f32 * ch + 0.5;
    let left = (target.geo.content[0] + col as f32 * cw).max(right - total);
    let mut x = left;
    let mut next = |w: f32, gap: f32| {
        let r = [x, y, w, height];
        x += w + gap;
        r
    };
    let copy = next(widths[0], 1.0);
    let arrow = next(widths[1], GAP);
    let again = next(widths[2], GAP);
    let open = with_open.then(|| next(widths[3], GAP));
    let time = next(widths[4], 0.0);
    let rect = [left, y, total, height];
    if under_floating_card(app, target, rect) {
        return None;
    }
    let laid = Laid {
        rect,
        copy,
        arrow,
        again,
        open,
        time,
        time_text,
        size,
    };
    let menu_open = app
        .commands
        .menu
        .as_ref()
        .is_some_and(|m| m.pane == target.view.pane && m.id == target.item.id);
    if menu_open && under_floating_card(app, target, menu_rect(app, &laid)) {
        return None;
    }
    Some(laid)
}

/// A popped-out pane lies over the pane: the buttons never go under its card, and a pane that is
/// itself popped out keeps its own.
pub(super) fn under_floating_card(app: &App, target: &Target, rect: Rect) -> bool {
    let geometry = app.geometry();
    app.views
        .iter()
        .filter(|v| v.floating && v.pane != target.view.pane)
        .any(|v| {
            let card = geometry.view(v).card;
            rect[0] < card[0] + card[2]
                && card[0] < rect[0] + rect[2]
                && rect[1] < card[1] + card[3]
                && card[1] < rect[1] + rect[3]
        })
}

fn menu_rect(app: &App, laid: &Laid) -> Rect {
    let [_, _, vw, vh] = app.geometry().viewport;
    let h = ROWS as f32 * kit::ROW_MENU + 2.0 * MENU_PAD;
    let x = (laid.rect[0] + laid.rect[2] - MENU_W).clamp(4.0, (vw - MENU_W - 4.0).max(4.0));
    let below = laid.rect[1] + laid.rect[3] + 4.0;
    let y = if below + h <= vh - 4.0 {
        below
    } else {
        (laid.rect[1] - h - 4.0).max(4.0)
    };
    [x, y, MENU_W.min(vw - 8.0), h]
}

fn row_rect(menu: Rect, index: usize) -> Rect {
    [
        menu[0] + MENU_PAD,
        menu[1] + MENU_PAD + index as f32 * kit::ROW_MENU,
        menu[2] - 2.0 * MENU_PAD,
        kit::ROW_MENU,
    ]
}

/// `Some(Some(row))` for a pointer on a row, `Some(None)` elsewhere inside the dropdown, `None`
/// outside it. A row of a part the shell did not report is not a hit; Open Output is always one.
pub(super) fn menu_hit(app: &App, target: &Target, point: Point) -> Option<Option<usize>> {
    let laid = lay_out(app, target)?;
    let menu = menu_rect(app, &laid);
    if !contains(menu, point) {
        return None;
    }
    Some((0..ROWS).find(|&i| {
        contains(row_rect(menu, i), point)
            && PARTS
                .get(i)
                .is_none_or(|part| target.item.lines(*part).is_some())
    }))
}

pub(in crate::app) fn chord(part: Part) -> &'static str {
    match (MAC, part) {
        (true, Part::Output) => "\u{21E7}\u{2318}C",
        (true, Part::Both) => "\u{2325}\u{21E7}\u{2318}C",
        (false, Part::Output) => "Ctrl+Shift+C",
        (false, Part::Both) => "Ctrl+Alt+Shift+C",
        (_, Part::Command) => "",
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, target: &Target, colors: ChromeColors) {
    let Some(laid) = lay_out(app, target) else {
        return;
    };
    let colors = colors.on_card(chrome::rgb(target.screen.background));
    let point = app.logical_pointer();
    let button = |scene: &mut UiScene, rect: Rect, text: Option<&str>| {
        chrome::shape(scene, rect, 5.0, tokens::tray(colors.dark), [0; 4]);
        if contains(rect, point) {
            chrome::shape(scene, rect, 5.0, tokens::hover(colors.dark), [0; 4]);
        }
        if let Some(text) = text {
            chrome::label(scene, rect, text, laid.size, colors.text, false);
        }
    };
    let pad = |r: Rect| [r[0] + PAD, r[1], r[2] - PAD, r[3]];
    button(scene, laid.copy, None);
    chrome::label(
        scene,
        pad(laid.copy),
        "Copy Output",
        laid.size,
        colors.text,
        false,
    );
    button(scene, laid.arrow, None);
    chrome::icon(
        scene,
        [
            laid.arrow[0] + laid.arrow[2] * 0.5,
            laid.arrow[1] + laid.arrow[3] * 0.5,
        ],
        chrome::Icon::ChevronDown,
        colors.muted,
    );
    button(scene, laid.again, None);
    chrome::label(
        scene,
        pad(laid.again),
        "Run Again",
        laid.size,
        colors.text,
        false,
    );
    if let Some(open) = laid.open {
        button(scene, open, None);
        chrome::label(
            scene,
            pad(open),
            "Open Output",
            laid.size,
            colors.text,
            false,
        );
    }
    let ink = if target.item.exit != 0 {
        colors.danger
    } else {
        colors.muted
    };
    chrome::label(scene, laid.time, &laid.time_text, laid.size, ink, false);

    if let Some(open) = &app.commands.menu
        && open.id == target.item.id
    {
        let menu = menu_rect(app, &laid);
        kit::popover_surface(scene, menu, Radius::Popover, colors);
        for (i, part) in PARTS.iter().enumerate() {
            let lines = target.item.lines(*part);
            let hint = format!("{}   {}", lines_label(lines), chord(*part));
            let mut spec = RowSpec::new(part.title());
            spec.hint = Some(hint.trim_end());
            spec.leading = Leading::None;
            let state = if lines.is_none() {
                RowState::Disabled
            } else if i == open.selected {
                RowState::Selected
            } else {
                RowState::Normal
            };
            kit::menu_row(scene, row_rect(menu, i), &spec, state, colors);
        }
        let hint = lines_label(Some(target.item.output_lines));
        let mut spec = RowSpec::new("Open Output");
        spec.hint = Some(&hint);
        spec.leading = Leading::None;
        let state = if open.selected == PARTS.len() {
            RowState::Selected
        } else {
            RowState::Normal
        };
        kit::menu_row(scene, row_rect(menu, PARTS.len()), &spec, state, colors);
    }
}

/// The words a screen reader says for the buttons of `target`.
pub(super) fn spoken(target: &Target) -> String {
    let item = &target.item;
    format!(
        "Command finished, {}. Buttons: Copy Output, {}; Copy Output menu; Run Again",
        time_text(item.elapsed_ms, item.exit),
        lines_label(Some(item.output_lines)),
    )
}

#[cfg(test)]
pub(super) fn menu_rect_for_test(app: &App, laid: &Laid) -> Rect {
    menu_rect(app, laid)
}

#[cfg(test)]
pub(super) fn row_rect_for_test(menu: Rect, index: usize) -> Rect {
    row_rect(menu, index)
}
