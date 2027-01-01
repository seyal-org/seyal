//! Drawing and hit-testing of the parameter form: a header with Back, labelled controls with
//! help and inline errors, and Cancel / Run. Child of `popover` for its drawing helpers. When the
//! fields do not fit, whole fields scroll so the focused one stays visible.

use super::{
    CLEAR, Colors, GUTTER, MARGIN, UiColor, UiRect, UiScene, UiText, inset, paint_text, shape, text,
};
use crate::app::kit::ButtonKind;
use crate::app::text_edit::{Draw, EditLayout, Face};
use crate::app::tokens;
use crate::app::{
    App,
    form::{Control, Field, Form, Kind},
};

const WIDTH: f32 = 600.0;
const HEADER: f32 = 48.0;
/// What a list with no choices says.
pub(in crate::app) const NOTHING_TO_CHOOSE: &str = "Nothing to choose from.";
/// Room for the description line under the title.
const DESCRIPTION: f32 = 22.0;
const FOOTER: f32 = 60.0;
const LABEL: f32 = 22.0;
const INPUT: f32 = 34.0;
const OPTION: f32 = 30.0;
const NOTE: f32 = 18.0;
const GAP: f32 = 10.0;
const GLYPH: f32 = 7.4;
/// Average advance of the 13 pt text a path and a badge are drawn in (GLYPH is for 14 pt labels).
const SMALL_GLYPH: f32 = 6.4;
/// Known repositories shown under a repository box; the list scrolls to keep the chosen one in view.
const REPOSITORY_ROWS: usize = 5;

/// A path as a person reads it: under the home folder as `~/...`, and when still too long for
/// `width` pixels cut in the middle, so the end (the part that tells folders apart) stays.
fn fit_path(path: &str, width: f32) -> String {
    let shown = crate::app::tabstrip::tilde_path(path);
    let room = (width / SMALL_GLYPH).max(8.0) as usize;
    let chars: Vec<char> = shown.chars().collect();
    if chars.len() <= room {
        return shown;
    }
    let tail = room * 2 / 3;
    let head = room - tail - 1;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}\u{2026}{end}")
}

/// The options to draw of a list of `count` with `at` chosen: the first one shown, and how many.
/// A list that fits `room` (the height the whole field may take) and is under `cap` rows is shown
/// whole; a longer one shows a window that keeps `at` in view, or stays where the person
/// scrolled it (`browsing`). `held` is where the window was.
fn option_window(
    count: usize,
    at: usize,
    cap: usize,
    room: f32,
    fixed: f32,
    (held, browsing): (usize, bool),
) -> (usize, usize) {
    let fits = ((room - fixed - LABEL - NOTE - GAP) / OPTION)
        .floor()
        .max(1.0) as usize;
    let shown = count.min(cap).min(fits);
    let first = if browsing {
        held
    } else {
        crate::app::kit::keep_in_view(held, at, count, shown)
    };
    (first.min(count - shown), shown)
}

/// The rows of a repository list or a picker to draw: the first one shown, and how many. The
/// window is kept on the field so the next draw starts from it.
fn list_window(field: &Field, room: f32) -> (usize, usize) {
    let count = field.options().len();
    let (at, cap, fixed) = match &field.control {
        Control::Repository(_) => (field.repository_at().unwrap_or(0), REPOSITORY_ROWS, INPUT),
        _ => (if field.unset { 0 } else { field.index }, usize::MAX, 0.0),
    };
    let held = (field.window.get(), field.browsing);
    let (first, shown) = option_window(count, at, cap, room, fixed, held);
    field.window.set(first);
    (first, shown)
}

/// Where one field's parts are.
pub(in crate::app) struct FieldBox {
    pub index: usize,
    pub label: UiRect,
    pub control: UiRect,
    /// One rect per option of a choice or picker.
    pub options: Vec<UiRect>,
    /// The option the first rect is for (a repository list shows a window of its options).
    pub first_option: usize,
    /// Choose… for a folder, or the minus of a number stepper.
    pub aux: Option<UiRect>,
    /// The plus of a number stepper.
    pub aux2: Option<UiRect>,
    pub note: UiRect,
}

pub(in crate::app) struct Layout {
    pub panel: UiRect,
    pub back: UiRect,
    pub fields: Vec<FieldBox>,
    pub cancel: UiRect,
    pub run: UiRect,
    /// The form's second button, when it has one.
    pub also: Option<UiRect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Hit {
    Back,
    Cancel,
    Run,
    /// The form's second button.
    Also,
    /// A text, number or folder box, a toggle, or an option (`Some`) of a choice or picker.
    Field(usize, Option<usize>),
    Choose(usize),
    Plus(usize),
    Minus(usize),
}

fn header(form: &Form) -> f32 {
    HEADER
        + if form.description.is_some() {
            DESCRIPTION
        } else {
            0.0
        }
}

fn control_height(field: &Field, room: f32) -> f32 {
    match &field.control {
        Control::Choice(_) => OPTION,
        Control::Pick(options) => {
            OPTION * list_window(field, room).1.max(1).min(options.len().max(1)) as f32
        }
        Control::Repository(_) => INPUT + OPTION * list_window(field, room).1 as f32,
        Control::Multiline { rows, .. } => ((*rows).max(2) as f32 * 20.0 + 10.0).min(room),
        Control::Toggle => 28.0,
        _ => INPUT,
    }
}

/// What a choice says about the option it is on (a warning about a permission mode).
pub(in crate::app) fn option_note(field: &Field) -> Option<&str> {
    match field.control {
        Control::Choice(_) => field.picked().and_then(|c| c.detail.as_deref()),
        _ => None,
    }
}

fn note_height(field: &Field) -> f32 {
    if field.error.is_some() || field.help.is_some() || option_note(field).is_some() {
        NOTE
    } else {
        0.0
    }
}

fn field_height(field: &Field, room: f32) -> f32 {
    LABEL + control_height(field, room) + note_height(field) + GAP
}

/// What a badge (12 pt, right-aligned) takes from the row.
fn badge_width(label: &str) -> f32 {
    label.chars().count() as f32 * SMALL_GLYPH + 16.0
}

fn option_width(label: &str) -> f32 {
    label.chars().count() as f32 * GLYPH + 26.0
}

/// The height a field may take within `room`, the space for all fields. A picker that must be
/// windowed gets what the other fields leave (they keep their rows, so the repository stays in
/// view), but never less than three rows; only then does the form fall back to scrolling fields.
fn budget(form: &Form, index: usize, room: f32) -> f32 {
    if !matches!(form.fields[index].control, Control::Pick(_)) {
        return room;
    }
    let least = LABEL + NOTE + GAP + 3.0 * OPTION;
    let others: f32 = form
        .fields
        .iter()
        .enumerate()
        .filter(|(j, _)| *j != index)
        .map(|(_, f)| match f.control {
            Control::Pick(_) => field_height(f, least),
            _ => field_height(f, room),
        })
        .sum();
    (room - others).max(least)
}

/// The height of field `index` of `form` within `room`.
fn field_h(form: &Form, index: usize, room: f32) -> f32 {
    field_height(&form.fields[index], budget(form, index, room))
}

/// The first field to draw so the focused one is visible within `room`.
fn first_field(form: &Form, room: f32) -> usize {
    let at = form.focus.min(form.fields.len().saturating_sub(1));
    if form.fields.is_empty() {
        return 0;
    }
    let mut first = at;
    let mut used = field_h(form, at, room);
    while first > 0 && used + field_h(form, first - 1, room) <= room {
        first -= 1;
        used += field_h(form, first, room);
    }
    // From the top whenever everything above fits too.
    if (0..first).map(|i| field_h(form, i, room)).sum::<f32>() + used <= room {
        first = 0;
    }
    first
}

/// Every text field that shows, with where its text is.
pub(in crate::app) fn text_areas(form: &Form, width: f32, height: f32) -> Vec<(usize, TextArea)> {
    layout(form, width, height)
        .fields
        .iter()
        .filter_map(|boxed| Some((boxed.index, text_area(form, boxed)?)))
        .collect()
}

pub(super) fn layout(form: &Form, width: f32, height: f32) -> Layout {
    if matches!(form.kind, Kind::Forward(_)) {
        return crate::app::cx::forward_form::layout(form, width, height);
    }
    let w = (width - 2.0 * MARGIN).clamp(0.0, WIDTH);
    let head = header(form);
    let room_total = (height - 2.0 * MARGIN).max(head + FOOTER + 60.0);
    let room = room_total - head - FOOTER - GAP;
    let first = first_field(form, room);
    let x = (width - w) * 0.5 + 20.0;
    let inner = w - 40.0;
    let mut y = 0.0;
    let mut used = 0.0;
    let mut fields = Vec::new();
    for (index, field) in form.fields.iter().enumerate().skip(first) {
        let share = budget(form, index, room);
        if used + field_height(field, share) > room {
            break;
        }
        let top = y;
        let label = [x, top, inner, LABEL];
        let control_y = top + LABEL;
        let control_h = control_height(field, share);
        let mut options = Vec::new();
        let mut first_option = 0;
        let mut aux = None;
        let mut aux2 = None;
        let mut control = [x, control_y, inner, control_h];
        match &field.control {
            Control::Choice(list) => {
                let mut at = x;
                for o in list {
                    let ow = option_width(&o.label);
                    options.push([at, control_y, ow, OPTION]);
                    at += ow + 4.0;
                }
                control[2] = (at - x).min(inner);
            }
            Control::Pick(_) => {
                let (first, shown) = list_window(field, share);
                first_option = first;
                for i in 0..shown {
                    options.push([x, control_y + i as f32 * OPTION, inner, OPTION]);
                }
            }
            Control::Folder => aux = Some([x + inner - 96.0, control_y, 96.0, INPUT]),
            Control::Repository(_) => {
                aux = Some([x + inner - 96.0, control_y, 96.0, INPUT]);
                let (first, shown) = list_window(field, share);
                first_option = first;
                for i in 0..shown {
                    options.push([x, control_y + INPUT + i as f32 * OPTION, inner, OPTION]);
                }
            }
            Control::Number { .. } => {
                control[2] = 160.0;
                aux = Some([x + 164.0, control_y, INPUT, INPUT]);
                aux2 = Some([x + 164.0 + INPUT + 4.0, control_y, INPUT, INPUT]);
            }
            Control::Toggle => control[2] = 48.0,
            Control::Text | Control::Multiline { .. } | Control::Value => {}
        }
        fields.push(FieldBox {
            index,
            label,
            control,
            options,
            first_option,
            aux,
            aux2,
            note: [x, control_y + control_h + 2.0, inner, NOTE],
        });
        y += field_height(field, share);
        used += field_height(field, share);
    }
    let body = used.max(40.0);
    let panel_h = head + body + GAP + FOOTER;
    let top = ((height - panel_h) * 0.5).max(MARGIN).min(height * 0.12);
    let panel = [(width - w) * 0.5, top, w, panel_h];
    // Everything above was laid out from zero; move it into the panel.
    let dy = top + head + GAP;
    let shift = |r: UiRect| [r[0], r[1] + dy, r[2], r[3]];
    for f in &mut fields {
        f.label = shift(f.label);
        f.control = shift(f.control);
        f.note = shift(f.note);
        f.options = f.options.iter().map(|r| shift(*r)).collect();
        f.aux = f.aux.map(shift);
        f.aux2 = f.aux2.map(shift);
    }
    let foot_y = top + panel_h - FOOTER;
    Layout {
        panel,
        // No Back where there is no list to go back to.
        back: if form.can_back {
            [panel[0] + 14.0, top + 8.0, 64.0, 32.0]
        } else {
            [0.0; 4]
        },
        fields,
        cancel: [
            panel[0] + w - 20.0 - 96.0 - 8.0 - 110.0,
            foot_y + 14.0,
            96.0,
            34.0,
        ],
        run: [panel[0] + w - 20.0 - 110.0, foot_y + 14.0, 110.0, 34.0],
        also: None,
        // `inner` keeps text clear of the panel edge on both sides.
    }
}

/// The long list under `p`, for the wheel: its field, the first row drawn and how many are drawn.
pub(super) fn wheel_target(
    app: &App,
    width: f32,
    height: f32,
    p: crate::app::scene::Point,
) -> Option<(usize, usize, usize)> {
    let form = app.form.as_ref()?;
    let l = layout(form, width, height);
    l.fields.iter().find_map(|f| {
        let (top, last) = (f.options.first()?, f.options.last()?);
        let area = [top[0], top[1], top[2], last[1] + last[3] - top[1]];
        let long = f.options.len() < form.fields[f.index].options().len();
        (long && crate::app::scene::contains(area, p)).then_some((
            f.index,
            f.first_option,
            f.options.len(),
        ))
    })
}

pub(super) fn hit(app: &App, width: f32, height: f32, p: crate::app::scene::Point) -> Option<Hit> {
    let form = app.form.as_ref()?;
    let l = layout(form, width, height);
    let inside = |r: UiRect| crate::app::scene::contains(r, p);
    if form.can_back && inside(l.back) {
        return Some(Hit::Back);
    }
    if inside(l.cancel) {
        return Some(Hit::Cancel);
    }
    if inside(l.run) {
        return Some(Hit::Run);
    }
    if l.also.is_some_and(inside) {
        return Some(Hit::Also);
    }
    for f in &l.fields {
        if f.aux.is_some_and(inside) {
            return Some(match form.fields[f.index].control {
                Control::Folder | Control::Repository(_) => Hit::Choose(f.index),
                _ => Hit::Minus(f.index),
            });
        }
        if f.aux2.is_some_and(inside) {
            return Some(Hit::Plus(f.index));
        }
        if let Some(o) = f.options.iter().position(|r| inside(*r)) {
            return Some(Hit::Field(f.index, Some(f.first_option + o)));
        }
        if inside(f.control) {
            return Some(Hit::Field(f.index, None));
        }
    }
    None
}

const ROW: f32 = 20.0;

/// Where the text of a text field is drawn and how it wraps.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct TextArea {
    /// The box a pointer places the caret in.
    pub(in crate::app) hit: UiRect,
    /// The text: its left edge, first row's top, width and the height of the rows that show.
    pub(in crate::app) rect: UiRect,
    pub(in crate::app) rows: usize,
    pub(in crate::app) line_height: f32,
    pub(in crate::app) face: Face,
    /// Lines wrap to this width; a single-line field scrolls instead.
    pub(in crate::app) wrap: Option<f32>,
}

/// The text area of the field laid out in `boxed`, when it takes text.
pub(in crate::app) fn text_area(form: &Form, boxed: &FieldBox) -> Option<TextArea> {
    if !form.fields[boxed.index].accepts_text() {
        return None;
    }
    area_of(form, boxed)
}

/// Where a field's text is laid out, for drawing: a read-only field (the lines a card shows) has
/// one too, though nothing can be typed or picked in it.
fn area_of(form: &Form, boxed: &FieldBox) -> Option<TextArea> {
    let field = &form.fields[boxed.index];
    let [x, y, mut w, h] = boxed.control;
    if matches!(form.kind, Kind::Forward(_)) {
        return Some(TextArea {
            hit: boxed.control,
            rect: [x + 11.0, y, w - 16.0, h],
            rows: 1,
            line_height: h,
            face: Face {
                size: 13.0,
                mono: true,
            },
            wrap: None,
        });
    }
    let face = Face {
        size: 14.0,
        // Lines a card only shows (output given to an agent) read as they were printed.
        mono: field.read_only,
    };
    if matches!(field.control, Control::Multiline { .. }) {
        let inner = inset(boxed.control, GUTTER, 4.0);
        let rows = ((h - 8.0) / ROW).floor().max(1.0) as usize;
        return Some(TextArea {
            hit: boxed.control,
            rect: [inner[0], inner[1], inner[2], rows as f32 * ROW],
            rows,
            line_height: ROW,
            face,
            // Room for the caret after the last character of a full line.
            wrap: Some(inner[2] - 4.0),
        });
    }
    let h = if matches!(field.control, Control::Folder | Control::Repository(_)) {
        w -= 104.0;
        INPUT
    } else {
        h
    };
    let inner = inset([x, y, w, h], GUTTER, 0.0);
    Some(TextArea {
        hit: [x, y, w, h],
        rect: inner,
        rows: 1,
        line_height: h,
        face,
        wrap: None,
    })
}

/// The wrapped lines of a field, and the first line and horizontal scroll that show. Drawing and
/// the pointer both read it, so a click lands on what is seen; both are kept on the field, moved
/// only as far as the caret needs.
pub(in crate::app) fn view(
    field: &Field,
    area: TextArea,
    focused: bool,
    preedit: &str,
) -> (EditLayout, usize, f32) {
    let (layout, first, scroll, _) = editing_view(field, area, focused, preedit, false);
    (layout, first, scroll)
}

pub(in crate::app) fn editing_view(
    field: &Field,
    area: TextArea,
    focused: bool,
    preedit: &str,
    select_all: bool,
) -> (EditLayout, usize, f32, usize) {
    let preedit = if focused { preedit } else { "" };
    let selection = if select_all {
        Some(0..field.text.len())
    } else {
        field.selection()
    };
    let (value, caret) =
        crate::app::field_editor::composed_text(&field.text, field.caret(), selection, preedit);
    let mut layout = if field.multiline() {
        EditLayout::new(&value, area.wrap, area.line_height, area.face)
    } else {
        EditLayout::field_line(
            &value,
            focused.then_some(caret),
            area.line_height,
            area.face,
        )
    };
    layout.page_rows = area.rows;
    let mut first = field.window.get();
    let mut scroll = 0.0;
    if field.multiline() {
        first = if focused && !field.browsing {
            let line = layout.line_of(caret, field.upstream());
            layout.first_visible(first, line, area.rows)
        } else {
            first.min(layout.line_count().saturating_sub(area.rows))
        };
        field.window.set(first);
    } else {
        first = 0;
        if focused {
            scroll = layout.field_scroll(&field.scroll, &field.scroll_start, caret, area.rect[2]);
        } else {
            field.scroll.set(0.0);
            field.scroll_start.set(0);
        }
    }
    (layout, first, scroll, caret)
}

/// A field's text, with its selection and caret when focused.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn edited_text(
    scene: &mut UiScene,
    area: TextArea,
    form: &Form,
    field: &Field,
    focused: bool,
    preedit: &str,
    color: UiColor,
    wash: UiColor,
) {
    let (layout, first, scroll_x, caret) =
        editing_view(field, area, focused, preedit, form.selected);
    let selection = if !focused || !preedit.is_empty() {
        None
    } else if form.selected {
        Some(0..field.text.len())
    } else {
        field.selection()
    };
    let caret = focused.then_some((caret, field.upstream()));
    layout.draw(
        scene,
        &Draw {
            rect: area.rect,
            clip: area.rect,
            first,
            rows: area.rows,
            scroll_x,
            selection,
            caret,
            color,
            wash,
            compact_selection: !field.multiline(),
        },
    );
}

fn input_box(
    scene: &mut UiScene,
    app: &App,
    form: &Form,
    boxed: &FieldBox,
    field: &Field,
    focused: bool,
    colors: &Colors,
) {
    let Some(area) = text_area(form, boxed) else {
        return;
    };
    let border = if field.error.is_some() {
        colors.chrome.danger
    } else if focused {
        colors.chrome.accent
    } else {
        colors.border
    };
    shape(scene, area.hit, colors.inset, border, 8.0, 0.0);
    let preedit = if focused { app.preedit.as_str() } else { "" };
    let empty = field.text.is_empty() && preedit.is_empty();
    // An empty box says what to type: the caret sits at its start with the hint after it.
    if let Some(hint) = field.placeholder.as_deref().filter(|_| empty) {
        let text = UiText {
            rect: area.rect,
            color: colors.primary,
            size: area.face.size,
            caret: focused,
            caret_index: focused.then_some(0),
            ..Default::default()
        };
        return scene.caret_and_hint(text, hint, colors.muted);
    }
    let wash = tokens::field_selection(colors.chrome.accent, colors.chrome.dark);
    edited_text(
        scene,
        area,
        form,
        field,
        focused,
        preedit,
        colors.primary,
        wash,
    );
}

fn multiline_box(
    scene: &mut UiScene,
    app: &App,
    form: &Form,
    boxed: &FieldBox,
    field: &Field,
    focused: bool,
    colors: &Colors,
) {
    let Some(area) = area_of(form, boxed) else {
        return;
    };
    let border = if field.error.is_some() {
        colors.chrome.danger
    } else if focused {
        colors.chrome.accent
    } else {
        colors.border
    };
    shape(scene, area.hit, colors.inset, border, 8.0, 0.0);
    let preedit = if focused { app.preedit.as_str() } else { "" };
    let wash = tokens::accent_tint(colors.inset, colors.chrome.accent);
    edited_text(
        scene,
        area,
        form,
        field,
        focused,
        preedit,
        colors.primary,
        wash,
    );
    if field.text.is_empty()
        && preedit.is_empty()
        && let Some(hint) = field.placeholder.as_deref()
    {
        text(
            scene,
            inset(boxed.control, GUTTER, 4.0),
            hint,
            colors.muted,
            14.0,
            false,
        );
    }
}

fn small_button(scene: &mut UiScene, rect: UiRect, label: &str, focused: bool, colors: &Colors) {
    super::button(
        scene,
        rect,
        label,
        ButtonKind::Secondary,
        focused,
        false,
        colors,
    );
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(form) = &app.form else {
        return;
    };
    if matches!(form.kind, Kind::Forward(_)) {
        return crate::app::cx::forward_form::draw(app, scene, form, width, height);
    }
    let l = layout(form, width, height);
    super::dialog_surface(scene, l.panel, colors);
    let left = if form.can_back {
        text(
            scene,
            [l.back[0], l.back[1], l.back[2], l.back[3]],
            "\u{2039} Back",
            colors.muted,
            14.0,
            false,
        );
        l.panel[0] + 92.0
    } else {
        l.panel[0] + 20.0
    };
    text(
        scene,
        [
            left,
            l.panel[1] + 12.0,
            l.panel[0] + l.panel[2] - left - 20.0,
            26.0,
        ],
        form.title.as_str(),
        colors.primary,
        17.0,
        true,
    );
    if let Some(description) = &form.description {
        text(
            scene,
            [
                left,
                l.panel[1] + 38.0,
                l.panel[0] + l.panel[2] - left - 20.0,
                20.0,
            ],
            description.as_str(),
            colors.muted,
            13.0,
            false,
        );
    }
    shape(
        scene,
        [l.panel[0], l.panel[1] + header(form), l.panel[2], 1.0],
        colors.border,
        CLEAR,
        0.0,
        0.0,
    );
    for f in &l.fields {
        let field = &form.fields[f.index];
        let focused = form.focus == f.index && !form.on_choose;
        let label = if field.optional && !matches!(field.control, Control::Toggle) {
            format!("{} (optional)", field.label)
        } else {
            field.label.clone()
        };
        text(scene, f.label, label, colors.primary, 13.0, true);
        match &field.control {
            Control::Text => input_box(scene, app, form, f, field, focused, colors),
            Control::Multiline { .. } => multiline_box(scene, app, form, f, field, focused, colors),
            Control::Value => {
                let shown = if field.key == "path" {
                    fit_path(&field.text, f.control[2])
                } else {
                    field.text.clone()
                };
                text(scene, f.control, shown, colors.primary, 14.0, false)
            }
            Control::Repository(options) => {
                // Not being edited, the folder reads as a short path that keeps its end.
                if focused {
                    input_box(scene, app, form, f, field, focused, colors);
                } else {
                    let mut shown = field.clone();
                    shown.text = fit_path(&field.text, f.control[2] - 104.0 - 2.0 * GUTTER);
                    input_box(scene, app, form, f, &shown, focused, colors);
                }
                if let Some(a) = f.aux {
                    if focused && form.on_choose {
                        shape(scene, a, CLEAR, colors.chrome.accent, 8.0, 0.0);
                    }
                    paint_text(
                        scene,
                        UiText {
                            rect: a,
                            text: "Choose\u{2026}".into(),
                            color: colors.chrome.accent,
                            size: 14.0,
                            weight: true,
                            align_center: true,
                            ..Default::default()
                        },
                    );
                }
                let chosen = field.repository_at();
                for (k, r) in f.options.iter().enumerate() {
                    let i = f.first_option + k;
                    let Some(o) = options.get(i) else { break };
                    let on = chosen == Some(i);
                    if on {
                        shape(
                            scene,
                            *r,
                            tokens::accent_tint(colors.surface, colors.chrome.accent),
                            CLEAR,
                            7.0,
                            0.0,
                        );
                    }
                    let label = [r[0] + 10.0, r[1], 150.0, r[3]];
                    text(scene, label, o.label.as_str(), colors.primary, 14.0, true);
                    let badge_w = o.badge.as_ref().map_or(0.0, |b| badge_width(b));
                    if let Some(detail) = &o.detail {
                        let room = (r[2] - 10.0 - 150.0 - badge_w - 12.0).max(0.0);
                        text(
                            scene,
                            [label[0] + 150.0, r[1], room, r[3]],
                            fit_path(detail, room),
                            colors.muted,
                            13.0,
                            false,
                        );
                    }
                    if let Some(badge) = &o.badge {
                        paint_text(
                            scene,
                            UiText {
                                rect: [r[0] + r[2] - badge_w - 8.0, r[1], badge_w, r[3]],
                                text: badge.clone(),
                                color: colors.chrome.accent,
                                size: 12.0,
                                align_right: true,
                                ..Default::default()
                            },
                        );
                    }
                }
            }
            Control::Folder => {
                input_box(scene, app, form, f, field, focused, colors);
                if let Some(a) = f.aux {
                    if focused && form.on_choose {
                        shape(scene, a, CLEAR, colors.chrome.accent, 8.0, 0.0);
                    }
                    paint_text(
                        scene,
                        UiText {
                            rect: a,
                            text: "Choose\u{2026}".into(),
                            color: colors.chrome.accent,
                            size: 14.0,
                            weight: true,
                            align_center: true,
                            ..Default::default()
                        },
                    );
                }
            }
            Control::Number { .. } => {
                input_box(scene, app, form, f, field, focused, colors);
                if let (Some(minus), Some(plus)) = (f.aux, f.aux2) {
                    small_button(scene, minus, "\u{2212}", false, colors);
                    small_button(scene, plus, "+", false, colors);
                }
            }
            Control::Toggle => {
                let r = [f.control[0], f.control[1] + 4.0, 40.0, 20.0];
                shape(
                    scene,
                    r,
                    if field.on {
                        colors.chrome.accent
                    } else {
                        colors.border
                    },
                    if focused { colors.chrome.accent } else { CLEAR },
                    10.0,
                    0.0,
                );
                let knob = if field.on { r[0] + 22.0 } else { r[0] + 2.0 };
                shape(
                    scene,
                    [knob, r[1] + 2.0, 16.0, 16.0],
                    [255; 4],
                    CLEAR,
                    8.0,
                    0.0,
                );
                text(
                    scene,
                    [r[0] + 50.0, r[1] - 2.0, 120.0, 24.0],
                    if field.on { "On" } else { "Off" },
                    colors.muted,
                    13.0,
                    false,
                );
            }
            Control::Choice(options) => {
                for (k, r) in f.options.iter().enumerate() {
                    let i = f.first_option + k;
                    let Some(o) = options.get(i) else { break };
                    let on = i == field.index && !field.unset;
                    let fill = if on {
                        tokens::accent_tint(colors.surface, colors.chrome.accent)
                    } else {
                        CLEAR
                    };
                    let border = if on {
                        colors.chrome.accent
                    } else {
                        colors.border
                    };
                    shape(scene, *r, fill, border, 8.0, 0.0);
                    paint_text(
                        scene,
                        UiText {
                            rect: *r,
                            text: o.label.clone(),
                            color: if o.disabled {
                                colors.muted
                            } else {
                                colors.primary
                            },
                            size: 13.0,
                            weight: on,
                            align_center: true,
                            ..Default::default()
                        },
                    );
                }
            }
            Control::Pick(options) => {
                if options.is_empty() {
                    text(
                        scene,
                        f.control,
                        NOTHING_TO_CHOOSE,
                        colors.muted,
                        13.0,
                        false,
                    );
                }
                for (k, r) in f.options.iter().enumerate() {
                    let i = f.first_option + k;
                    let Some(o) = options.get(i) else { break };
                    let on = i == field.index && !field.unset;
                    if on {
                        shape(
                            scene,
                            *r,
                            tokens::accent_tint(colors.surface, colors.chrome.accent),
                            if focused { colors.chrome.accent } else { CLEAR },
                            7.0,
                            0.0,
                        );
                    }
                    let ink = if o.disabled {
                        colors.muted
                    } else {
                        colors.primary
                    };
                    // Radio mark.
                    shape(
                        scene,
                        [r[0] + 10.0, r[1] + 8.0, 14.0, 14.0],
                        CLEAR,
                        if on {
                            colors.chrome.accent
                        } else {
                            colors.muted
                        },
                        7.0,
                        0.0,
                    );
                    if on {
                        shape(
                            scene,
                            [r[0] + 13.0, r[1] + 11.0, 8.0, 8.0],
                            colors.chrome.accent,
                            CLEAR,
                            4.0,
                            0.0,
                        );
                    }
                    let label = [r[0] + 34.0, r[1], 150.0, r[3]];
                    // With nothing beside it, a long label has the row.
                    let alone = o.detail.is_none() && o.badge.is_none();
                    let shown = if alone { r[2] - 46.0 } else { label[2] };
                    let shown = [label[0], label[1], shown.max(0.0), label[3]];
                    text(scene, shown, o.label.as_str(), ink, 14.0, true);
                    let badge_w = o.badge.as_ref().map_or(0.0, |b| badge_width(b));
                    if let Some(detail) = &o.detail {
                        text(
                            scene,
                            [
                                label[0] + 150.0,
                                r[1],
                                (r[2] - 34.0 - 150.0 - badge_w - 12.0).max(0.0),
                                r[3],
                            ],
                            &if detail.starts_with('/') {
                                fit_path(detail, (r[2] - 34.0 - 150.0 - badge_w - 12.0).max(0.0))
                            } else {
                                detail.clone()
                            },
                            colors.muted,
                            13.0,
                            false,
                        );
                    }
                    if let Some(badge) = &o.badge {
                        paint_text(
                            scene,
                            UiText {
                                rect: [r[0] + r[2] - badge_w - 8.0, r[1], badge_w, r[3]],
                                text: badge.clone(),
                                color: if o.disabled {
                                    colors.muted
                                } else {
                                    colors.chrome.accent
                                },
                                size: 12.0,
                                align_right: true,
                                ..Default::default()
                            },
                        );
                    }
                }
            }
        }
        // A list with rows beyond the ones drawn shows it, as the palette does.
        let total = field.options().len();
        if let (Some(top), Some(last)) = (f.options.first(), f.options.last())
            && f.options.len() < total
            && !matches!(field.control, Control::Choice(_))
        {
            crate::app::kit::scroll_affordance(
                scene,
                [top[0], top[1], top[2], last[1] + last[3] - top[1]],
                f.first_option,
                f.options.len(),
                total,
                crate::app::kit::surface_fill(colors.chrome),
                colors.chrome,
            );
        }
        if let Some(err) = &field.error {
            text(
                scene,
                f.note,
                err.as_str(),
                colors.chrome.danger,
                12.0,
                false,
            );
        } else if let Some(detail) = option_note(field) {
            text(scene, f.note, detail, colors.muted, 12.0, false);
        } else if let Some(help) = &field.help {
            text(scene, f.note, help.as_str(), colors.muted, 12.0, false);
        }
    }
    // Tab and Esc are conventional (and Back and Cancel are buttons), so only a reason the form
    // cannot run yet, or a key nobody can guess, is worth the footer.
    let foot = [l.panel[0] + 20.0, l.cancel[1] + 6.0, 300.0, 22.0];
    if let Some(reason) = &form.blocked {
        text(scene, foot, reason, colors.chrome.danger, 12.0, false);
    } else if matches!(form.kind, Kind::StartAgent { .. }) {
        let alt = if cfg!(target_os = "macos") {
            "\u{2325}\u{21b5}"
        } else {
            "Alt+Enter"
        };
        let hint = format!("{alt}  Start in a split instead");
        text(scene, foot, &hint, colors.muted, 12.0, false);
    }
    shape(
        scene,
        [l.panel[0], l.cancel[1] - 14.0, l.panel[2], 1.0],
        colors.border,
        CLEAR,
        0.0,
        0.0,
    );
    super::button(
        scene,
        l.cancel,
        form.cancel.as_str(),
        ButtonKind::Secondary,
        form.focus == form.cancel_stop(),
        false,
        colors,
    );
    super::button(
        scene,
        l.run,
        &run_label(form),
        ButtonKind::Primary,
        form.focus == form.submit_stop(),
        form.blocked.is_some() || form.busy,
        colors,
    );
}

/// The submit word. The agent a task runs is named in the form's "What runs" line, not here.
fn run_label(form: &Form) -> String {
    if form.busy {
        return "Working\u{2026}".into();
    }
    named_submit(form).unwrap_or_else(|| form.submit.clone())
}

/// Commands whose button names who or what it happens to once that is chosen: "Hand Over to api".
/// Data: the action, the words before the name, and the field that holds it.
const NAMED_SUBMIT: &[(&str, &str, &str)] = &[
    ("agent.handover", "Hand Over to", "to"),
    ("agent.close", "Stop", "agent"),
    ("agent.interrupt", "Interrupt", "agent"),
    ("layout.template.load", "Open", "name"),
];

fn named_submit(form: &Form) -> Option<String> {
    let (_, words, key) = NAMED_SUBMIT.iter().find(|(a, _, _)| *a == form.action)?;
    let label = &form.fields.iter().find(|f| f.key == *key)?.picked()?.label;
    let short: String = label.chars().take(24).collect();
    let ellipsis = if label.chars().count() > 24 {
        "\u{2026}"
    } else {
        ""
    };
    Some(format!("{words} {short}{ellipsis}"))
}

#[cfg(test)]
mod submit_tests {
    use super::*;

    #[test]
    fn the_button_names_who_gets_the_handover_once_chosen() {
        let mut to = crate::app::form::Field::new(
            "to",
            "Hand over to",
            crate::app::form::Control::Pick(vec![crate::app::form::Choice::new("a1", "api")]),
        );
        to.unset = true;
        let mut form = Form::new("agent.handover", "Hand Off Work", "Hand Off Work", vec![]);
        form.fields = vec![to.clone()];
        assert_eq!(run_label(&form), "Hand Off Work");
        to.unset = false;
        form.fields = vec![to];
        assert_eq!(run_label(&form), "Hand Over to api");
    }
}
